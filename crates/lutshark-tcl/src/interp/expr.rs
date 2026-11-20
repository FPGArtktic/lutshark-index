// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The `expr` language: parsing into a small tree and evaluation.
//!
//! Values are 64-bit integers, doubles or strings. Operators and their
//! precedence follow Tcl 8.6 (`expr(n)`); `&&`, `||` and `?:` evaluate their
//! operands lazily, so a `[command]` on the side not taken never runs.
//!
//! # Invariants
//!
//! * Parsing is pure; evaluation is the only place that runs commands or
//!   reads variables, and every evaluation counts as one interpreter step.
//! * Integer arithmetic never wraps: overflow is a Tcl error (Tcl would
//!   switch to big integers, which the sandbox does not support).
//! * Nesting of parentheses and unary operators is limited to
//!   [`MAX_NESTING`], so hostile input cannot exhaust the stack.

use std::cmp::Ordering;

use super::list::{format_double, parse_double, parse_int, parse_list};
use super::parser::{MAX_NESTING, Parser, Part, VarRef};
use super::{Interp, R, fail};

/// A value inside an expression.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ExprVal {
    /// Integer.
    Int(i64),
    /// Floating point.
    Dbl(f64),
    /// String (converted to a number on demand).
    Str(String),
}

impl ExprVal {
    /// The Tcl string representation.
    pub(crate) fn into_string(self) -> String {
        match self {
            Self::Int(i) => i.to_string(),
            Self::Dbl(d) => format_double(d),
            Self::Str(s) => s,
        }
    }

    fn string(&self) -> String {
        self.clone().into_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    I(i64),
    D(f64),
}

impl Num {
    #[allow(clippy::cast_precision_loss)] // Tcl converts integers to doubles the same way
    fn f(self) -> f64 {
        match self {
            Self::I(i) => i as f64,
            Self::D(d) => d,
        }
    }

    fn val(self) -> ExprVal {
        match self {
            Self::I(i) => ExprVal::Int(i),
            Self::D(d) => ExprVal::Dbl(d),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BOp {
    Pow,
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    Shl,
    Shr,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    StrEq,
    StrNe,
    In,
    Ni,
    BitAnd,
    BitXor,
    BitOr,
}

impl BOp {
    fn symbol(self) -> &'static str {
        match self {
            Self::Pow => "**",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Mod => "%",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::Lt => "<",
            Self::Gt => ">",
            Self::Le => "<=",
            Self::Ge => ">=",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::StrEq => "eq",
            Self::StrNe => "ne",
            Self::In => "in",
            Self::Ni => "ni",
            Self::BitAnd => "&",
            Self::BitXor => "^",
            Self::BitOr => "|",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UOp {
    Neg,
    Plus,
    BitNot,
    Not,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Lit(ExprVal),
    Var(VarRef),
    Cmd(usize, usize),
    Quoted(Vec<Part>),
    Unary(UOp, Box<Node>),
    Binary(BOp, Box<Node>, Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Ternary(Box<Node>, Box<Node>, Box<Node>),
    Func(String, Vec<Node>),
}

struct ExprParser<'s> {
    src: &'s str,
    b: &'s [u8],
    pos: usize,
    depth: usize,
    ops: usize,
}

/// Number of binary precedence levels (`||` = 1 ... `**` = 13).
const LEVELS: u8 = 13;

/// Maximum number of operators in one expression; bounds the depth of the
/// expression tree (a flat `1+1+...` chain nests one level per operator).
pub(crate) const MAX_EXPR_OPS: usize = 10_000;

/// A binary operator as seen by the parser.
#[derive(Clone, Copy)]
enum Bin {
    Or,
    And,
    Op(BOp),
}

impl<'s> ExprParser<'s> {
    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!(
            "syntax error in expression \"{}\": {what}",
            self.src
        ))
    }

    fn skip_ws(&mut self) {
        loop {
            match self.b.get(self.pos) {
                Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) => self.pos += 1,
                Some(b'\\') if self.b.get(self.pos + 1) == Some(&b'\n') => self.pos += 2,
                _ => return,
            }
        }
    }

    fn rest(&self) -> &'s str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn eat(&mut self, tok: &str) -> bool {
        self.skip_ws();
        if self.rest().starts_with(tok) {
            self.pos += tok.len();
            true
        } else {
            false
        }
    }

    fn word_op(&self, w: &str) -> bool {
        let r = self.rest();
        r.starts_with(w)
            && !r[w.len()..]
                .bytes()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
    }

    /// Recognises a binary operator of precedence `level` at the current
    /// position; returns it and its length.
    fn peek_op(&mut self, level: u8) -> Option<(BOp, usize)> {
        self.skip_ws();
        let r = self.rest();
        let one = |c: &str, not: &[&str], op: BOp| {
            (r.starts_with(c) && !not.iter().any(|n| r.starts_with(n))).then_some((op, c.len()))
        };
        match level {
            3 => one("|", &["||"], BOp::BitOr),
            4 => one("^", &[], BOp::BitXor),
            5 => one("&", &["&&"], BOp::BitAnd),
            6 => {
                if self.word_op("in") {
                    Some((BOp::In, 2))
                } else if self.word_op("ni") {
                    Some((BOp::Ni, 2))
                } else {
                    None
                }
            }
            7 => {
                if self.word_op("eq") {
                    Some((BOp::StrEq, 2))
                } else if self.word_op("ne") {
                    Some((BOp::StrNe, 2))
                } else {
                    None
                }
            }
            8 => one("==", &[], BOp::Eq).or_else(|| one("!=", &[], BOp::Ne)),
            9 => one("<=", &[], BOp::Le)
                .or_else(|| one(">=", &[], BOp::Ge))
                .or_else(|| one("<", &["<<"], BOp::Lt))
                .or_else(|| one(">", &[">>"], BOp::Gt)),
            10 => one("<<", &[], BOp::Shl).or_else(|| one(">>", &[], BOp::Shr)),
            11 => one("+", &[], BOp::Add).or_else(|| one("-", &[], BOp::Sub)),
            12 => one("*", &["**"], BOp::Mul)
                .or_else(|| one("/", &[], BOp::Div))
                .or_else(|| one("%", &[], BOp::Mod)),
            13 => one("**", &[], BOp::Pow),
            _ => None,
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return self.err("nesting too deep");
        }
        Ok(())
    }

    fn count_op(&mut self) -> Result<(), String> {
        self.ops += 1;
        if self.ops > MAX_EXPR_OPS {
            return self.err("expression too complex");
        }
        Ok(())
    }

    fn parse_ternary(&mut self) -> Result<Node, String> {
        self.enter()?;
        let cond = self.parse_climb(1)?;
        let node = if self.eat("?") {
            self.count_op()?;
            let a = self.parse_ternary()?;
            if !self.eat(":") {
                return self.err("missing \":\" in ternary");
            }
            let b = self.parse_ternary()?;
            Node::Ternary(Box::new(cond), Box::new(a), Box::new(b))
        } else {
            cond
        };
        self.depth -= 1;
        Ok(node)
    }

    /// Any binary operator at the current position, with its precedence
    /// level and length.
    fn peek_bin(&mut self) -> Option<(Bin, u8, usize)> {
        self.skip_ws();
        let r = self.rest();
        if r.starts_with("||") {
            return Some((Bin::Or, 1, 2));
        }
        if r.starts_with("&&") {
            return Some((Bin::And, 2, 2));
        }
        (3..=LEVELS).find_map(|level| {
            self.peek_op(level)
                .map(|(op, len)| (Bin::Op(op), level, len))
        })
    }

    /// Precedence climbing over the binary operators of level `min` and
    /// above. Left-associative operators loop; only `**` (right-associative)
    /// recurses at the same level and counts as nesting.
    fn parse_climb(&mut self, min: u8) -> Result<Node, String> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, level, len)) = self.peek_bin() {
            if level < min {
                break;
            }
            self.pos += len;
            self.count_op()?;
            let rhs = if level == LEVELS {
                self.enter()?;
                let r = self.parse_climb(LEVELS)?;
                self.depth -= 1;
                r
            } else {
                self.parse_climb(level + 1)?
            };
            lhs = match op {
                Bin::Or => Node::Or(Box::new(lhs), Box::new(rhs)),
                Bin::And => Node::And(Box::new(lhs), Box::new(rhs)),
                Bin::Op(o) => Node::Binary(o, Box::new(lhs), Box::new(rhs)),
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Node, String> {
        self.skip_ws();
        let op = match self.b.get(self.pos) {
            Some(b'-') => Some(UOp::Neg),
            Some(b'+') => Some(UOp::Plus),
            Some(b'~') => Some(UOp::BitNot),
            Some(b'!') => Some(UOp::Not),
            _ => None,
        };
        if let Some(op) = op {
            self.pos += 1;
            self.count_op()?;
            self.enter()?;
            let inner = self.parse_unary()?;
            self.depth -= 1;
            return Ok(Node::Unary(op, Box::new(inner)));
        }
        self.parse_primary()
    }

    fn sub_parser(&self) -> Parser<'s> {
        let mut p = Parser::new(self.src);
        p.pos = self.pos;
        p
    }

    fn parse_primary(&mut self) -> Result<Node, String> {
        self.skip_ws();
        let Some(&c) = self.b.get(self.pos) else {
            return self.err("premature end of expression");
        };
        match c {
            b'(' => {
                self.pos += 1;
                let n = self.parse_ternary()?;
                if !self.eat(")") {
                    return self.err("missing close parenthesis");
                }
                Ok(n)
            }
            b'$' => {
                let mut p = self.sub_parser();
                match p.parse_var().map_err(|e| e.message)? {
                    Some(v) => {
                        self.pos = p.pos;
                        Ok(Node::Var(v))
                    }
                    None => self.err("invalid character \"$\""),
                }
            }
            b'[' => {
                let mut p = self.sub_parser();
                let (s, e) = p.parse_bracket().map_err(|e| e.message)?;
                self.pos = p.pos;
                Ok(Node::Cmd(s, e))
            }
            b'"' => {
                let mut p = self.sub_parser();
                let parts = p.parse_quoted().map_err(|e| e.message)?;
                self.pos = p.pos;
                Ok(Node::Quoted(parts))
            }
            b'{' => {
                let mut p = self.sub_parser();
                let (text, _) = p.parse_braced().map_err(|e| e.message)?;
                self.pos = p.pos;
                Ok(Node::Lit(ExprVal::Str(text)))
            }
            b'0'..=b'9' | b'.' => self.parse_number(),
            c if c.is_ascii_alphabetic() || c == b'_' => self.parse_word(),
            _ => self.err(&format!(
                "invalid character \"{}\"",
                self.rest().chars().next().unwrap_or(' ')
            )),
        }
    }

    fn parse_number(&mut self) -> Result<Node, String> {
        let s = self.pos;
        let r = self.rest().to_ascii_lowercase();
        let len = if r.starts_with("0x") || r.starts_with("0b") || r.starts_with("0o") {
            2 + r[2..].bytes().take_while(u8::is_ascii_alphanumeric).count()
        } else {
            let b = r.as_bytes();
            let mut i = 0;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if b.get(i) == Some(&b'.') {
                i += 1;
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            if b.get(i) == Some(&b'e') {
                let mut j = i + 1;
                if matches!(b.get(j), Some(b'+' | b'-')) {
                    j += 1;
                }
                if b.get(j).is_some_and(u8::is_ascii_digit) {
                    while b.get(j).is_some_and(u8::is_ascii_digit) {
                        j += 1;
                    }
                    i = j;
                }
            }
            i
        };
        let text = &self.src[s..s + len];
        self.pos = s + len;
        if let Some(i) = parse_int(text) {
            return Ok(Node::Lit(ExprVal::Int(i)));
        }
        if (!text.starts_with('0') || text.contains(['.', 'e', 'E']) || text == "0")
            && let Some(d) = parse_double(text)
        {
            return Ok(Node::Lit(ExprVal::Dbl(d)));
        }
        self.err(&format!("bad number \"{text}\""))
    }

    fn parse_word(&mut self) -> Result<Node, String> {
        let s = self.pos;
        while self
            .b
            .get(self.pos)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        {
            self.pos += 1;
        }
        let word = self.src[s..self.pos].to_owned();
        self.skip_ws();
        if self.b.get(self.pos) == Some(&b'(') {
            self.pos += 1;
            let mut args = Vec::new();
            if !self.eat(")") {
                loop {
                    args.push(self.parse_ternary()?);
                    if self.eat(")") {
                        break;
                    }
                    if !self.eat(",") {
                        return self.err("missing close parenthesis in function call");
                    }
                }
            }
            return Ok(Node::Func(word, args));
        }
        match word.to_ascii_lowercase().as_str() {
            "true" | "false" | "yes" | "no" | "on" | "off" => Ok(Node::Lit(ExprVal::Str(word))),
            "inf" => Ok(Node::Lit(ExprVal::Dbl(f64::INFINITY))),
            _ => self.err(&format!("invalid bareword \"{word}\"")),
        }
    }
}

fn parse(src: &str) -> Result<Node, String> {
    let mut p = ExprParser {
        src,
        b: src.as_bytes(),
        pos: 0,
        depth: 0,
        ops: 0,
    };
    p.skip_ws();
    if p.pos >= p.b.len() {
        return p.err("empty expression");
    }
    let n = p.parse_ternary()?;
    p.skip_ws();
    if p.pos < p.b.len() {
        return p.err("extra tokens at end of expression");
    }
    Ok(n)
}

/// Evaluates an expression. `base` is the file offset of `code` if it is
/// literal source text (used for the locations of nested commands).
pub(crate) fn eval(it: &mut Interp<'_>, code: &str, base: Option<usize>) -> R<ExprVal> {
    it.step()?;
    let node = parse(code).or_else(fail)?;
    eval_node(it, code, base, &node)
}

/// Evaluates an expression and converts the result to a boolean.
pub(crate) fn eval_bool(it: &mut Interp<'_>, code: &str, base: Option<usize>) -> R<bool> {
    let v = eval(it, code, base)?;
    to_bool(&v)
}

fn eval_node(it: &mut Interp<'_>, code: &str, base: Option<usize>, n: &Node) -> R<ExprVal> {
    Ok(match n {
        Node::Lit(v) => v.clone(),
        Node::Var(v) => {
            let name = it.var_name(code, v, base)?;
            ExprVal::Str(it.get_var(&name)?)
        }
        Node::Cmd(s, e) => {
            let script = code.get(*s..*e).unwrap_or("");
            ExprVal::Str(it.eval_code(script, base.map(|b| b + s))?)
        }
        Node::Quoted(parts) => ExprVal::Str(it.subst_parts(code, parts, base)?),
        Node::Unary(op, x) => {
            let v = eval_node(it, code, base, x)?;
            unary(*op, &v)?
        }
        Node::Binary(op, a, b) => {
            let a = eval_node(it, code, base, a)?;
            let b = eval_node(it, code, base, b)?;
            binary(*op, &a, &b)?
        }
        Node::And(a, b) => {
            let a = eval_node(it, code, base, a)?;
            let r = to_bool(&a)? && {
                let b = eval_node(it, code, base, b)?;
                to_bool(&b)?
            };
            ExprVal::Int(i64::from(r))
        }
        Node::Or(a, b) => {
            let a = eval_node(it, code, base, a)?;
            let r = to_bool(&a)? || {
                let b = eval_node(it, code, base, b)?;
                to_bool(&b)?
            };
            ExprVal::Int(i64::from(r))
        }
        Node::Ternary(c, a, b) => {
            let c = eval_node(it, code, base, c)?;
            if to_bool(&c)? {
                eval_node(it, code, base, a)?
            } else {
                eval_node(it, code, base, b)?
            }
        }
        Node::Func(name, args) => {
            let mut vals = Vec::with_capacity(args.len());
            for a in args {
                vals.push(eval_node(it, code, base, a)?);
            }
            func(name, &vals)?
        }
    })
}

fn num_opt(v: &ExprVal) -> Option<Num> {
    match v {
        ExprVal::Int(i) => Some(Num::I(*i)),
        ExprVal::Dbl(d) => Some(Num::D(*d)),
        ExprVal::Str(s) => parse_int(s)
            .map(Num::I)
            .or_else(|| parse_double(s).map(Num::D)),
    }
}

fn num(v: &ExprVal, op: &str) -> R<Num> {
    match num_opt(v) {
        Some(n) => Ok(n),
        None => match v {
            ExprVal::Str(s) if s.is_empty() => {
                fail(format!("can't use empty string as operand of \"{op}\""))
            }
            _ => fail(format!(
                "can't use non-numeric string as operand of \"{op}\""
            )),
        },
    }
}

fn int(v: &ExprVal, op: &str) -> R<i64> {
    match num(v, op)? {
        Num::I(i) => Ok(i),
        Num::D(_) => fail(format!(
            "can't use floating-point value as operand of \"{op}\""
        )),
    }
}

/// Converts a value to a Tcl boolean.
pub(crate) fn to_bool(v: &ExprVal) -> R<bool> {
    match v {
        ExprVal::Int(i) => Ok(*i != 0),
        ExprVal::Dbl(d) => Ok(*d != 0.0),
        ExprVal::Str(s) => str_bool(s).map_or_else(
            || fail(format!("expected boolean value but got \"{s}\"")),
            Ok,
        ),
    }
}

/// Parses a Tcl boolean string (numbers, `true`/`false`, `yes`/`no`,
/// `on`/`off` and unique prefixes, any case).
pub(crate) fn str_bool(s: &str) -> Option<bool> {
    if let Some(n) = parse_int(s) {
        return Some(n != 0);
    }
    if let Some(d) = parse_double(s) {
        return Some(d != 0.0);
    }
    let l = s.trim().to_ascii_lowercase();
    if l.is_empty() {
        return None;
    }
    let pre = |w: &str| w.starts_with(&l);
    if pre("true") || pre("yes") || l == "on" {
        Some(true)
    } else if pre("false") || (l.len() >= 2 && pre("off")) || pre("no") {
        Some(false)
    } else {
        None
    }
}

const OVERFLOW: &str = "integer overflow (big integers are not supported in the sandbox)";

fn checked(v: Option<i64>) -> R<ExprVal> {
    v.map(ExprVal::Int).map_or_else(|| fail(OVERFLOW), Ok)
}

fn dbl(x: f64, a: f64, b: f64) -> R<ExprVal> {
    if x.is_nan() {
        return fail("domain error: argument not in valid range");
    }
    if x.is_infinite() && a.is_finite() && b.is_finite() {
        return fail("floating-point value too large to represent");
    }
    Ok(ExprVal::Dbl(x))
}

fn unary(op: UOp, v: &ExprVal) -> R<ExprVal> {
    match op {
        UOp::Neg => match num(v, "-")? {
            Num::I(i) => checked(i.checked_neg()),
            Num::D(d) => Ok(ExprVal::Dbl(-d)),
        },
        UOp::Plus => Ok(num(v, "+")?.val()),
        UOp::BitNot => Ok(ExprVal::Int(!int(v, "~")?)),
        UOp::Not => Ok(ExprVal::Int(i64::from(!to_bool(v)?))),
    }
}

fn compare(a: &ExprVal, b: &ExprVal) -> Option<Ordering> {
    match (num_opt(a), num_opt(b)) {
        (Some(Num::I(x)), Some(Num::I(y))) => Some(x.cmp(&y)),
        (Some(x), Some(y)) => x.f().partial_cmp(&y.f()),
        _ => Some(a.string().cmp(&b.string())),
    }
}

fn binary(op: BOp, a: &ExprVal, b: &ExprVal) -> R<ExprVal> {
    let sym = op.symbol();
    let truth = |x: bool| Ok(ExprVal::Int(i64::from(x)));
    match op {
        BOp::Add | BOp::Sub | BOp::Mul | BOp::Div | BOp::Mod | BOp::Pow => {
            arith(op, num(a, sym)?, num(b, sym)?)
        }
        BOp::Shl | BOp::Shr => {
            let (x, n) = (int(a, sym)?, int(b, sym)?);
            if n < 0 {
                return fail("negative shift argument");
            }
            if op == BOp::Shr {
                return Ok(ExprVal::Int(if n >= 64 { x >> 63 } else { x >> n }));
            }
            if x == 0 {
                return Ok(ExprVal::Int(0));
            }
            let n = u32::try_from(n).map_or_else(|_| fail(OVERFLOW), Ok)?;
            let r = x.checked_shl(n).filter(|r| r >> n == x);
            checked(r)
        }
        BOp::Lt => truth(compare(a, b) == Some(Ordering::Less)),
        BOp::Gt => truth(compare(a, b) == Some(Ordering::Greater)),
        BOp::Le => truth(matches!(
            compare(a, b),
            Some(Ordering::Less | Ordering::Equal)
        )),
        BOp::Ge => truth(matches!(
            compare(a, b),
            Some(Ordering::Greater | Ordering::Equal)
        )),
        BOp::Eq => truth(compare(a, b) == Some(Ordering::Equal)),
        BOp::Ne => truth(compare(a, b) != Some(Ordering::Equal)),
        BOp::StrEq => truth(a.string() == b.string()),
        BOp::StrNe => truth(a.string() != b.string()),
        BOp::In | BOp::Ni => {
            let list = parse_list(&b.string()).or_else(fail)?;
            let needle = a.string();
            let found = list.contains(&needle);
            truth(found == (op == BOp::In))
        }
        BOp::BitAnd => Ok(ExprVal::Int(int(a, sym)? & int(b, sym)?)),
        BOp::BitXor => Ok(ExprVal::Int(int(a, sym)? ^ int(b, sym)?)),
        BOp::BitOr => Ok(ExprVal::Int(int(a, sym)? | int(b, sym)?)),
    }
}

fn arith(op: BOp, a: Num, b: Num) -> R<ExprVal> {
    if let (Num::I(x), Num::I(y)) = (a, b) {
        return match op {
            BOp::Add => checked(x.checked_add(y)),
            BOp::Sub => checked(x.checked_sub(y)),
            BOp::Mul => checked(x.checked_mul(y)),
            BOp::Div => {
                if y == 0 {
                    return fail("divide by zero");
                }
                let q = x.checked_div(y);
                checked(q.map(|q| {
                    if x % y != 0 && ((x < 0) != (y < 0)) {
                        q - 1
                    } else {
                        q
                    }
                }))
            }
            BOp::Mod => {
                if y == 0 {
                    return fail("divide by zero");
                }
                let r = x.checked_rem(y).unwrap_or(0);
                Ok(ExprVal::Int(if r != 0 && ((r < 0) != (y < 0)) {
                    r + y
                } else {
                    r
                }))
            }
            _ => int_pow(x, y),
        };
    }
    let (x, y) = (a.f(), b.f());
    match op {
        BOp::Add => dbl(x + y, x, y),
        BOp::Sub => dbl(x - y, x, y),
        BOp::Mul => dbl(x * y, x, y),
        BOp::Div => {
            if y == 0.0 {
                return fail("divide by zero");
            }
            dbl(x / y, x, y)
        }
        BOp::Mod => fail("can't use floating-point value as operand of \"%\""),
        _ => dbl(x.powf(y), x, y),
    }
}

fn int_pow(x: i64, y: i64) -> R<ExprVal> {
    if y < 0 {
        return match x {
            0 => fail("exponentiation of zero by negative power"),
            1 => Ok(ExprVal::Int(1)),
            -1 => Ok(ExprVal::Int(if y % 2 == 0 { 1 } else { -1 })),
            _ => Ok(ExprVal::Int(0)),
        };
    }
    match u32::try_from(y) {
        Ok(e) => checked(x.checked_pow(e)),
        Err(_) if matches!(x, 0 | 1) => Ok(ExprVal::Int(x)),
        Err(_) if x == -1 => Ok(ExprVal::Int(if y % 2 == 0 { 1 } else { -1 })),
        Err(_) => fail(OVERFLOW),
    }
}

fn to_int(d: f64) -> R<i64> {
    #[allow(clippy::cast_precision_loss)] // bounds check against the i64 range
    let ok = d.is_finite() && d >= i64::MIN as f64 && d < i64::MAX as f64;
    if !ok {
        return fail(OVERFLOW);
    }
    #[allow(clippy::cast_possible_truncation)] // range checked above
    Ok(d as i64)
}

fn func(name: &str, args: &[ExprVal]) -> R<ExprVal> {
    let arity = |n: usize| -> R<()> {
        match args.len().cmp(&n) {
            Ordering::Less => fail(format!("too few arguments for math function \"{name}\"")),
            Ordering::Greater => fail(format!("too many arguments for math function \"{name}\"")),
            Ordering::Equal => Ok(()),
        }
    };
    let f1 = |g: fn(f64) -> f64| -> R<ExprVal> {
        arity(1)?;
        let x = num(&args[0], name)?.f();
        dbl(g(x), x, 0.0)
    };
    let f2 = |g: fn(f64, f64) -> f64| -> R<ExprVal> {
        arity(2)?;
        let (x, y) = (num(&args[0], name)?.f(), num(&args[1], name)?.f());
        dbl(g(x, y), x, y)
    };
    match name {
        "abs" => {
            arity(1)?;
            match num(&args[0], name)? {
                Num::I(i) => checked(i.checked_abs()),
                Num::D(d) => Ok(ExprVal::Dbl(d.abs())),
            }
        }
        "int" | "wide" | "entier" => {
            arity(1)?;
            match num(&args[0], name)? {
                Num::I(i) => Ok(ExprVal::Int(i)),
                Num::D(d) => Ok(ExprVal::Int(to_int(d.trunc())?)),
            }
        }
        "round" => {
            arity(1)?;
            match num(&args[0], name)? {
                Num::I(i) => Ok(ExprVal::Int(i)),
                Num::D(d) => Ok(ExprVal::Int(to_int(d.round())?)),
            }
        }
        "double" => {
            arity(1)?;
            Ok(ExprVal::Dbl(num(&args[0], name)?.f()))
        }
        "bool" => {
            arity(1)?;
            Ok(ExprVal::Int(i64::from(to_bool(&args[0])?)))
        }
        "floor" => f1(f64::floor),
        "ceil" => f1(f64::ceil),
        "sqrt" => f1(f64::sqrt),
        "exp" => f1(f64::exp),
        "log" => f1(f64::ln),
        "log10" => f1(f64::log10),
        "sin" => f1(f64::sin),
        "cos" => f1(f64::cos),
        "tan" => f1(f64::tan),
        "asin" => f1(f64::asin),
        "acos" => f1(f64::acos),
        "atan" => f1(f64::atan),
        "pow" => f2(f64::powf),
        "fmod" => f2(|x, y| if y == 0.0 { f64::NAN } else { x % y }),
        "hypot" => f2(f64::hypot),
        "atan2" => f2(f64::atan2),
        "min" | "max" => {
            if args.is_empty() {
                return fail(format!("too few arguments for math function \"{name}\""));
            }
            let mut best = num(&args[0], name)?;
            for a in &args[1..] {
                let n = num(a, name)?;
                let min = name == "min";
                let better = match (n, best) {
                    (Num::I(x), Num::I(y)) => {
                        if min {
                            x < y
                        } else {
                            x > y
                        }
                    }
                    _ => {
                        if min {
                            n.f() < best.f()
                        } else {
                            n.f() > best.f()
                        }
                    }
                };
                if better {
                    best = n;
                }
            }
            Ok(best.val())
        }
        _ => fail(format!("invalid command name \"tcl::mathfunc::{name}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Node {
        parse(s).unwrap()
    }

    #[test]
    fn precedence() {
        assert_eq!(
            p("1+2*3"),
            Node::Binary(
                BOp::Add,
                Box::new(Node::Lit(ExprVal::Int(1))),
                Box::new(Node::Binary(
                    BOp::Mul,
                    Box::new(Node::Lit(ExprVal::Int(2))),
                    Box::new(Node::Lit(ExprVal::Int(3)))
                ))
            )
        );
        assert!(matches!(p("1 < 2 && 3 eq 4"), Node::And(..)));
        assert!(matches!(p("$a in {x y}"), Node::Binary(BOp::In, ..)));
        assert!(
            matches!(p("2 ** 3 ** 2"), Node::Binary(BOp::Pow, _, r) if matches!(*r, Node::Binary(BOp::Pow, ..)))
        );
        assert!(matches!(p("1 ? 2 : 3 ? 4 : 5"), Node::Ternary(..)));
    }

    #[test]
    fn syntax_errors() {
        for bad in ["", "1 +", "(1", "1 2", "foo", "1 ? 2", "$", "0x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let deep = format!("{}1{}", "(".repeat(400), ")".repeat(400));
        assert!(parse(&deep).is_err());
        let ok = format!("{}1{}", "(".repeat(200), ")".repeat(200));
        assert!(parse(&ok).is_ok());
        let long = "1+".repeat(MAX_EXPR_OPS + 1) + "1";
        assert!(parse(&long).is_err());
    }

    #[test]
    fn arithmetic_semantics() {
        let i = |v: R<ExprVal>| match v {
            Ok(ExprVal::Int(i)) => i,
            other => panic!("{other:?}"),
        };
        assert_eq!(i(arith(BOp::Div, Num::I(7), Num::I(2))), 3);
        assert_eq!(i(arith(BOp::Div, Num::I(-7), Num::I(2))), -4);
        assert_eq!(i(arith(BOp::Mod, Num::I(-7), Num::I(2))), 1);
        assert_eq!(i(arith(BOp::Mod, Num::I(7), Num::I(-2))), -1);
        assert_eq!(i(arith(BOp::Pow, Num::I(2), Num::I(10))), 1024);
        assert_eq!(i(arith(BOp::Pow, Num::I(2), Num::I(-1))), 0);
        assert!(arith(BOp::Div, Num::I(1), Num::I(0)).is_err());
        assert!(arith(BOp::Div, Num::D(1.0), Num::I(0)).is_err());
        assert!(arith(BOp::Mul, Num::I(i64::MAX), Num::I(2)).is_err());
        assert!(arith(BOp::Div, Num::I(i64::MIN), Num::I(-1)).is_err());
        assert!(arith(BOp::Mod, Num::D(1.0), Num::I(2)).is_err());
    }

    #[test]
    fn booleans() {
        assert_eq!(str_bool("true"), Some(true));
        assert_eq!(str_bool("No"), Some(false));
        assert_eq!(str_bool("off"), Some(false));
        assert_eq!(str_bool("o"), None);
        assert_eq!(str_bool("0x10"), Some(true));
        assert_eq!(str_bool("abc"), None);
    }

    #[test]
    fn functions() {
        let f = |n: &str, a: &[ExprVal]| func(n, a).unwrap().into_string();
        assert_eq!(f("abs", &[ExprVal::Int(-3)]), "3");
        assert_eq!(f("int", &[ExprVal::Dbl(-3.7)]), "-3");
        assert_eq!(f("round", &[ExprVal::Dbl(2.5)]), "3");
        assert_eq!(f("round", &[ExprVal::Dbl(-2.5)]), "-3");
        assert_eq!(f("floor", &[ExprVal::Dbl(2.5)]), "2.0");
        assert_eq!(f("sqrt", &[ExprVal::Int(16)]), "4.0");
        assert_eq!(f("pow", &[ExprVal::Int(2), ExprVal::Int(3)]), "8.0");
        assert_eq!(
            f(
                "max",
                &[ExprVal::Int(2), ExprVal::Str("7".into()), ExprVal::Int(3)]
            ),
            "7"
        );
        assert_eq!(f("min", &[ExprVal::Int(2), ExprVal::Dbl(1.5)]), "1.5");
        assert_eq!(f("double", &[ExprVal::Int(2)]), "2.0");
        assert!(func("sqrt", &[ExprVal::Int(-1)]).is_err());
        assert!(func("nosuch", &[]).is_err());
        assert!(func("abs", &[]).is_err());
    }
}
