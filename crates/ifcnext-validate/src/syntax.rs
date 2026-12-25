//! Lexer and parser of the formula language.
//!
//! ```text
//! formula  := ['='] expr
//! expr     := implies
//! implies  := or ['implies' implies]                 (right-associative)
//! or       := and {('or' | '||' | 'xor') and}
//! and      := not {('and' | '&&') not}
//! not      := 'not' not | cmp
//! cmp      := concat [cmpop concat | ['not'] 'in' concat
//!                     | ['not'] 'between' concat 'and' concat
//!                     | 'is' ['not'] ('null' | 'empty')]
//! cmpop    := '==' | '=' | '!=' | '<>' | '<' | '<=' | '>' | '>=' | '=~' | '!~'
//! concat   := sum {'&' sum}
//! sum      := prod {('+' | '-') prod}
//! prod     := unary {('*' | '/' | '%') unary}
//! unary    := ('-' | '+' | '!') unary | pow
//! pow      := postfix ['^' unary]                     (right-associative)
//! postfix  := primary {'.' field | field}             ([Type].[Mark], [Type][Mark])
//! primary  := number | string | field | 'true' | 'false' | 'null' | 'it' | 'outer'
//!           | name '(' [expr {',' expr}] ')' | '(' expr {',' expr} ')'
//! field    := '[' text ']'                            (']]' is a literal ']')
//! ```
//!
//! Strings use `'` or `"`. A backslash is kept as it is, so regular
//! expressions are written as they are (`'^D-\d{3}$'`); only `\'` / `\"`
//! (the quote of the string) and a doubled quote (`''`) stand for the quote.

use crate::value::{is_long_integer, parse_num, Value};
use std::fmt;

/// A position in the source: byte offsets `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    /// First byte.
    pub start: usize,
    /// One past the last byte.
    pub end: usize,
}

impl Span {
    fn new(start: usize, end: usize) -> Span {
        Span { start, end }
    }
    fn to(self, other: Span) -> Span {
        Span { start: self.start.min(other.start), end: self.end.max(other.end) }
    }
}

/// A syntax or compile error at a place in a formula.
#[derive(Clone, Debug, PartialEq)]
pub struct SyntaxError {
    /// What is wrong.
    pub message: String,
    /// Where.
    pub span: Span,
}

impl SyntaxError {
    pub(crate) fn new(message: impl Into<String>, span: Span) -> SyntaxError {
        SyntaxError { message: message.into(), span }
    }
    /// 1-based line and column (in characters) of the start of the error.
    pub fn line_col(&self, src: &str) -> (usize, usize) {
        let at = self.span.start.min(src.len());
        let before = &src[..floor_char(src, at)];
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        (line, col)
    }
    /// The error with the line of the source and a caret under the place:
    ///
    /// ```text
    /// 1:9: unknown function "lenght" (did you mean "length"?)
    ///   lenght([Mark]) > 3
    ///   ^^^^^^
    /// ```
    pub fn render(&self, src: &str) -> String {
        let (line, col) = self.line_col(src);
        let text = src.lines().nth(line - 1).unwrap_or("");
        let width = {
            let s = floor_char(src, self.span.start.min(src.len()));
            let e = floor_char(src, self.span.end.min(src.len())).max(s);
            src[s..e].lines().next().map_or(1, |l| l.chars().count().max(1))
        };
        format!("{line}:{col}: {}\n  {text}\n  {}{}", self.message, " ".repeat(col - 1), "^".repeat(width))
    }
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Largest char boundary `<= i`.
fn floor_char(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

// ------------------------------------------------------------------- tokens

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Field(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
    Dot,
    End,
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::Num(n) => format!("number {n}"),
            Tok::Str(s) => format!("text {s:?}"),
            Tok::Field(f) => format!("[{f}]"),
            Tok::Ident(i) => format!("{i:?}"),
            Tok::Op(o) => format!("\"{o}\""),
            Tok::LParen => "\"(\"".into(),
            Tok::RParen => "\")\"".into(),
            Tok::Comma => "\",\"".into(),
            Tok::Dot => "\".\"".into(),
            Tok::End => "the end of the formula".into(),
        }
    }
}

/// Operators, longest first. `≤ ≥ ≠` are accepted for `<= >= !=`.
const OPS: [&str; 23] = ["==", "!=", "<>", "<=", ">=", "=~", "!~", "&&", "||", "≤", "≥", "≠", "=", "<", ">", "+", "-", "*", "/", "%", "^", "&", "!"];

/// Deepest nesting of parentheses, calls and operators (each operand of an
/// arithmetic chain like `a + b + c` counts as a level; `and`, `or`, `xor` and
/// `&` chains are balanced trees, any length): a formula is small, a deeper
/// one is an attack on the stack. Compiling and evaluating recurse once per
/// level; 64 levels fit in a 1 MiB stack even in a debug build.
pub const MAX_DEPTH: usize = 64;

/// Deepest syntax tree accepted: `MAX_DEPTH` levels of nesting plus the few
/// levels of balanced chains (`a and b and ...`, `a & b & ...`) inside them.
const MAX_TREE_DEPTH: usize = MAX_DEPTH + 32;

/// Longest formula accepted, in bytes.
pub const MAX_LEN: usize = 64 * 1024;

fn lex(src: &str) -> Result<Vec<(Tok, Span)>, SyntaxError> {
    let mut lexer = Lexer { src, bytes: src.as_bytes(), pos: 0, toks: Vec::new() };
    while let Some(&first) = lexer.bytes.get(lexer.pos) {
        if first.is_ascii_whitespace() {
            lexer.pos += 1;
            continue;
        }
        let start = lexer.pos;
        let tok = lexer.token(first)?;
        lexer.toks.push((tok, lexer.span_from(start)));
    }
    lexer.toks.push((Tok::End, lexer.span_from(src.len())));
    Ok(lexer.toks)
}

struct Lexer<'s> {
    src: &'s str,
    bytes: &'s [u8],
    pos: usize,
    toks: Vec<(Tok, Span)>,
}

impl Lexer<'_> {
    /// The token at `pos`, whose first byte is `first`; `pos` moves past it.
    fn token(&mut self, first: u8) -> Result<Tok, SyntaxError> {
        match first {
            b'(' => Ok(self.single(Tok::LParen)),
            b')' => Ok(self.single(Tok::RParen)),
            // `;` separates arguments in Excel / Revit locales that use `,` for decimals
            b',' | b';' => Ok(self.single(Tok::Comma)),
            b'[' => self.field(),
            b'\'' | b'"' => self.text(first),
            b'0'..=b'9' => self.number(),
            b'.' if self.is_fraction() => self.number(),
            b'.' => Ok(self.single(Tok::Dot)),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => Ok(self.name()),
            _ => self.operator(),
        }
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(start, self.pos)
    }

    /// The byte after the one at `pos`.
    fn second(&self) -> Option<u8> {
        self.bytes.get(self.pos + 1).copied()
    }

    fn single(&mut self, tok: Tok) -> Tok {
        self.pos += 1;
        tok
    }

    /// `[name]`, where `]]` is a literal `]`.
    fn field(&mut self) -> Result<Tok, SyntaxError> {
        let start = self.pos;
        let mut name = String::new();
        self.pos += 1;
        loop {
            let Some(ch) = self.src[self.pos..].chars().next() else {
                return Err(SyntaxError::new("unclosed \"[\": a field name ends with \"]\"", self.span_from(start)));
            };
            if ch == ']' && self.second() != Some(b']') {
                self.pos += 1;
                break;
            }
            name.push(ch);
            self.pos += if ch == ']' { 2 } else { ch.len_utf8() };
        }
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(SyntaxError::new("empty field name \"[]\"", self.span_from(start)));
        }
        Ok(Tok::Field(name))
    }

    /// Text in `quote`s; a doubled quote or one after a backslash is a quote in the text.
    fn text(&mut self, quote: u8) -> Result<Tok, SyntaxError> {
        let start = self.pos;
        let mut text = String::new();
        self.pos += 1;
        loop {
            let Some(ch) = self.src[self.pos..].chars().next() else {
                return Err(SyntaxError::new("unclosed text: add the closing quote", self.span_from(start)));
            };
            let second = self.second();
            if ch == char::from(quote) && second != Some(quote) {
                self.pos += 1;
                return Ok(Tok::Str(text));
            }
            if (ch == char::from(quote) || ch == '\\') && second == Some(quote) {
                text.push(char::from(quote));
                self.pos += 2;
            } else if ch == '\\' && second == Some(b'\\') {
                // a pair is kept, so that its second backslash does not escape a quote
                text.push_str("\\\\");
                self.pos += 2;
            } else {
                text.push(ch);
                self.pos += ch.len_utf8();
            }
        }
    }

    /// Whether the `.` at `pos` starts a number (`.5`) and not a field (`[Type].5`).
    fn is_fraction(&self) -> bool {
        let after_value = matches!(self.toks.last(), Some((Tok::Field(_) | Tok::RParen | Tok::Ident(_), _)));
        !after_value && self.second().is_some_and(|b| b.is_ascii_digit())
    }

    fn number(&mut self) -> Result<Tok, SyntaxError> {
        let start = self.pos;
        self.pos = number_end(self.bytes, start);
        let text = &self.src[start..self.pos];
        if is_long_integer(text) {
            return Ok(Tok::Str(text.to_string()));
        }
        parse_num(text).map(Tok::Num).ok_or_else(|| SyntaxError::new(format!("bad number {text:?}"), self.span_from(start)))
    }

    fn name(&mut self) -> Tok {
        let rest = &self.src[self.pos..];
        let len = rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        self.pos += len;
        Tok::Ident(rest[..len].to_string())
    }

    fn operator(&mut self) -> Result<Tok, SyntaxError> {
        let start = self.pos;
        let rest = &self.src[start..];
        let Some(op) = OPS.iter().find(|o| rest.starts_with(**o)) else {
            let ch = rest.chars().next().unwrap_or('?');
            return Err(SyntaxError::new(format!("unexpected character {ch:?}"), Span::new(start, start + ch.len_utf8())));
        };
        self.pos += op.len();
        Ok(Tok::Op(match *op {
            "≤" => "<=",
            "≥" => ">=",
            "≠" | "<>" => "!=",
            "=" => "==",
            op => op,
        }))
    }
}

/// End of a number starting at `i`: digits, one fraction, an exponent.
fn number_end(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    } else if i < b.len() && b[i] == b'.' && !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'[') {
        // `3.` is a number
        i += 1;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            i = j;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
    }
    i
}

// ---------------------------------------------------------------------- AST

/// Binary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Match,
    NotMatch,
    And,
    Or,
    Xor,
    Implies,
}

/// Unary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
}

/// An expression with its place in the source.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The expression.
    pub ex: NodeKind,
    /// Where it is written.
    pub span: Span,
}

/// Expressions.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    /// A number, text, `true`, `false` or `null`.
    Lit(Value),
    /// `[name]`.
    Field(String),
    /// `base.[name]` / `base[name]`.
    Path(Box<Node>, String),
    /// `it`: the item of a list function.
    It,
    /// `outer`: the element a list function was called on.
    Outer,
    /// `name(args)`.
    Call(String, Vec<Node>),
    /// `(a, b, c)`.
    List(Vec<Node>),
    /// Unary operator.
    Un(UnOp, Box<Node>),
    /// Binary operator.
    Bin(BinOp, Box<Node>, Box<Node>),
    /// `x [not] in list`.
    In(Box<Node>, Box<Node>, bool),
    /// `x [not] between lo and hi`.
    Between(Box<Node>, Box<Node>, Box<Node>, bool),
    /// `x is [not] null` (`empty` = `true` for `is empty`).
    Is { x: Box<Node>, empty: bool, negated: bool },
}

// ------------------------------------------------------------------- parser

struct Parser<'s> {
    toks: Vec<(Tok, Span)>,
    pos: usize,
    depth: usize,
    _src: &'s str,
}

/// Parse a formula. A leading `=` (as in Excel and Revit) is optional.
pub fn parse(src: &str) -> Result<Node, SyntaxError> {
    if src.len() > MAX_LEN {
        return Err(SyntaxError::new(format!("formula longer than {MAX_LEN} bytes"), Span::new(0, 0)));
    }
    let body_start = src.len() - src.trim_start().len();
    let toks = lex(src)?;
    let mut p = Parser { toks, pos: 0, depth: 0, _src: src };
    // a leading `=` (lexed as `==`) is the Excel / Revit formula marker
    if matches!(p.peek(), Tok::Op("==")) && p.span().start == body_start && src[body_start..].starts_with('=') && !src[body_start..].starts_with("==") {
        p.pos += 1;
    }
    if matches!(p.peek(), Tok::End) {
        return Err(SyntaxError::new("empty formula", Span::new(0, src.len())));
    }
    let n = p.expr()?;
    if !matches!(p.peek(), Tok::End) {
        let (t, s) = p.toks[p.pos].clone();
        return Err(SyntaxError::new(format!("unexpected {} after a complete expression (missing an operator?)", t.describe()), s));
    }
    // the parser bounds its own recursion; this bounds the passes after it
    if tree_depth(&n) > MAX_TREE_DEPTH {
        return Err(SyntaxError::new(format!("formula nested deeper than {MAX_DEPTH} levels"), n.span));
    }
    Ok(n)
}

fn is_keyword(t: &Tok, word: &str) -> bool {
    matches!(t, Tok::Ident(i) if i.eq_ignore_ascii_case(word))
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].0
    }
    fn peek_at(&self, k: usize) -> &Tok {
        &self.toks[(self.pos + k).min(self.toks.len() - 1)].0
    }
    fn span(&self) -> Span {
        self.toks[self.pos].1
    }
    fn next(&mut self) -> (Tok, Span) {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn at_keyword(&self, word: &str) -> bool {
        is_keyword(self.peek(), word)
    }
    fn deeper(&mut self) -> Result<(), SyntaxError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(SyntaxError::new(format!("formula nested deeper than {MAX_DEPTH} levels"), self.span()));
        }
        Ok(())
    }
    /// One more operand of a left-deep chain (`a + b + c`): the tree gets
    /// a level deeper with each, and later passes recurse once per level.
    fn chain(&mut self, n: &mut usize) -> Result<(), SyntaxError> {
        self.deeper()?;
        *n += 1;
        Ok(())
    }
    fn expect(&mut self, want: Tok, what: &str) -> Result<Span, SyntaxError> {
        if *self.peek() == want {
            return Ok(self.next().1);
        }
        let (t, s) = self.toks[self.pos].clone();
        Err(SyntaxError::new(format!("expected {what}, found {}", t.describe()), s))
    }

    fn expr(&mut self) -> Result<Node, SyntaxError> {
        self.deeper()?;
        let r = self.implies();
        self.depth -= 1;
        r
    }

    fn implies(&mut self) -> Result<Node, SyntaxError> {
        let a = self.or()?;
        if self.at_keyword("implies") {
            self.next();
            self.deeper()?;
            let b = self.implies()?;
            self.depth -= 1;
            return Ok(bin(BinOp::Implies, a, b));
        }
        Ok(a)
    }

    fn or(&mut self) -> Result<Node, SyntaxError> {
        let mut items = vec![self.and()?];
        let mut ops = Vec::new();
        loop {
            let op = if self.at_keyword("or") || matches!(self.peek(), Tok::Op("||")) {
                BinOp::Or
            } else if self.at_keyword("xor") {
                BinOp::Xor
            } else {
                break;
            };
            self.next();
            ops.push(op);
            items.push(self.and()?);
        }
        // `or` and `xor` are each associative, not together: a mixed chain stays left to right
        if ops.windows(2).all(|w| w[0] == w[1]) {
            return Ok(balanced(ops.first().copied().unwrap_or(BinOp::Or), items));
        }
        let mut n = 0;
        let mut it = items.into_iter();
        let mut a = it.next().expect("one operand");
        for (op, b) in ops.into_iter().zip(it) {
            self.chain(&mut n)?;
            a = bin(op, a, b);
        }
        self.depth -= n;
        Ok(a)
    }

    fn and(&mut self) -> Result<Node, SyntaxError> {
        let mut items = vec![self.not()?];
        while self.at_keyword("and") || matches!(self.peek(), Tok::Op("&&")) {
            self.next();
            items.push(self.not()?);
        }
        Ok(balanced(BinOp::And, items))
    }

    fn not(&mut self) -> Result<Node, SyntaxError> {
        // `not(x)` stays a call so that `NOT(a, b)` style errors name the function
        if self.at_keyword("not") && !matches!(self.peek_at(1), Tok::LParen) {
            let s = self.next().1;
            self.deeper()?;
            let x = self.not()?;
            self.depth -= 1;
            let span = s.to(x.span);
            return Ok(Node { ex: NodeKind::Un(UnOp::Not, Box::new(x)), span });
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Node, SyntaxError> {
        let a = self.concat()?;
        if let Some(op) = self.comparison_operator() {
            self.next();
            let b = self.concat()?;
            self.no_chain()?;
            return Ok(bin(op, a, b));
        }
        // `not in`, `not between`
        let negated = self.at_keyword("not") && (is_keyword(self.peek_at(1), "in") || is_keyword(self.peek_at(1), "between"));
        if negated {
            self.next();
        }
        if self.at_keyword("in") {
            self.next();
            let b = self.concat()?;
            let span = a.span.to(b.span);
            return Ok(Node { ex: NodeKind::In(Box::new(a), Box::new(b), negated), span });
        }
        if self.at_keyword("between") {
            return self.between(a, negated);
        }
        if self.at_keyword("is") {
            return self.is(a);
        }
        Ok(a)
    }

    fn comparison_operator(&self) -> Option<BinOp> {
        Some(match self.peek() {
            Tok::Op("==") => BinOp::Eq,
            Tok::Op("!=") => BinOp::Ne,
            Tok::Op("<") => BinOp::Lt,
            Tok::Op("<=") => BinOp::Le,
            Tok::Op(">") => BinOp::Gt,
            Tok::Op(">=") => BinOp::Ge,
            Tok::Op("=~") => BinOp::Match,
            Tok::Op("!~") => BinOp::NotMatch,
            _ => return None,
        })
    }

    /// `between lo and hi` after `x`.
    fn between(&mut self, x: Node, negated: bool) -> Result<Node, SyntaxError> {
        self.next();
        let lo = self.concat()?;
        if !self.at_keyword("and") {
            let (t, s) = self.toks[self.pos].clone();
            return Err(SyntaxError::new(format!("expected \"and\" in \"between ... and ...\", found {}", t.describe()), s));
        }
        self.next();
        let hi = self.concat()?;
        let span = x.span.to(hi.span);
        Ok(Node { ex: NodeKind::Between(Box::new(x), Box::new(lo), Box::new(hi), negated), span })
    }

    /// `is [not] null` or `is [not] empty` after `x`.
    fn is(&mut self, x: Node) -> Result<Node, SyntaxError> {
        let is_span = self.next().1;
        let negated = self.at_keyword("not");
        if negated {
            self.next();
        }
        let empty = self.at_keyword("empty");
        let (t, s) = self.toks[self.pos].clone();
        if !empty && !is_keyword(&t, "null") {
            return Err(SyntaxError::new(format!("expected \"null\" or \"empty\" after \"is\", found {}", t.describe()), is_span.to(s)));
        }
        self.next();
        let span = x.span.to(s);
        Ok(Node { ex: NodeKind::Is { x: Box::new(x), empty, negated }, span })
    }

    /// `a < b < c` is a mistake in most languages: say so.
    fn no_chain(&self) -> Result<(), SyntaxError> {
        if let Tok::Op(o @ ("==" | "!=" | "<" | "<=" | ">" | ">=")) = self.peek() {
            return Err(SyntaxError::new(format!("comparisons cannot be chained: write \"a < b and b < c\" instead of a second \"{o}\""), self.span()));
        }
        Ok(())
    }

    fn concat(&mut self) -> Result<Node, SyntaxError> {
        let mut items = vec![self.sum()?];
        while matches!(self.peek(), Tok::Op("&")) {
            self.next();
            items.push(self.sum()?);
        }
        Ok(balanced(BinOp::Concat, items))
    }

    fn sum(&mut self) -> Result<Node, SyntaxError> {
        let mut a = self.prod()?;
        let mut n = 0;
        loop {
            let op = match self.peek() {
                Tok::Op("+") => BinOp::Add,
                Tok::Op("-") => BinOp::Sub,
                _ => {
                    self.depth -= n;
                    return Ok(a);
                }
            };
            self.next();
            self.chain(&mut n)?;
            let b = self.prod()?;
            a = bin(op, a, b);
        }
    }

    fn prod(&mut self) -> Result<Node, SyntaxError> {
        let mut a = self.unary()?;
        let mut n = 0;
        loop {
            let op = match self.peek() {
                Tok::Op("*") => BinOp::Mul,
                Tok::Op("/") => BinOp::Div,
                Tok::Op("%") => BinOp::Mod,
                _ => {
                    self.depth -= n;
                    return Ok(a);
                }
            };
            self.next();
            self.chain(&mut n)?;
            let b = self.unary()?;
            a = bin(op, a, b);
        }
    }

    fn unary(&mut self) -> Result<Node, SyntaxError> {
        let op = match self.peek() {
            Tok::Op("-") => Some(UnOp::Neg),
            Tok::Op("+") => Some(UnOp::Plus),
            Tok::Op("!") => Some(UnOp::Not),
            _ => None,
        };
        if let Some(op) = op {
            let s = self.next().1;
            self.deeper()?;
            let x = self.unary()?;
            self.depth -= 1;
            let span = s.to(x.span);
            return Ok(Node { ex: NodeKind::Un(op, Box::new(x)), span });
        }
        self.pow()
    }

    fn pow(&mut self) -> Result<Node, SyntaxError> {
        let a = self.postfix()?;
        if matches!(self.peek(), Tok::Op("^")) {
            self.next();
            self.deeper()?;
            let b = self.unary()?;
            self.depth -= 1;
            return Ok(bin(BinOp::Pow, a, b));
        }
        Ok(a)
    }

    fn postfix(&mut self) -> Result<Node, SyntaxError> {
        let mut a = self.primary()?;
        let mut n = 0;
        loop {
            match self.peek().clone() {
                Tok::Dot => {
                    self.next();
                    self.chain(&mut n)?;
                    let (t, s) = self.next();
                    let Tok::Field(name) = t else {
                        return Err(SyntaxError::new(format!("expected a [field] after \".\", found {}", t.describe()), s));
                    };
                    let span = a.span.to(s);
                    a = Node { ex: NodeKind::Path(Box::new(a), name), span };
                }
                // `[Type][Mark]`, the spreadsheet-style chain
                Tok::Field(name) if matches!(a.ex, NodeKind::Field(_) | NodeKind::Path(..) | NodeKind::It | NodeKind::Outer) => {
                    let s = self.next().1;
                    self.chain(&mut n)?;
                    let span = a.span.to(s);
                    a = Node { ex: NodeKind::Path(Box::new(a), name), span };
                }
                _ => {
                    self.depth -= n;
                    return Ok(a);
                }
            }
        }
    }

    fn primary(&mut self) -> Result<Node, SyntaxError> {
        let (t, s) = self.next();
        let ex = match t {
            Tok::Num(n) => NodeKind::Lit(Value::Num(n)),
            Tok::Str(x) => NodeKind::Lit(Value::str(x)),
            Tok::Field(f) => NodeKind::Field(f),
            Tok::LParen => return self.parenthesized(s),
            Tok::Ident(name) if matches!(self.peek(), Tok::LParen) => return self.call(name, s),
            Tok::Ident(name) => match name.to_ascii_lowercase().as_str() {
                "true" => NodeKind::Lit(Value::Bool(true)),
                "false" => NodeKind::Lit(Value::Bool(false)),
                "null" | "nothing" => NodeKind::Lit(Value::Null),
                "it" => NodeKind::It,
                "outer" => NodeKind::Outer,
                "pi" => NodeKind::Lit(Value::Num(std::f64::consts::PI)),
                _ => {
                    return Err(SyntaxError::new(
                        format!("unknown name {name:?}: write fields in brackets ([{name}]), text in quotes ('{name}'), functions with parentheses ({name}(...))"),
                        s,
                    ))
                }
            },
            t => return Err(SyntaxError::new(format!("expected a value, found {}", t.describe()), s)),
        };
        Ok(Node { ex, span: s })
    }

    /// `(x)`, or the list `(a, b, c)`, after its `(` at `open`.
    fn parenthesized(&mut self, open: Span) -> Result<Node, SyntaxError> {
        if matches!(self.peek(), Tok::RParen) {
            let close = self.next().1;
            return Ok(Node { ex: NodeKind::List(Vec::new()), span: open.to(close) });
        }
        let first = self.expr()?;
        if !matches!(self.peek(), Tok::Comma) {
            let close = self.expect(Tok::RParen, "\")\"")?;
            return Ok(Node { ex: first.ex, span: open.to(close) });
        }
        let mut items = vec![first];
        while matches!(self.peek(), Tok::Comma) {
            self.next();
            if matches!(self.peek(), Tok::RParen) {
                break; // trailing comma
            }
            items.push(self.expr()?);
        }
        let close = self.expect(Tok::RParen, "\")\" to close the list")?;
        Ok(Node { ex: NodeKind::List(items), span: open.to(close) })
    }

    /// The arguments of a call of `name`, which is at `start`.
    fn call(&mut self, name: String, start: Span) -> Result<Node, SyntaxError> {
        self.next();
        let mut args = Vec::new();
        if !matches!(self.peek(), Tok::RParen) {
            args.push(self.expr()?);
            while matches!(self.peek(), Tok::Comma) {
                self.next();
                args.push(self.expr()?);
            }
        }
        let close = self.expect(Tok::RParen, &format!("\",\" or \")\" in the call of {name}"))?;
        Ok(Node { ex: NodeKind::Call(name, args), span: start.to(close) })
    }
}

fn bin(op: BinOp, a: Node, b: Node) -> Node {
    let span = a.span.to(b.span);
    Node { ex: NodeKind::Bin(op, Box::new(a), Box::new(b)), span }
}

/// A chain of an associative operator (`and`, `or`, `xor`, `&`) as a balanced
/// tree: `a & b & c & d` is `(a & b) & (c & d)`, the same value in the same
/// order of evaluation, but 1000 operands are 10 levels deep, not 1000.
fn balanced(op: BinOp, mut items: Vec<Node>) -> Node {
    if items.len() == 1 {
        return items.pop().expect("one operand");
    }
    let right = items.split_off(items.len() / 2);
    bin(op, balanced(op, items), balanced(op, right))
}

/// The depth of a syntax tree, without recursion (the passes after parsing
/// recurse once per level).
fn tree_depth(root: &Node) -> usize {
    let mut max = 0;
    let mut stack: Vec<(&Node, usize)> = vec![(root, 1)];
    while let Some((n, d)) = stack.pop() {
        max = max.max(d);
        let kids: Vec<&Node> = match &n.ex {
            NodeKind::Lit(_) | NodeKind::Field(_) | NodeKind::It | NodeKind::Outer => Vec::new(),
            NodeKind::Path(b, _) | NodeKind::Un(_, b) => vec![b],
            NodeKind::Call(_, args) | NodeKind::List(args) => args.iter().collect(),
            NodeKind::Bin(_, a, b) | NodeKind::In(a, b, _) => vec![a, b],
            NodeKind::Between(a, b, c, _) => vec![a, b, c],
            NodeKind::Is { x, .. } => vec![x],
        };
        stack.extend(kids.into_iter().map(|k| (k, d + 1)));
    }
    max
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::V;

    /// The tree as compact text, to check the shape of a parse.
    fn show(n: &Node) -> String {
        match &n.ex {
            NodeKind::Lit(v) => match v {
                V::Str(s) => format!("'{s}'"),
                V::Null => "null".into(),
                v => v.to_string(),
            },
            NodeKind::Field(f) => format!("[{f}]"),
            NodeKind::Path(b, f) => format!("{}.[{f}]", show(b)),
            NodeKind::It => "it".into(),
            NodeKind::Outer => "outer".into(),
            NodeKind::Call(f, a) => format!("{f}({})", a.iter().map(show).collect::<Vec<_>>().join(", ")),
            NodeKind::List(a) => format!("({})", a.iter().map(show).collect::<Vec<_>>().join(", ")),
            NodeKind::Un(o, x) => format!("({o:?} {})", show(x)),
            NodeKind::Bin(o, a, b) => format!("({} {o:?} {})", show(a), show(b)),
            NodeKind::In(a, b, n) => format!("({} {}in {})", show(a), if *n { "not " } else { "" }, show(b)),
            NodeKind::Between(a, l, h, n) => format!("({} {}between {} {})", show(a), if *n { "not " } else { "" }, show(l), show(h)),
            NodeKind::Is { x, empty, negated } => format!("({} is {}{})", show(x), if *negated { "not " } else { "" }, if *empty { "empty" } else { "null" }),
        }
    }
    fn p(s: &str) -> String {
        show(&parse(s).unwrap_or_else(|e| panic!("{s}: {}", e.render(s))))
    }
    fn err(s: &str) -> String {
        parse(s).map(|n| show(&n)).expect_err(s).message
    }

    #[test]
    fn precedence() {
        assert_eq!(p("1 + 2 * 3"), "(1 Add (2 Mul 3))");
        assert_eq!(p("(1 + 2) * 3"), "((1 Add 2) Mul 3)");
        assert_eq!(p("2 ^ 3 ^ 2"), "(2 Pow (3 Pow 2))");
        assert_eq!(p("-2 ^ 2"), "(Neg (2 Pow 2))");
        assert_eq!(p("2 ^ -1"), "(2 Pow (Neg 1))");
        assert_eq!(p("a() or b() and c()"), "(a() Or (b() And c()))");
        assert_eq!(p("not a() and b()"), "((Not a()) And b())");
        assert_eq!(p("not 1 == 2"), "(Not (1 Eq 2))");
        assert_eq!(p("1 + 2 == 3 and 'a' & 'b' == 'ab'"), "(((1 Add 2) Eq 3) And (('a' Concat 'b') Eq 'ab'))");
        assert_eq!(p("a() implies b() implies c()"), "(a() Implies (b() Implies c()))");
        assert_eq!(p("a() or b() implies c()"), "((a() Or b()) Implies c())");
        assert_eq!(p("1 - 2 - 3"), "((1 Sub 2) Sub 3)");
        assert_eq!(p("8 / 4 / 2"), "((8 Div 4) Div 2)");
        assert_eq!(p("a() xor b()"), "(a() Xor b())");
    }

    #[test]
    fn fields_and_paths() {
        assert_eq!(p("[Pset_WallCommon.FireRating]"), "[Pset_WallCommon.FireRating]");
        assert_eq!(p("[Type].[Type Mark]"), "[Type].[Type Mark]");
        assert_eq!(p("[Type][Type Mark]"), "[Type].[Type Mark]");
        assert_eq!(p("[Host].[Type].[Pset_WallCommon.FireRating]"), "[Host].[Type].[Pset_WallCommon.FireRating]");
        assert_eq!(p("[Single-Flush:36\" x 84\"]"), "[Single-Flush:36\" x 84\"]");
        assert_eq!(p("[a]]b]"), "[a]b]");
        assert_eq!(p("[  Mark  ]"), "[Mark]");
        assert_eq!(p("it.[Name]"), "it.[Name]");
        assert_eq!(p("outer[Name]"), "outer.[Name]");
        assert_eq!(p("first([Materials]).[Name]"), "first([Materials]).[Name]");
    }

    #[test]
    fn strings_keep_backslashes() {
        assert_eq!(p(r"'^D-\d{3}$'"), r"'^D-\d{3}$'");
        assert_eq!(p(r"'it''s'"), "'it's'");
        assert_eq!(p(r"'it\'s'"), "'it's'");
        assert_eq!(p(r#""say \"hi\"""#), r#"'say "hi"'"#);
        assert_eq!(p(r"'a\\'"), r"'a\\'");
        assert_eq!(p(r"'[NEU][HM432D]'"), "'[NEU][HM432D]'");
        assert_eq!(p("'Tầng 1 — ü'"), "'Tầng 1 — ü'");
    }

    #[test]
    fn operators_and_keywords() {
        assert_eq!(p("[Mark] =~ '^D'"), "([Mark] Match '^D')");
        assert_eq!(p("[Mark] !~ '^D'"), "([Mark] NotMatch '^D')");
        assert_eq!(p("[A] = 1"), "([A] Eq 1)");
        assert_eq!(p("[A] <> 1"), "([A] Ne 1)");
        assert_eq!(p("[A] ≥ 1"), "([A] Ge 1)");
        assert_eq!(p("[A] in ('a', 'b')"), "([A] in ('a', 'b'))");
        assert_eq!(p("[A] not in ('a', 'b',)"), "([A] not in ('a', 'b'))");
        assert_eq!(p("[A] between 1 and 2"), "([A] between 1 2)");
        assert_eq!(p("[A] not between 1 and 2 and true"), "(([A] not between 1 2) And true)");
        assert_eq!(p("[A] is null"), "([A] is null)");
        assert_eq!(p("[A] is not empty"), "([A] is not empty)");
        assert_eq!(p("[A] && [B] || [C]"), "(([A] And [B]) Or [C])");
        assert_eq!(p("TRUE AND False"), "(true And false)");
        assert_eq!(p("NOT([A])"), "NOT([A])");
        assert_eq!(p("IF([A]; 1; 2)"), "IF([A], 1, 2)");
        assert_eq!(p("=[A] > 1"), "([A] Gt 1)");
        assert_eq!(p("  = [A]"), "[A]");
        assert_eq!(p("pi"), format!("{}", std::f64::consts::PI));
    }

    #[test]
    fn numbers() {
        assert_eq!(p("1.5e3"), "1500");
        assert_eq!(p(".5"), "0.5");
        assert_eq!(p("3."), "3");
        assert!(err("1e").contains("unexpected \"e\""));
        assert_eq!(p("2e-3"), "0.002");
        assert_eq!(p("[a].[b]"), "[a].[b]");
    }

    #[test]
    fn errors_point_at_the_problem() {
        assert!(err("").contains("empty formula"));
        assert!(err("=").contains("empty formula"));
        assert!(err("[Mark").contains("unclosed \"[\""));
        assert!(err("'abc").contains("unclosed text"));
        assert!(err("[]").contains("empty field name"));
        assert!(err("1 +").contains("expected a value"));
        assert!(err("(1 + 2").contains("expected \")\""));
        assert!(err("f(1, 2").contains("\",\" or \")\""));
        assert!(err("[A] [B] 3").contains("unexpected number"));
        assert!(err("Mark == 'x'").contains("write fields in brackets"));
        assert!(err("1 < 2 < 3").contains("cannot be chained"));
        assert!(err("[A] between 1, 2").contains("expected \"and\""));
        assert!(err("[A] is nothing").contains("\"null\" or \"empty\""));
        assert!(err("[A] $ 2").contains("unexpected character '$'"));
        assert!(err("[A].x").contains("expected a [field] after \".\""));
        assert_eq!(p("!true"), "(Not true)");
        assert_eq!(p("![A] == 1"), "((Not [A]) Eq 1)");
        let src = "1 +\n  lenght(";
        let e = parse(src).unwrap_err();
        assert_eq!(e.line_col(src), (2, 10));
        assert!(e.render(src).starts_with("2:10: "), "{}", e.render(src));
    }

    #[test]
    fn hostile_input_is_rejected_quickly() {
        let deep = "(".repeat(100_000) + "1" + &")".repeat(100_000);
        assert!(parse(&deep).unwrap_err().message.contains("longer than") || parse(&deep).unwrap_err().message.contains("deeper"));
        let deep = "(".repeat(5_000) + "1" + &")".repeat(5_000);
        assert!(parse(&deep).unwrap_err().message.contains("deeper"));
        let neg = "-".repeat(5_000) + "1";
        assert!(parse(&neg).unwrap_err().message.contains("deeper"));
        let nots = "not ".repeat(5_000) + "true";
        assert!(parse(&nots).unwrap_err().message.contains("deeper"));
        let pow = "2^".repeat(5_000) + "1";
        assert!(parse(&pow).unwrap_err().message.contains("deeper"));
        let imp = "true implies ".repeat(5_000) + "true";
        assert!(parse(&imp).unwrap_err().message.contains("deeper"));
        // an arithmetic chain is a left-deep tree: limited too (later passes recurse per level)
        for op in [" + ", " - ", " * "] {
            assert!(parse(&vec!["1"; 50].join(op)).is_ok(), "{op}");
            let e = parse(&vec!["1"; 5_000].join(op)).unwrap_err();
            assert!(e.message.contains("deeper"), "{op}: {}", e.message);
        }
        // associative chains are balanced: any length (an IDS specification with many
        // requirements, a message joining many fields)
        for op in [" & ", " and ", " or ", " xor "] {
            let n = parse(&vec!["[a]"; 5_000].join(op)).unwrap_or_else(|e| panic!("{op}: {}", e.message));
            assert!(tree_depth(&n) <= 14, "{op}");
        }
        let mixed: String = (0..5_000).map(|i| if i % 2 == 0 { "1 or " } else { "1 xor " }).collect::<String>() + "1";
        assert!(parse(&mixed).unwrap_err().message.contains("deeper"), "or and xor mixed stay left to right");
        // nesting multiplies: 60 levels of parentheses, each holding a long chain
        let mut nested = String::from("1");
        for _ in 0..60 {
            nested = format!("({nested} & {})", vec!["1"; 200].join(" & "));
        }
        assert!(parse(&nested).is_err() || tree_depth(&parse(&nested).unwrap()) <= MAX_TREE_DEPTH);
        assert!(parse(&vec!["[a]"; 50].join(".")).is_ok());
        assert!(parse(&vec!["[a]"; 5_000].join(".")).unwrap_err().message.contains("deeper"));
        assert!(parse(&vec!["[a]"; 5_000].join("")).unwrap_err().message.contains("deeper"));
        // a long list is flat
        assert!(parse(&format!("({})", vec!["1"; 5_000].join(", "))).is_ok());
    }

    #[test]
    fn every_prefix_of_a_formula_parses_or_errors_without_panic() {
        let f = r#"=IF([Pset_DoorCommon.IsExternal] and not [A] in ('x','y'), [Type].[Mark] =~ '^D-\d{3}$', count([Ports], it.[x] is null) >= -2.5e1 ^ 2 & "ü") implies [B] between 1 and 2"#;
        for (i, _) in f.char_indices() {
            let _ = parse(&f[..i]);
            let _ = parse(&f[i..]);
        }
    }
}
