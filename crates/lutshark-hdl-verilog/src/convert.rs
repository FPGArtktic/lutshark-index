// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! slang's elaborated AST (JSON with source positions) to symbols and
//! references.
//!
//! slang elaborates every instance, so a module instantiated twice appears
//! twice, with distinct object addresses but the same source positions.
//! Declarations are therefore identified by kind, file, line, column and
//! name, and references are deduplicated by position, target and kind.
//!
//! * Declarations: module/interface/program definitions, ports (parent:
//!   their module), nets, variables, parameters, subroutines and instances.
//!   A net or variable declared at the same place as a port is the port.
//! * References are `resolved`: slang resolved every name by elaboration.
//!   A use is a drive when it is the target of an assignment (not the
//!   index of a select) or connected to an `Out` port, a read when
//!   connected to an `In` port or anywhere else, a port connection for
//!   `InOut`/`Ref` ports and for ports of unknown modules.
//! * An instance links to its module; an instance of a module slang does
//!   not have (vendor IP) is an unresolved instantiation of that name.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lutshark_model::{
    Confidence, FrontendError, Language, Location, Position, Provenance, Reference, ReferenceKind,
    ReferenceTarget, RepoPath, Symbol, SymbolId, SymbolKind,
};
use serde_json::Value;

/// A declaration: kind, file, line, column, name.
type Key = (SymbolKind, String, u32, u32, String);

/// A source position: file, line, column.
type Pos = (String, u32, u32);

/// An instantiation: where, the module (or the unknown name), detail.
type Inst = (Pos, Result<Key, String>, String);

/// What the conversion found.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    pub(crate) symbols: Vec<Symbol>,
    pub(crate) references: Vec<Reference>,
}

struct Ctx<'a> {
    /// Repository files given to slang, by path.
    files: &'a BTreeMap<String, (RepoPath, Language)>,
    /// Object address -> declaration.
    by_addr: HashMap<String, Key>,
    /// Declarations with their parent module, in first-seen order.
    decls: Vec<(Key, Option<Key>)>,
    seen: BTreeSet<Key>,
    /// Definitions by (name, file).
    definitions: HashMap<(String, String), Key>,
    /// Positions of drive targets and port actuals: (file, line, column).
    drives: BTreeSet<(String, u32, u32)>,
    /// Port actual -> (direction, port name, instance name, module name).
    actuals: HashMap<Pos, (String, String, String, String)>,
    /// Modules defined more than once in the commit: slang binds their
    /// instances to one definition arbitrarily.
    duplicates: &'a BTreeSet<String>,
    /// Instantiations: position, module key or unresolved name, detail.
    instances: Vec<Inst>,
    /// Ports of unknown modules: position of the connection, port name,
    /// module name.
    unknown_ports: Vec<(Pos, String, String)>,
}

fn s<'v>(v: &'v Value, k: &str) -> Option<&'v str> {
    v.get(k).and_then(Value::as_str)
}

fn n(v: &Value, k: &str) -> Option<u32> {
    v.get(k)
        .and_then(Value::as_u64)
        .and_then(|x| u32::try_from(x).ok())
}

/// Declaration position of a symbol node.
fn decl_pos(v: &Value) -> Option<(String, u32, u32)> {
    Some((
        s(v, "source_file")?.to_owned(),
        n(v, "source_line")?,
        n(v, "source_column")?,
    ))
}

/// Start position of an expression node.
fn expr_pos(v: &Value) -> Option<(String, u32, u32)> {
    Some((
        s(v, "source_file_start")?.to_owned(),
        n(v, "source_line_start")?,
        n(v, "source_column_start")?,
    ))
}

/// The object address of a symbol node: a JSON number in slang's output
/// (a string is accepted too).
fn addr(v: &Value) -> Option<String> {
    match v.get("addr")? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// The address part of a `symbol` field ("1234 name").
fn addr_of(symbol: &str) -> &str {
    symbol.split_once(' ').map_or(symbol, |(a, _)| a)
}

impl Ctx<'_> {
    fn key(&self, kind: SymbolKind, v: &Value) -> Option<Key> {
        let (file, line, col) = decl_pos(v)?;
        if !self.files.contains_key(&file) {
            return None;
        }
        Some((kind, file, line, col, s(v, "name")?.to_owned()))
    }

    fn declare(&mut self, key: Key, parent: Option<Key>, addr: Option<String>) {
        if let Some(a) = addr {
            self.by_addr.insert(a, key.clone());
        }
        if self.seen.insert(key.clone()) {
            self.decls.push((key, parent));
        }
    }

    /// First pass: declarations, the module each belongs to, port
    /// directions and drive positions.
    fn walk(&mut self, v: &Value, module: Option<&Key>) {
        match v {
            Value::Array(items) => {
                for i in items {
                    self.walk(i, module);
                }
            }
            Value::Object(map) => {
                let kind = s(v, "kind").unwrap_or("");
                let mut inner = module.cloned();
                match kind {
                    "Definition" => {
                        let k = match s(v, "definitionKind") {
                            Some("Interface") => SymbolKind::Interface,
                            _ => SymbolKind::Module,
                        };
                        if let Some(key) = self.key(k, v) {
                            self.definitions
                                .insert((key.4.clone(), key.1.clone()), key.clone());
                            self.declare(key, None, addr(v));
                        }
                    }
                    "InstanceBody" => {
                        if let (Some(name), Some((file, _, _))) = (s(v, "name"), decl_pos(v)) {
                            inner = self.definitions.get(&(name.to_owned(), file)).cloned();
                        }
                    }
                    "Port" => {
                        if let Some(key) = self.key(SymbolKind::Port, v) {
                            self.declare(key.clone(), module.cloned(), addr(v));
                            if let Some(internal) = s(v, "internalSymbol") {
                                self.by_addr.insert(addr_of(internal).to_owned(), key);
                            }
                        }
                    }
                    "Net" | "Variable" | "Parameter" | "Subroutine" => {
                        let k = match kind {
                            "Net" => SymbolKind::Net,
                            "Variable" => SymbolKind::Variable,
                            "Parameter" => SymbolKind::Parameter,
                            _ => SymbolKind::Function,
                        };
                        if let Some(key) = self.key(k, v) {
                            // The net behind an ANSI port is the port.
                            let port =
                                (SymbolKind::Port, key.1.clone(), key.2, key.3, key.4.clone());
                            if self.seen.contains(&port) {
                                if let Some(a) = addr(v) {
                                    self.by_addr.insert(a, port);
                                }
                            } else {
                                self.declare(key, module.cloned(), addr(v));
                            }
                        }
                    }
                    "Instance" => self.instance(v, module),
                    "UninstantiatedDef" => self.uninstantiated(v),
                    "Assignment" => {
                        if let Some(left) = v.get("left") {
                            self.targets(left);
                        }
                    }
                    _ => {}
                }
                for (k, child) in map {
                    if k == "body" && kind == "Instance" {
                        // Elaborated body: declarations belong to its module.
                        self.walk(child, None);
                    } else if !k.starts_with("source_") {
                        self.walk(child, inner.as_ref());
                    }
                }
            }
            _ => {}
        }
    }

    fn instance(&mut self, v: &Value, module: Option<&Key>) {
        let Some(pos) = decl_pos(v) else {
            return;
        };
        let name = s(v, "name").unwrap_or("").to_owned();
        // A top-level module is elaborated as an instance of itself at its
        // own definition: no instance statement, nothing to declare or link.
        let top = module.is_none();
        if !top && let Some(key) = self.key(SymbolKind::Instance, v) {
            self.declare(key, module.cloned(), None);
        }
        let body = v.get("body");
        let def = body.and_then(|b| {
            let (file, _, _) = decl_pos(b)?;
            self.definitions
                .get(&(s(b, "name")?.to_owned(), file))
                .cloned()
        });
        // Definitions are walked before instances: they come first in the
        // AST; a definition outside the repository leaves it unresolved.
        let module_name = body.and_then(|b| s(b, "name")).unwrap_or("").to_owned();
        let target = def.ok_or_else(|| module_name.clone());
        if !top && self.files.contains_key(&pos.0) {
            self.instances
                .push((pos, target, format!("instance {name}")));
        }
        for c in v
            .get("connections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(port), Some(expr)) = (c.get("port"), c.get("expr")) else {
                continue;
            };
            let direction = s(port, "direction").unwrap_or("").to_owned();
            let port_name = s(port, "name").unwrap_or("").to_owned();
            if let Some(p) = base_name(expr) {
                if direction == "Out" {
                    self.drives.insert(p.clone());
                }
                self.actuals
                    .insert(p, (direction, port_name, name.clone(), module_name.clone()));
            }
        }
    }

    fn uninstantiated(&mut self, v: &Value) {
        let (Some(pos), Some(def)) = (decl_pos(v), s(v, "definitionName")) else {
            return;
        };
        let name = s(v, "name").unwrap_or("").to_owned();
        if self.files.contains_key(&pos.0) {
            self.instances.push((
                pos,
                Err(def.to_owned()),
                format!("instance {name} of {def}: module not in the design (vendor IP?)"),
            ));
        }
        for c in v
            .get("ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(expr), Some(port)) = (c.get("expr"), s(c, "name")) else {
                continue;
            };
            if let Some(p) = expr_pos(expr).filter(|p| self.files.contains_key(&p.0)) {
                self.unknown_ports
                    .push((p, port.to_owned(), def.to_owned()));
            }
            if let Some(p) = base_name(expr) {
                self.actuals.insert(
                    p,
                    (String::new(), port.to_owned(), name.clone(), def.to_owned()),
                );
            }
        }
    }

    /// Positions written by an assignment target.
    fn targets(&mut self, left: &Value) {
        match s(left, "kind") {
            Some("Concatenation") => {
                for op in left
                    .get("operands")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    self.targets(op);
                }
            }
            _ => {
                if let Some(p) = base_name(left) {
                    self.drives.insert(p);
                }
            }
        }
    }
}

/// Position of the named value at the base of a select or member access
/// (`a[i]`, `a[3:0]`, `s.f`): the object that is written or connected.
fn base_name(v: &Value) -> Option<(String, u32, u32)> {
    match s(v, "kind")? {
        "NamedValue" => expr_pos(v),
        "ElementSelect" | "RangeSelect" | "MemberAccess" => base_name(v.get("value")?),
        "Conversion" => base_name(v.get("operand")?),
        // An output port connection is an assignment from the port.
        "Assignment" => base_name(v.get("left")?),
        _ => None,
    }
}

/// Second pass: every named value is a reference.
fn uses(v: &Value, out: &mut Vec<((String, u32, u32), String)>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| uses(i, out)),
        Value::Object(map) => {
            if s(v, "kind") == Some("NamedValue")
                && let (Some(p), Some(sym)) = (expr_pos(v), s(v, "symbol"))
            {
                out.push((p, addr_of(sym).to_owned()));
            }
            for (k, child) in map {
                if !k.starts_with("source_") {
                    uses(child, out);
                }
            }
        }
        _ => {}
    }
}

fn tag(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Module => "module",
        SymbolKind::Interface => "interface",
        SymbolKind::Port => "port",
        SymbolKind::Net => "net",
        SymbolKind::Variable => "variable",
        SymbolKind::Function => "subroutine",
        SymbolKind::Instance => "instance",
        _ => "parameter",
    }
}

fn location(path: &RepoPath, line: u32, col: u32) -> Result<Location, FrontendError> {
    let p = Position::new(line.max(1), col.max(1))
        .map_err(|e| FrontendError::Backend(e.to_string()))?;
    Ok(Location::new(path.clone(), p))
}

/// Converts slang's AST.
pub(crate) fn convert(
    ast: &Value,
    files: &BTreeMap<String, (RepoPath, Language)>,
    duplicates: &BTreeSet<String>,
    prov: &Provenance,
) -> Result<Facts, FrontendError> {
    let mut ctx = Ctx {
        files,
        duplicates,
        by_addr: HashMap::new(),
        decls: Vec::new(),
        seen: BTreeSet::new(),
        definitions: HashMap::new(),
        drives: BTreeSet::new(),
        actuals: HashMap::new(),
        instances: Vec::new(),
        unknown_ports: Vec::new(),
    };
    // Definitions first, so that instance bodies find their module.
    collect_definitions(ast, &mut ctx);
    ctx.walk(ast, None);

    let mut facts = Facts::default();
    let mut ids: HashMap<Key, SymbolId> = HashMap::new();
    for (key, _) in &ctx.decls {
        let id = SymbolId::new(format!(
            "sv:{}:{}:{}:{}:{}",
            tag(key.0),
            key.1,
            key.2,
            key.3,
            key.4
        ))
        .map_err(|e| FrontendError::Backend(e.to_string()))?;
        ids.insert(key.clone(), id);
    }
    for (key, parent) in &ctx.decls {
        let (path, lang) = &files[&key.1];
        facts.symbols.push(Symbol {
            id: ids[key].clone(),
            name: key.4.clone(),
            kind: key.0,
            language: *lang,
            location: location(path, key.2, key.3)?,
            parent: parent.as_ref().and_then(|p| ids.get(p).cloned()),
            provenance: prov.clone(),
        });
    }

    references(ast, &ctx, &ids, files, prov, &mut facts)?;
    Ok(facts)
}

/// Kind and detail of a resolved use at `pos`.
fn classify(ctx: &Ctx<'_>, pos: &Pos) -> (ReferenceKind, Option<String>) {
    match ctx.actuals.get(pos) {
        Some((_, port, inst, module)) if ctx.duplicates.contains(module) => (
            ReferenceKind::PortConnection,
            Some(format!(
                "connected to port {port} of {inst}; module {module} is defined more than once \
                 in this commit, so the port direction is not determined"
            )),
        ),
        Some((dir, port, inst, _)) => match dir.as_str() {
            "Out" => (
                ReferenceKind::Drive,
                Some(format!("driven by output port {port} of {inst}")),
            ),
            "In" => (
                ReferenceKind::Read,
                Some(format!("read by input port {port} of {inst}")),
            ),
            "" => (
                ReferenceKind::PortConnection,
                Some(format!(
                    "connected to port {port} of {inst} (module unknown)"
                )),
            ),
            d => (
                ReferenceKind::PortConnection,
                Some(format!(
                    "connected to {} port {port} of {inst}",
                    d.to_lowercase()
                )),
            ),
        },
        None if ctx.drives.contains(pos) => {
            (ReferenceKind::Drive, Some("assignment target".to_owned()))
        }
        None => (ReferenceKind::Read, None),
    }
}

/// The references: every named value, and every instantiation.
fn references(
    ast: &Value,
    ctx: &Ctx<'_>,
    ids: &HashMap<Key, SymbolId>,
    files: &BTreeMap<String, (RepoPath, Language)>,
    prov: &Provenance,
    facts: &mut Facts,
) -> Result<(), FrontendError> {
    let mut seen_refs = BTreeSet::new();
    let mut push = |facts: &mut Facts,
                    pos: &(String, u32, u32),
                    kind: ReferenceKind,
                    target: ReferenceTarget,
                    confidence: Confidence,
                    detail: Option<String>|
     -> Result<(), FrontendError> {
        let Some((path, _)) = files.get(&pos.0) else {
            return Ok(());
        };
        if !seen_refs.insert((pos.clone(), format!("{target:?}"), format!("{kind:?}"))) {
            return Ok(());
        }
        facts.references.push(Reference {
            kind,
            location: location(path, pos.1, pos.2)?,
            target,
            confidence,
            detail,
            provenance: prov.clone(),
        });
        Ok(())
    };

    let mut found = Vec::new();
    uses(ast, &mut found);
    for (pos, addr) in &found {
        let Some(key) = ctx.by_addr.get(addr) else {
            continue;
        };
        if (key.1.as_str(), key.2, key.3) == (pos.0.as_str(), pos.1, pos.2) {
            continue;
        }
        let Some(id) = ids.get(key) else {
            continue;
        };
        let (kind, detail) = classify(ctx, pos);
        push(
            facts,
            pos,
            kind,
            ReferenceTarget::Symbol { id: id.clone() },
            Confidence::Resolved,
            detail,
        )?;
    }
    for (pos, target, detail) in &ctx.instances {
        let (target, confidence, detail) = match target {
            Ok(key) if ctx.duplicates.contains(&key.4) => (
                ReferenceTarget::Unresolved {
                    name: key.4.clone(),
                },
                Confidence::Unresolved,
                format!(
                    "{detail}: module {} is defined more than once in this commit (several \
                     projects?); which definition this instance uses is not determined",
                    key.4
                ),
            ),
            Ok(key) => match ids.get(key) {
                Some(id) => (
                    ReferenceTarget::Symbol { id: id.clone() },
                    Confidence::Resolved,
                    detail.clone(),
                ),
                None => continue,
            },
            Err(name) => (
                ReferenceTarget::Unresolved { name: name.clone() },
                Confidence::Unresolved,
                detail.clone(),
            ),
        };
        push(
            facts,
            pos,
            ReferenceKind::Instantiation,
            target,
            confidence,
            Some(detail),
        )?;
    }
    // The port names of a module slang does not have: unresolved, so that
    // a later pass can link them (a Platform Designer system's generated
    // ports are named after its exports). slang gives no position for the
    // formal, so the connection's position stands for it.
    for (pos, port, module) in &ctx.unknown_ports {
        push(
            facts,
            pos,
            ReferenceKind::Use,
            ReferenceTarget::Unresolved { name: port.clone() },
            Confidence::Unresolved,
            Some(format!(
                "port of module {module}, which is not in the design"
            )),
        )?;
    }
    Ok(())
}

/// Registers every definition in the AST before the main walk.
fn collect_definitions(v: &Value, ctx: &mut Ctx<'_>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| collect_definitions(i, ctx)),
        Value::Object(map) => {
            if s(v, "kind") == Some("Definition") {
                let k = match s(v, "definitionKind") {
                    Some("Interface") => SymbolKind::Interface,
                    _ => SymbolKind::Module,
                };
                if let Some(key) = ctx.key(k, v) {
                    ctx.definitions
                        .insert((key.4.clone(), key.1.clone()), key.clone());
                }
            }
            for (k, child) in map {
                if !k.starts_with("source_") {
                    collect_definitions(child, ctx);
                }
            }
        }
        _ => {}
    }
}
