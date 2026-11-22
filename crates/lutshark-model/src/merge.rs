// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! References from several compilations of one commit (ADR-0014).
//!
//! A frontend that compiles each build on its own finds a shared file in
//! several builds. The same reference found by several builds is one
//! reference. A reference whose target differs between builds (the core's
//! instance of `neorv32_imem` binds to the generic memory in one build
//! and to the iCE40 memory in another) is true for its build only, so the
//! detail of every reference at such a position names the builds it was
//! found in; otherwise an auditor would see two resolved links on one line
//! and no reason. Likewise for one target with different details: an
//! unresolved name keeps every reason, each with its builds.

use std::collections::{BTreeMap, BTreeSet};

use crate::Reference;

/// Position and kind of a reference, without its target.
type At = (String, u32, u32, String);

/// Collects the references of several compilations.
#[derive(Debug, Default)]
pub struct MergedReferences {
    list: Vec<(Reference, BTreeSet<String>)>,
    /// Reference (position, kind, target, detail) to its index in `list`.
    index: BTreeMap<(At, String, Option<String>), usize>,
}

fn at(r: &Reference) -> At {
    (
        r.location.path.to_string(),
        r.location.start.line(),
        r.location.start.column(),
        format!("{:?}", r.kind),
    )
}

impl MergedReferences {
    /// An empty collection.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a reference found by the build `build` (a short description,
    /// for example `Quartus project syn/a.qsf`).
    pub fn add(&mut self, r: Reference, build: &str) {
        let key = (at(&r), format!("{:?}", r.target), r.detail.clone());
        if let Some(&i) = self.index.get(&key) {
            self.list[i].1.insert(build.to_owned());
        } else {
            self.index.insert(key, self.list.len());
            self.list.push((r, BTreeSet::from([build.to_owned()])));
        }
    }

    /// The references, each once; where one position has references to
    /// different targets or with different details (two reasons for one
    /// unresolved name), their details name the builds they come from.
    #[must_use]
    pub fn finish(self) -> Vec<Reference> {
        let mut targets: BTreeMap<At, usize> = BTreeMap::new();
        for (a, _, _) in self.index.keys() {
            *targets.entry(a.clone()).or_default() += 1;
        }
        self.list
            .into_iter()
            .map(|(mut r, builds)| {
                if targets.get(&at(&r)).copied().unwrap_or(0) > 1 {
                    let builds: Vec<String> = builds.into_iter().collect();
                    let note = format!("in {}", builds.join("; "));
                    r.detail = Some(match r.detail.take() {
                        Some(d) => format!("{d} ({note})"),
                        None => note,
                    });
                }
                r
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CommitId, Confidence, Location, Position, Provenance, ReferenceKind, ReferenceTarget,
        RepoPath, SymbolId,
    };

    fn r(target: &str) -> Reference {
        Reference {
            kind: ReferenceKind::Instantiation,
            location: Location::new(
                RepoPath::new("core/top.vhd").unwrap(),
                Position::new(917, 3).unwrap(),
            ),
            target: ReferenceTarget::Symbol {
                id: SymbolId::new(target).unwrap(),
            },
            confidence: Confidence::Resolved,
            detail: Some("bound by default".to_owned()),
            provenance: Provenance {
                frontend: "x".to_owned(),
                frontend_version: "1".to_owned(),
                commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
            },
        }
    }

    #[test]
    fn one_target_stays_quiet_and_different_targets_name_their_builds() {
        let mut m = MergedReferences::new();
        m.add(r("generic"), "Quartus project a.qsf");
        m.add(r("generic"), "Quartus project b.qsf");
        assert_eq!(
            m.finish()[0].detail.as_deref(),
            Some("bound by default"),
            "the same link from two builds is one link"
        );

        let mut m = MergedReferences::new();
        m.add(r("generic"), "Quartus project a.qsf");
        m.add(r("generic"), "the files outside every build");
        m.add(r("ice40"), "declared build iCEBreaker");
        let out = m.finish();
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[0].detail.as_deref(),
            Some("bound by default (in Quartus project a.qsf; the files outside every build)")
        );
        assert_eq!(
            out[1].detail.as_deref(),
            Some("bound by default (in declared build iCEBreaker)")
        );

        // Two reasons for one unresolved name stay two.
        let unresolved = |why: &str| Reference {
            target: ReferenceTarget::Unresolved {
                name: "imem".to_owned(),
            },
            detail: Some(why.to_owned()),
            ..r("x")
        };
        let mut m = MergedReferences::new();
        m.add(unresolved("not in the file list"), "Quartus project q.qsf");
        m.add(unresolved("two entities"), "the files outside every build");
        let out = m.finish();
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[1].detail.as_deref(),
            Some("two entities (in the files outside every build)")
        );
    }
}
