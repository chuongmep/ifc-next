//! The rules of the IFC schemas, read from the text tables that
//! `tools/gen_rules.py` translates from the EXPRESS files of buildingSMART
//! (it documents their format). Each table is read once, on first use.

use ifcnext_write::schema::tables::{Found, Tables};
use ifcnext_write::schema::Schema;
use std::collections::HashMap;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::sync::OnceLock;

/// An operator or built-in function of EXPRESS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Neg,
    Equal,
    NotEqual,
    Less,
    Greater,
    AtMost,
    AtLeast,
    Same,
    NotSame,
    In,
    And,
    Or,
    Xor,
    Not,
    Merge,
    Abs,
    BLength,
    Exists,
    HiIndex,
    LoIndex,
    Nvl,
    SizeOf,
    Sqrt,
    TypeOf,
    UsedIn,
}

/// Operators as the tables write them, and as EXPRESS does.
const OPERATORS: &[(&str, Op, &str)] = &[
    ("+", Op::Add, "+"),
    ("-", Op::Sub, "-"),
    ("*", Op::Mul, "*"),
    ("/", Op::Div, "/"),
    ("div", Op::IntDiv, "DIV"),
    ("mod", Op::Mod, "MOD"),
    ("neg", Op::Neg, "-"),
    ("=", Op::Equal, "="),
    ("<>", Op::NotEqual, "<>"),
    ("<", Op::Less, "<"),
    (">", Op::Greater, ">"),
    ("<=", Op::AtMost, "<="),
    (">=", Op::AtLeast, ">="),
    (":=:", Op::Same, ":=:"),
    (":<>:", Op::NotSame, ":<>:"),
    ("in", Op::In, "IN"),
    ("and", Op::And, "AND"),
    ("or", Op::Or, "OR"),
    ("xor", Op::Xor, "XOR"),
    ("not", Op::Not, "NOT"),
    ("merge", Op::Merge, "||"),
    ("abs", Op::Abs, "ABS"),
    ("blength", Op::BLength, "BLENGTH"),
    ("exists", Op::Exists, "EXISTS"),
    ("hiindex", Op::HiIndex, "HIINDEX"),
    ("loindex", Op::LoIndex, "LOINDEX"),
    ("nvl", Op::Nvl, "NVL"),
    ("sizeof", Op::SizeOf, "SIZEOF"),
    ("sqrt", Op::Sqrt, "SQRT"),
    ("typeof", Op::TypeOf, "TYPEOF"),
    ("usedin", Op::UsedIn, "USEDIN"),
];

/// An expression.
#[derive(Clone, Debug)]
pub enum Expr {
    /// The instance the rule is about.
    SelfRef,
    /// No value (`?`, or an UNKNOWN logical).
    Unset,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(&'static str),
    Enum(&'static str),
    Var(&'static str),
    Attr(Box<Expr>, &'static str),
    /// `x\IfcEntity`: `x` seen as one of its supertypes.
    As(Box<Expr>, &'static str),
    Item(Box<Expr>, Box<Expr>),
    /// An aggregate; an item may be [`Expr::Repeat`].
    List(Vec<Expr>),
    /// `value : count` in an aggregate.
    Repeat(Box<Expr>, Box<Expr>),
    /// `QUERY(variable <* source | condition)`.
    Query(&'static str, Box<Expr>, Box<Expr>),
    /// A function of the schema.
    Call(&'static str, Vec<Expr>),
    /// An instance made from its own attributes.
    New(&'static str, Vec<Expr>),
    Op(Op, Vec<Expr>),
}

/// What a value becomes when it is assigned to a variable or attribute.
#[derive(Clone, Debug)]
pub enum Kind {
    Plain,
    /// A set: no item twice.
    Set,
    /// An array whose first index is not 1.
    Array(Expr),
}

/// A statement of a function or rule.
#[derive(Clone, Debug)]
pub enum Stmt {
    Do(Vec<Stmt>),
    Set(Expr, Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    /// Values and what to do for them; no values: otherwise.
    Case(Expr, Vec<(Vec<Expr>, Stmt)>),
    For(&'static str, Expr, Expr, Box<Stmt>),
    Return(Expr),
    Escape,
}

/// A variable of a function or rule, with its first value.
pub type Local = (&'static str, Kind, Expr);

#[derive(Debug)]
pub struct Function {
    pub parameters: Vec<&'static str>,
    pub locals: Vec<Local>,
    pub body: Stmt,
}

/// A rule over all instances of an entity (`RULE ... FOR`).
#[derive(Debug)]
pub struct GlobalRule {
    pub name: &'static str,
    /// The entity, also the variable that holds its instances.
    pub entity: &'static str,
    pub locals: Vec<Local>,
    pub body: Stmt,
    pub checks: Vec<(&'static str, Expr)>,
}

/// A WHERE rule.
#[derive(Debug)]
pub struct Where {
    /// `IFCWALL.CorrectPredefinedType`.
    pub id: String,
    /// The entity or type it is written in.
    pub owner: &'static str,
    pub check: Expr,
}

/// A type as an attribute declares it.
#[derive(Clone, Debug)]
pub enum Type {
    /// An entity, a defined type, or a simple type of EXPRESS (`REAL`).
    Named(&'static str),
    /// A string of at most (`fixed`: exactly) this length.
    Text { length: usize, fixed: bool },
    /// A list of values of a type (`None`: of any), at any depth; its size is not known.
    Items(Option<&'static str>),
    /// A set, list, array or bag with its size.
    Aggregate { kind: &'static str, low: usize, high: Option<usize>, unique: bool, item: Box<Type> },
}

/// An inverse attribute: the instances of `from` that name this one in `attribute`.
#[derive(Debug)]
pub struct Inverse {
    pub entity: &'static str,
    pub name: &'static str,
    pub low: usize,
    pub high: Option<usize>,
    pub from: &'static str,
    pub attribute: &'static str,
}

/// Values that no two instances may share.
#[derive(Debug)]
pub struct Unique {
    pub entity: &'static str,
    pub label: &'static str,
    pub attributes: Vec<&'static str>,
}

/// Where the value of an attribute comes from.
#[derive(Clone, Copy, Debug)]
pub enum Source {
    /// The file, at this position; the flag says it is a set.
    Stored(usize, bool),
    /// Computed (index into [`Rules::derived`]).
    Derived(usize),
    /// The instances that refer to this one (index into [`Rules::inverses`]).
    Inverse(usize),
}

/// The rules of one schema.
pub struct Rules {
    pub tables: &'static Tables,
    /// Declared types of attributes that are lists or are narrowed, by entity and name.
    pub bounds: HashMap<(&'static str, &'static str), Type>,
    /// Defined types that are lists or have a length.
    pub types: HashMap<&'static str, Type>,
    pub derived: Vec<(Kind, Expr)>,
    pub inverses: Vec<Inverse>,
    pub uniques: Vec<Unique>,
    /// WHERE rules by the entity or type they are written in.
    pub wheres: HashMap<&'static str, Vec<Where>>,
    pub functions: HashMap<&'static str, Function>,
    pub globals: Vec<GlobalRule>,
    /// Every attribute of every entity, inherited ones included.
    sources: HashMap<&'static str, HashMap<&'static str, Source>>,
}

/// One nested list of a table.
enum Node {
    Atom(&'static str),
    List(Vec<Node>),
}

impl Node {
    fn atom(&self) -> &'static str {
        match self {
            Node::Atom(a) => a,
            Node::List(_) => panic!("schema rules: a list where a name is expected"),
        }
    }
    fn list(&self) -> &[Node] {
        match self {
            Node::List(l) => l,
            Node::Atom(a) => panic!("schema rules: {a} where a list is expected"),
        }
    }
}

/// The nested list `text` starts with, and what is left of the text.
fn node(text: &'static str) -> (Node, &'static str) {
    let text = text.trim_start();
    if let Some(mut rest) = text.strip_prefix('(') {
        let mut items = vec![];
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix(')') {
                return (Node::List(items), after);
            }
            let (item, after) = node(rest);
            items.push(item);
            rest = after;
        }
    }
    let end = match text.strip_prefix('\'') {
        Some(quoted) => quoted.find('\'').map_or(text.len(), |i| i + 2),
        None => text.find([' ', '(', ')']).unwrap_or(text.len()),
    };
    (Node::Atom(&text[..end]), &text[end..])
}

fn expr(n: &Node) -> Expr {
    let l = match n {
        Node::Atom(a) => return constant(a),
        Node::List(l) => l,
    };
    let all = |from: usize| l[from..].iter().map(expr).collect::<Vec<_>>();
    let boxed = |i: usize| Box::new(expr(&l[i]));
    match l[0].atom() {
        "attr" => Expr::Attr(boxed(1), l[2].atom()),
        "as" => Expr::As(boxed(1), l[2].atom()),
        "item" => Expr::Item(boxed(1), boxed(2)),
        "list" => Expr::List(all(1)),
        "repeat" => Expr::Repeat(boxed(1), boxed(2)),
        "query" => Expr::Query(l[1].atom(), boxed(2), boxed(3)),
        "call" => Expr::Call(l[1].atom(), all(2)),
        "new" => Expr::New(l[1].atom(), all(2)),
        name => {
            let op = OPERATORS.iter().find(|o| o.0 == name).unwrap_or_else(|| panic!("schema rules: no operator {name}"));
            Expr::Op(op.1, all(1))
        }
    }
}

fn constant(a: &'static str) -> Expr {
    match a {
        "self" => Expr::SelfRef,
        "?" | "unknown" => Expr::Unset,
        "true" => Expr::Bool(true),
        "false" => Expr::Bool(false),
        _ => match a.as_bytes()[0] {
            b'$' => Expr::Var(&a[1..]),
            b'.' => Expr::Enum(&a[1..]),
            b'\'' => Expr::Str(&a[1..a.len() - 1]),
            _ => a.parse().map(Expr::Int).unwrap_or_else(|_| Expr::Real(a.parse().expect("schema rules: a number"))),
        },
    }
}

fn kind(n: &Node) -> Kind {
    match n {
        Node::Atom("set") => Kind::Set,
        Node::Atom(_) => Kind::Plain,
        Node::List(l) => Kind::Array(expr(&l[1])),
    }
}

fn locals(n: &Node) -> Vec<Local> {
    n.list().iter().map(|l| (l.list()[0].atom(), kind(&l.list()[1]), expr(&l.list()[2]))).collect()
}

fn stmt(n: &Node) -> Stmt {
    let l = match n {
        Node::Atom(_) => return Stmt::Escape,
        Node::List(l) => l,
    };
    match l[0].atom() {
        "do" => Stmt::Do(l[1..].iter().map(stmt).collect()),
        "set" => Stmt::Set(expr(&l[1]), expr(&l[2])),
        "if" => Stmt::If(expr(&l[1]), Box::new(stmt(&l[2])), l.get(3).map(|n| Box::new(stmt(n)))),
        "case" => {
            let case = |n: &Node| (n.list()[0].list().iter().map(expr).collect(), stmt(&n.list()[1]));
            Stmt::Case(expr(&l[1]), l[2..].iter().map(case).collect())
        }
        "for" => Stmt::For(l[1].atom(), expr(&l[2]), expr(&l[3]), Box::new(stmt(&l[4]))),
        "return" => Stmt::Return(expr(&l[1])),
        other => panic!("schema rules: no statement {other}"),
    }
}

fn high(n: &Node) -> Option<usize> {
    n.atom().parse().ok()
}

fn declared(n: &Node) -> Type {
    let l = match n {
        Node::Atom(a) => return Type::Named(a),
        Node::List(l) => l,
    };
    // the size of an array may depend on other attributes: not checked then
    let low = |n: &Node| if let Node::Atom(a) = n { a.parse().unwrap_or(0) } else { 0 };
    match l[0].atom() {
        "string" => Type::Text { length: low(&l[1]), fixed: l[2].atom() == "fixed" },
        "array" => {
            let size = high(&l[2]).map(|h| h + 1 - low(&l[1]));
            Type::Aggregate { kind: "array", low: size.unwrap_or(0), high: size, unique: l[3].atom() == "unique", item: Box::new(declared(&l[4])) }
        }
        kind => Type::Aggregate { kind, low: low(&l[1]), high: high(&l[2]), unique: kind == "set" || l[3].atom() == "unique", item: Box::new(declared(&l[4])) },
    }
}

impl Rules {
    fn parse(text: &'static str, tables: &'static Tables) -> Rules {
        let mut r = Rules {
            tables,
            bounds: HashMap::new(),
            types: HashMap::new(),
            derived: vec![],
            inverses: vec![],
            uniques: vec![],
            wheres: HashMap::new(),
            functions: HashMap::new(),
            globals: vec![],
            sources: HashMap::new(),
        };
        // attribute -> index, by the entity that declares it
        let mut derived: HashMap<&str, Vec<(&'static str, usize)>> = HashMap::new();
        let mut inverse: HashMap<&str, Vec<(&'static str, usize)>> = HashMap::new();
        for line in text.lines().filter(|l| !l.starts_with(';')) {
            let (line, _) = node(line);
            let l = line.list();
            match l[0].atom() {
                "bounds" => {
                    r.bounds.insert((l[1].atom(), l[2].atom()), declared(&l[3]));
                }
                "type" => {
                    r.types.insert(l[1].atom(), declared(&l[2]));
                }
                "derive" => {
                    derived.entry(l[1].atom()).or_default().push((l[2].atom(), r.derived.len()));
                    r.derived.push((kind(&l[3]), expr(&l[4])));
                }
                "inverse" => {
                    inverse.entry(l[1].atom()).or_default().push((l[2].atom(), r.inverses.len()));
                    let low = l[3].atom().parse().unwrap_or(0);
                    r.inverses.push(Inverse { entity: l[1].atom(), name: l[2].atom(), low, high: high(&l[4]), from: l[5].atom(), attribute: l[6].atom() });
                }
                "unique" => r.uniques.push(Unique { entity: l[1].atom(), label: l[2].atom(), attributes: l[3..].iter().map(Node::atom).collect() }),
                "where" => {
                    let (owner, label) = (l[1].atom(), l[2].atom());
                    r.wheres.entry(owner).or_default().push(Where { id: format!("{owner}.{label}"), owner, check: expr(&l[3]) });
                }
                "function" => {
                    let f = Function { parameters: l[2].list().iter().map(Node::atom).collect(), locals: locals(&l[3]), body: stmt(&l[4]) };
                    r.functions.insert(l[1].atom(), f);
                }
                "rule" => {
                    let checks = l[5..].chunks(2).map(|c| (c[0].atom(), expr(&c[1]))).collect();
                    r.globals.push(GlobalRule { name: l[1].atom(), entity: l[2].atom(), locals: locals(&l[3]), body: stmt(&l[4]), checks });
                }
                other => panic!("schema rules: no item {other}"),
            }
        }
        for entity in tables.names() {
            let mut all: HashMap<&'static str, Source> = tables.attributes(entity).into_iter().map(|(i, a)| (a.name, Source::Stored(i, r.is_set(entity, a.name)))).collect();
            // from the root down: a subtype declares it anew
            for ty in tables.chain(entity).iter().rev() {
                all.extend(derived.get(ty).into_iter().flatten().map(|(name, i)| (*name, Source::Derived(*i))));
                all.extend(inverse.get(ty).into_iter().flatten().map(|(name, i)| (*name, Source::Inverse(*i))));
            }
            r.sources.insert(entity, all);
        }
        r
    }

    /// The type the nearest supertype of `entity` declares for `attribute`,
    /// where it says more than the entity tables.
    pub fn declared(&self, entity: &str, attribute: &'static str) -> Option<&Type> {
        self.tables.chain(entity).into_iter().find_map(|ty| self.bounds.get(&(ty, attribute)))
    }

    fn is_set(&self, entity: &str, attribute: &'static str) -> bool {
        matches!(self.declared(entity, attribute), Some(Type::Aggregate { kind: "set", .. }))
    }

    /// Where `entity` has `attribute` from; `None` when it has no such attribute.
    pub fn source(&self, entity: &str, attribute: &str) -> Option<Source> {
        self.sources.get(entity)?.get(attribute).copied()
    }

    /// Position of a stored attribute in the file.
    pub fn position(&self, entity: &str, attribute: &str) -> Option<usize> {
        match self.tables.find(entity, attribute)? {
            Found::Explicit(i, _) => Some(i),
            Found::NotStored => None,
        }
    }
}

/// All there is for IFC2X3. Its EXPRESS file reserves all rights, so its rules
/// are not translated: these lines, written by hand, say only how to read the
/// values of five types and that a GlobalId is unique.
const IFC2X3_TYPES: &str = "\
(type IFCCOMPLEXNUMBER (array 1 2 - REAL))
(type IFCCOMPOUNDPLANEANGLEMEASURE (list 3 4 - INTEGER))
(type IFCCOUNTMEASURE NUMBER)
(type IFCNUMERICMEASURE NUMBER)
(type IFCGLOBALLYUNIQUEID (string 22 fixed))
(unique IFCROOT GlobalId GlobalId)";

/// Whether the rules of `schema` are known in full.
pub fn complete(schema: Schema) -> bool {
    schema != Schema::Ifc2x3
}

/// The rules of `schema`; for IFC2X3 see [`complete`].
pub fn rules(schema: Schema) -> &'static Rules {
    static IFC2X3: OnceLock<Rules> = OnceLock::new();
    static IFC4: OnceLock<Rules> = OnceLock::new();
    static IFC4X3: OnceLock<Rules> = OnceLock::new();
    match schema {
        Schema::Ifc2x3 => IFC2X3.get_or_init(|| Rules::parse(IFC2X3_TYPES, schema.tables())),
        Schema::Ifc4 => IFC4.get_or_init(|| Rules::parse(include_str!("ifc4.txt"), schema.tables())),
        Schema::Ifc4x3 => IFC4X3.get_or_init(|| Rules::parse(include_str!("ifc4x3.txt"), schema.tables())),
    }
}

// ------------------------------------------------------------ as EXPRESS text

/// The expression as EXPRESS writes it, for messages.
impl Display for Expr {
    fn fmt(&self, f: &mut Formatter) -> FmtResult {
        let list = |f: &mut Formatter, items: &[Expr]| {
            items.iter().enumerate().try_for_each(|(i, x)| if i == 0 { write!(f, "{x}") } else { write!(f, ", {x}") })
        };
        match self {
            Expr::SelfRef => f.write_str("SELF"),
            Expr::Unset => f.write_str("?"),
            Expr::Bool(b) => f.write_str(if *b { "TRUE" } else { "FALSE" }),
            Expr::Int(i) => write!(f, "{i}"),
            Expr::Real(r) => write!(f, "{r:?}"),
            Expr::Str(s) => write!(f, "'{s}'"),
            Expr::Enum(s) | Expr::Var(s) => f.write_str(s),
            Expr::Attr(x, name) if matches!(**x, Expr::SelfRef) => f.write_str(name),
            Expr::Attr(x, name) => write!(f, "{x}.{name}"),
            Expr::As(x, _) => write!(f, "{x}"),
            Expr::Item(x, i) => write!(f, "{x}[{i}]"),
            Expr::Repeat(x, n) => write!(f, "{x} : {n}"),
            Expr::Query(var, source, condition) => write!(f, "QUERY({var} <* {source} | {condition})"),
            Expr::List(items) => {
                f.write_str("[")?;
                list(f, items)?;
                f.write_str("]")
            }
            Expr::Call(name, items) | Expr::New(name, items) => {
                write!(f, "{name}(")?;
                list(f, items)?;
                f.write_str(")")
            }
            Expr::Op(op, items) => {
                let name = OPERATORS.iter().find(|o| o.1 == *op).map_or("", |o| o.2);
                let operand = |f: &mut Formatter, x: &Expr| if x.is_binary() { write!(f, "({x})") } else { write!(f, "{x}") };
                match items.as_slice() {
                    [a, b] if self.is_binary() => {
                        operand(f, a)?;
                        write!(f, " {name} ")?;
                        operand(f, b)
                    }
                    [a] if *op == Op::Not => {
                        f.write_str("NOT ")?;
                        operand(f, a)
                    }
                    [a] if *op == Op::Neg => {
                        f.write_str("-")?;
                        operand(f, a)
                    }
                    _ => {
                        write!(f, "{name}(")?;
                        list(f, items)?;
                        f.write_str(")")
                    }
                }
            }
        }
    }
}

impl Expr {
    /// Whether it is written as `left operator right`.
    fn is_binary(&self) -> bool {
        matches!(self, Expr::Op(op, items) if items.len() == 2 && !matches!(op, Op::Nvl | Op::UsedIn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMAS: [Schema; 2] = [Schema::Ifc4, Schema::Ifc4x3];

    /// `see` for every part of an expression.
    fn walk(e: &Expr, see: &mut dyn FnMut(&Expr)) {
        see(e);
        match e {
            Expr::Attr(x, _) | Expr::As(x, _) => walk(x, see),
            Expr::Item(a, b) | Expr::Repeat(a, b) | Expr::Query(_, a, b) => {
                walk(a, see);
                walk(b, see);
            }
            Expr::List(all) | Expr::Call(_, all) | Expr::New(_, all) | Expr::Op(_, all) => all.iter().for_each(|x| walk(x, see)),
            _ => {}
        }
    }

    /// Every name in a rule is one the schema has: a misread table would
    /// make a rule unknown, and hide what it should find.
    #[test]
    fn rules_name_what_the_schema_has() {
        for schema in SCHEMAS {
            let r = rules(schema);
            let t = r.tables;
            for rule in r.wheres.values().flatten() {
                walk(&rule.check, &mut |e| match e {
                    Expr::Attr(x, name) if matches!(**x, Expr::SelfRef) => assert!(r.source(rule.owner, name).is_some(), "{}: {name}", rule.id),
                    Expr::Attr(x, name) => {
                        if let Expr::As(_, ty) = &**x {
                            assert!(r.source(ty, name).is_some(), "{}: {ty}.{name}", rule.id);
                        }
                    }
                    Expr::Call(name, arguments) => assert_eq!(r.functions[name].parameters.len(), arguments.len(), "{}: {name}", rule.id),
                    Expr::New(ty, _) | Expr::As(_, ty) => assert!(t.has(ty), "{}: {ty}", rule.id),
                    Expr::Str(s) if s.starts_with("IFC") && !s.contains('.') => assert!(t.has(s) || t.type_def(s).is_some(), "{}: {s}", rule.id),
                    _ => {}
                });
            }
            for i in &r.inverses {
                assert!(r.position(i.from, i.attribute).is_some(), "{}.{}", i.from, i.attribute);
            }
        }
    }

    #[test]
    fn counts() {
        // as in the EXPRESS files: WHERE rules, functions, global rules
        let count = |s: Schema| (rules(s).wheres.values().map(Vec::len).sum::<usize>(), rules(s).functions.len(), rules(s).globals.len());
        assert_eq!(SCHEMAS.map(count), [(677, 47, 2), (777, 48, 2)]);
    }
}
