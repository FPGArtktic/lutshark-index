// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! What a name does where it appears, from the syntax tree.
//!
//! Name resolution says which declaration a name refers to, not whether
//! the name is assigned or read there. This walk collects the positions
//! that settle it: the base name of every assignment target (signal,
//! variable, force and release assignments, also inside processes,
//! subprograms, `if`, `case`, loops, blocks and generate statements), the
//! actual of every port association with its formal, and the name of every
//! instantiated unit. Positions are the start of the name as `vhdl_lang`
//! reports it (zero-based line, UTF-16 column), so they can be matched
//! with the positions of resolved references.

use std::collections::{BTreeMap, BTreeSet};

use vhdl_lang::ast::{
    ActualPart, AnyDesignUnit, AnyPrimaryUnit, AnySecondaryUnit, AssociationElement,
    ConcurrentStatement, ConditionalExpression, Declaration, DesignFile, ElementAssociation,
    Expression, GenerateBody, InstantiatedUnit, LabeledConcurrentStatement,
    LabeledSequentialStatement, SequentialStatement, Target,
};
use vhdl_lang::{Position, Token, TokenSpan, ast::token_range::WithTokenSpan};

/// A position as `vhdl_lang` reports it: zero-based line and column.
pub(crate) type Pos = (u32, u32);

pub(crate) fn key(p: Position) -> Pos {
    (p.line, p.character)
}

/// The actual of one port association.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Actual {
    /// Start of the formal (the port name), if the association is named.
    pub(crate) formal: Option<Pos>,
    /// Label of the instance.
    pub(crate) instance: Option<String>,
}

/// The roles found in one file.
#[derive(Debug, Default)]
pub(crate) struct Roles {
    /// Starts of assignment target base names.
    pub(crate) targets: BTreeSet<Pos>,
    /// Starts of port actuals that are plain names.
    pub(crate) actuals: BTreeMap<Pos, Actual>,
    /// Spans (start, end) of instantiated unit names.
    pub(crate) units: Vec<(Pos, Pos)>,
}

impl Roles {
    /// Whether `pos` lies inside the name of an instantiated unit.
    pub(crate) fn in_unit_name(&self, pos: Pos) -> bool {
        self.units.iter().any(|(s, e)| *s <= pos && pos <= *e)
    }
}

/// Collects the roles of a parsed file.
pub(crate) fn collect(file: &DesignFile) -> Roles {
    let mut roles = Roles::default();
    for (tokens, unit) in &file.design_units {
        let mut w = Walker {
            tokens,
            roles: &mut roles,
        };
        match unit {
            AnyDesignUnit::Primary(AnyPrimaryUnit::Entity(e)) => {
                w.declarations(&e.decl);
                w.concurrent(&e.statements);
            }
            AnyDesignUnit::Primary(AnyPrimaryUnit::Package(p)) => w.declarations(&p.decl),
            AnyDesignUnit::Secondary(AnySecondaryUnit::Architecture(a)) => {
                w.declarations(&a.decl);
                w.concurrent(&a.statements);
            }
            AnyDesignUnit::Secondary(AnySecondaryUnit::PackageBody(b)) => {
                w.declarations(&b.decl);
            }
            AnyDesignUnit::Primary(_) => {}
        }
    }
    roles
}

struct Walker<'a> {
    tokens: &'a Vec<Token>,
    roles: &'a mut Roles,
}

impl Walker<'_> {
    fn start(&self, span: TokenSpan) -> Pos {
        key(span.pos(self.tokens).start())
    }

    fn end(&self, span: TokenSpan) -> Pos {
        key(span.pos(self.tokens).end())
    }

    fn declarations(&mut self, decls: &[WithTokenSpan<Declaration>]) {
        for d in decls {
            if let Declaration::SubprogramBody(body) = &d.item {
                self.declarations(&body.declarations);
                self.sequential(&body.statements);
            }
        }
    }

    fn concurrent(&mut self, statements: &[LabeledConcurrentStatement]) {
        for s in statements {
            match &s.statement.item {
                ConcurrentStatement::Process(p) => {
                    self.declarations(&p.decl);
                    self.sequential(&p.statements);
                }
                ConcurrentStatement::Assignment(a) => self.target(&a.assignment.target),
                ConcurrentStatement::Instance(inst) => {
                    let name = match &inst.unit {
                        InstantiatedUnit::Component(n)
                        | InstantiatedUnit::Entity(n, _)
                        | InstantiatedUnit::Configuration(n) => n,
                    };
                    let span = (self.start(name.span), self.end(name.span));
                    self.roles.units.push(span);
                    let label = s.label.tree.as_ref().map(|i| i.item.name_utf8());
                    if let Some(map) = &inst.port_map {
                        for el in &map.list.items {
                            self.actual(el, label.clone());
                        }
                    }
                }
                ConcurrentStatement::Block(b) => {
                    self.declarations(&b.decl);
                    self.concurrent(&b.statements);
                }
                ConcurrentStatement::ForGenerate(g) => self.generate(&g.body),
                ConcurrentStatement::IfGenerate(g) => {
                    for c in &g.conds.conditionals {
                        self.generate(&c.item);
                    }
                    if let Some((body, _)) = &g.conds.else_item {
                        self.generate(body);
                    }
                }
                ConcurrentStatement::CaseGenerate(g) => {
                    for alt in &g.sels.alternatives {
                        self.generate(&alt.item);
                    }
                }
                ConcurrentStatement::ProcedureCall(_) | ConcurrentStatement::Assert(_) => {}
            }
        }
    }

    fn generate(&mut self, body: &GenerateBody) {
        if let Some((decls, _)) = &body.decl {
            self.declarations(decls);
        }
        self.concurrent(&body.statements);
    }

    fn sequential(&mut self, statements: &[LabeledSequentialStatement]) {
        for s in statements {
            match &s.statement.item {
                SequentialStatement::VariableAssignment(a) => self.target(&a.target),
                SequentialStatement::SignalAssignment(a) => self.target(&a.target),
                SequentialStatement::SignalForceAssignment(a) => self.target(&a.target),
                SequentialStatement::SignalReleaseAssignment(a) => self.target(&a.target),
                SequentialStatement::If(i) => {
                    for c in &i.conds.conditionals {
                        self.sequential(&c.item);
                    }
                    if let Some((body, _)) = &i.conds.else_item {
                        self.sequential(body);
                    }
                }
                SequentialStatement::Case(c) => {
                    for alt in &c.alternatives {
                        self.sequential(&alt.item);
                    }
                }
                SequentialStatement::Loop(l) => self.sequential(&l.statements),
                _ => {}
            }
        }
    }

    fn target(&mut self, target: &WithTokenSpan<Target>) {
        match &target.item {
            Target::Name(_) => {
                let p = self.start(target.span);
                self.roles.targets.insert(p);
            }
            Target::Aggregate(elements) => {
                for e in elements {
                    let expr = match &e.item {
                        ElementAssociation::Positional(x) | ElementAssociation::Named(_, x) => x,
                    };
                    if matches!(expr.item, Expression::Name(_)) {
                        let p = self.start(expr.span);
                        self.roles.targets.insert(p);
                    }
                }
            }
        }
    }

    fn actual(&mut self, el: &AssociationElement, instance: Option<String>) {
        let ActualPart::Expression(ConditionalExpression::Simple(Expression::Name(_))) =
            &el.actual.item
        else {
            return;
        };
        let formal = el.formal.as_ref().map(|f| self.start(f.span));
        let p = self.start(el.actual.span);
        self.roles.actuals.insert(p, Actual { formal, instance });
    }
}
