// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Instantiations across HDL languages.
//!
//! Each frontend resolves instantiations within the files it is given: the
//! lexical index the Verilog files, the VHDL frontend the VHDL files. A
//! Verilog module instantiating a VHDL entity, or a VHDL component bound to
//! a Verilog module, is therefore unresolved in its own frontend's output.
//! This pass links such an instantiation to the module or entity of the
//! same name (compared case-insensitively, as VHDL names are) in the
//! output of another frontend, if there is exactly one. The link is
//! `heuristic`: the binding is by name only, without elaboration or
//! library mapping, and the detail says so. Anything else stays
//! unresolved; in particular an instantiation whose own frontend declares
//! a unit of that name is left alone: it is unresolved for a reason of
//! that frontend (several declarations, ADR-0003, ADR-0014), and a unit
//! of another language is no answer to it.

use std::collections::BTreeMap;

use lutshark_model::{
    Confidence, FrontendOutput, ReferenceKind, ReferenceTarget, SymbolId, SymbolKind,
};

/// Links unresolved instantiations to units of other frontends.
pub(crate) fn link(outputs: &mut [FrontendOutput]) {
    let mut units: BTreeMap<String, Vec<(usize, SymbolId, String)>> = BTreeMap::new();
    for (oi, o) in outputs.iter().enumerate() {
        for s in &o.symbols {
            if matches!(s.kind, SymbolKind::Module | SymbolKind::Entity) {
                units.entry(s.name.to_lowercase()).or_default().push((
                    oi,
                    s.id.clone(),
                    format!("{} {}", kind_name(s.kind), s.location.path),
                ));
            }
        }
    }
    for (oi, o) in outputs.iter_mut().enumerate() {
        for r in &mut o.references {
            if r.kind != ReferenceKind::Instantiation {
                continue;
            }
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            let all = units
                .get(&name.to_lowercase())
                .map_or(&[][..], Vec::as_slice);
            if all.iter().any(|(other, _, _)| *other == oi) {
                continue;
            }
            let others: Vec<&(usize, SymbolId, String)> =
                all.iter().filter(|(other, _, _)| *other != oi).collect();
            if let [(_, id, what)] = others.as_slice() {
                r.detail = Some(format!(
                    "no declaration in this language; linked by name to the {what} \
                     (no elaboration)"
                ));
                r.target = ReferenceTarget::Symbol { id: id.clone() };
                r.confidence = Confidence::Heuristic;
            }
        }
    }
}

fn kind_name(kind: SymbolKind) -> &'static str {
    if kind == SymbolKind::Entity {
        "VHDL entity in"
    } else {
        "module in"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lutshark_model::{
        CommitId, FrontendInfo, Language, Location, Position, Provenance, Reference, RepoPath,
        Symbol,
    };

    fn out(name: &str) -> FrontendOutput {
        FrontendOutput::empty(
            FrontendInfo {
                name: name.to_owned(),
                version: "1".to_owned(),
            },
            CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        )
    }

    fn prov() -> Provenance {
        Provenance {
            frontend: "x".to_owned(),
            frontend_version: "1".to_owned(),
            commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        }
    }

    fn at(path: &str) -> Location {
        Location::new(RepoPath::new(path).unwrap(), Position::new(3, 1).unwrap())
    }

    fn inst(name: &str) -> Reference {
        Reference {
            kind: ReferenceKind::Instantiation,
            location: at("rtl/top.v"),
            target: ReferenceTarget::Unresolved {
                name: name.to_owned(),
            },
            confidence: Confidence::Unresolved,
            detail: Some("no declaration found".to_owned()),
            provenance: prov(),
        }
    }

    fn entity(name: &str, path: &str) -> Symbol {
        Symbol {
            id: SymbolId::new(format!("vhdl:entity:{path}:{name}")).unwrap(),
            name: name.to_owned(),
            kind: SymbolKind::Entity,
            language: Language::Vhdl,
            location: at(path),
            parent: None,
            provenance: prov(),
        }
    }

    #[test]
    fn a_verilog_instance_links_to_the_one_vhdl_entity_of_its_name() {
        let mut lexical = out("lexical");
        lexical.references.push(inst("div"));
        lexical.references.push(inst("nowhere"));
        let mut vhdl = out("hdl-vhdl");
        vhdl.symbols.push(entity("DIV", "rtl/div.vhd"));
        let mut outputs = vec![lexical, vhdl];
        link(&mut outputs);
        let r = &outputs[0].references[0];
        assert_eq!(r.confidence, Confidence::Heuristic);
        assert!(matches!(&r.target, ReferenceTarget::Symbol { id } if id.as_str().contains("DIV")));
        assert!(
            r.detail
                .as_deref()
                .unwrap()
                .contains("VHDL entity in rtl/div.vhd")
        );
        assert_eq!(outputs[0].references[1].confidence, Confidence::Unresolved);
    }

    #[test]
    fn two_candidates_or_the_own_output_do_not_link() {
        let mut lexical = out("lexical");
        lexical.references.push(inst("div"));
        lexical.symbols.push(entity("div", "rtl/own.vhd"));
        let mut vhdl = out("hdl-vhdl");
        vhdl.symbols.push(entity("div", "rtl/a.vhd"));
        vhdl.symbols.push(entity("div", "rtl/b.vhd"));
        let mut outputs = vec![lexical, vhdl];
        link(&mut outputs);
        assert_eq!(outputs[0].references[0].confidence, Confidence::Unresolved);
    }

    #[test]
    fn an_instance_ambiguous_in_its_own_language_is_not_linked_elsewhere() {
        // neorv32: two VHDL neorv32_imem entities make the VHDL instance
        // unresolved; the Verilog module of that name is no answer.
        let mut vhdl = out("hdl-vhdl");
        vhdl.symbols.push(entity("imem", "core/imem.vhd"));
        vhdl.symbols.push(entity("imem", "ice40/imem.vhd"));
        vhdl.references.push(inst("imem"));
        let mut verilog = out("hdl-verilog");
        let mut module = entity("imem", "verilog/imem.v");
        module.kind = SymbolKind::Module;
        verilog.symbols.push(module);
        let mut outputs = vec![vhdl, verilog];
        link(&mut outputs);
        assert_eq!(outputs[0].references[0].confidence, Confidence::Unresolved);
    }
}
