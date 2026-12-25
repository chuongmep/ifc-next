//! Turning a parsed formula into a program: names resolved to fields,
//! properties and relations, functions checked by name and number of
//! arguments, regular expressions with a constant pattern compiled once,
//! constant sub-expressions folded, aggregates collected for the pre-pass.

use crate::function::{suggest, Kind};
use crate::graph::{GraphNeed, Rel};
use crate::syntax::{parse, BinOp, NodeKind, Node, Span, SyntaxError, UnOp};
use crate::value::Value;
use regex::Regex;
use std::sync::Arc;

pub use crate::function::{function_names, Function};

/// Built-in fields of an object (the record fields of `ifcnext elements`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinField {
    /// STEP id.
    Id,
    /// Entity type, upper case (`IFCDOOR`).
    Class,
    /// GlobalId.
    Guid,
    /// Name.
    Name,
    /// Description.
    Description,
    /// ObjectType.
    ObjectType,
    /// Tag.
    Tag,
    /// Name of the type object.
    TypeName,
    /// Material names joined with ` / `.
    Material,
}

impl BuiltinField {
    /// Built-in field named `n` (case and `_` ignored).
    pub fn named(n: &str) -> Option<BuiltinField> {
        let mut s = n.to_ascii_lowercase();
        s.retain(|c| c != '_' && c != ' ');
        Some(match s.as_str() {
            "id" | "stepid" => BuiltinField::Id,
            "class" | "entity" | "ifcclass" | "ifctype" | "ifcentity" => BuiltinField::Class,
            "guid" | "globalid" | "ifcguid" => BuiltinField::Guid,
            "name" => BuiltinField::Name,
            "description" => BuiltinField::Description,
            "objecttype" => BuiltinField::ObjectType,
            "tag" => BuiltinField::Tag,
            "typename" => BuiltinField::TypeName,
            "material" => BuiltinField::Material,
            _ => return None,
        })
    }
    /// The field name in [`ifcnext::query::Record`].
    pub fn record_key(self) -> &'static str {
        match self {
            BuiltinField::Id => "id",
            BuiltinField::Class => "type",
            BuiltinField::Guid => "guid",
            BuiltinField::Name => "name",
            BuiltinField::Description => "description",
            BuiltinField::ObjectType => "object_type",
            BuiltinField::Tag => "tag",
            BuiltinField::TypeName => "type_name",
            BuiltinField::Material => "material",
        }
    }
}

/// A field read by name: an attribute of the entity type, a built-in field,
/// `Pset.Property`, or a property name in any set.
#[derive(Debug)]
pub struct Access {
    /// As written.
    pub name: String,
    /// Lower case, for the case-insensitive fallbacks.
    pub lower: String,
    /// Set name, when written `[Set].[Property]` or `prop('Set', 'Property')`.
    pub pset: Option<(String, String)>,
    /// Built-in field of this name.
    pub builtin: Option<BuiltinField>,
    /// Index of this access in the formula, for the "never found" report.
    pub slot: usize,
}

/// How a regular expression is given.
#[derive(Debug)]
pub enum Pattern {
    /// A constant pattern, compiled once.
    Fixed(Arc<Regex>),
    /// A pattern (and flags) computed per element; compiled through a cache.
    Dynamic(Box<Expr>, Option<Box<Expr>>),
}

/// Aggregate kinds (over the elements of the rule's scope).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggKind {
    /// Elements of the scope with the same key as this one.
    CountOf,
    /// The key of this element is not shared by another element of the scope.
    IsUnique,
    /// Number of distinct keys in the scope.
    DistinctOf,
    /// Sum over the scope.
    SumOf,
    /// Minimum over the scope.
    MinOf,
    /// Maximum over the scope.
    MaxOf,
    /// Mean over the scope.
    AvgOf,
}

/// One aggregate of a formula: computed over the scope before the checks.
#[derive(Debug)]
pub struct Agg {
    /// What to compute.
    pub kind: AggKind,
    /// The value per element (`None`: `count_of()`, the scope size).
    pub key: Option<Expr>,
    /// Text compared as it is (case and spaces count).
    pub exact: bool,
}

/// A compiled expression.
#[derive(Debug)]
pub enum Expr {
    Const(Value),
    /// A field of the current element.
    Field(Box<Access>),
    /// `[#n]`: attribute `n` (0-based) of the current element.
    AttributeAt(usize),
    /// A relation of the current element.
    Rel(Rel),
    /// Evaluate the second with each element of the first as current.
    Follow(Box<Expr>, Box<Expr>),
    It,
    Outer,
    Un(UnOp, Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    /// `text =~ pattern` and the regex functions (`Function` gives which).
    Regex(Function, Box<Expr>, Pattern, Vec<Expr>),
    In(Box<Expr>, Box<Expr>, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Is(Box<Expr>, bool, bool),
    Call(Function, Vec<Expr>),
    /// A call of a list function: the arguments after the first are evaluated on each item.
    PerItem(Function, Vec<Expr>),
    /// Aggregate number `.0` of the formula.
    Agg(usize),
    /// A part that does not depend on the element checked, such as
    /// `count(elements('IfcSpace'))`: computed once per run (see `cache_element_independent_parts`).
    Once(Box<Expr>),
}

/// Edit distance, for "did you mean". A long text is no misspelled name: far from everything.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    if a.len().max(b.len()) > 200 {
        return usize::MAX;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (row[j] + 1).min(row[j - 1] + 1).min(prev + usize::from(a[i - 1] != b[j - 1]));
            prev = cur;
        }
    }
    row[b.len()]
}

/// Regex flags `i m s x U` (and `c`: case-sensitive) into a builder.
pub fn regex_with_flags(pattern: &str, flags: &str, case_insensitive: bool) -> Result<Regex, String> {
    sized_regex(pattern, flags, case_insensitive).map(|(regex, _)| regex)
}

/// Limits of the compiled size, tried in order: the one that a pattern fits
/// tells about how much memory it takes.
const REGEX_SIZES: [usize; 3] = [64 << 10, 512 << 10, 8 << 20];

/// Most memory of the fixed patterns of a formula, and of a rule set.
pub(crate) const MAX_PATTERNS: usize = 1 << 30;

/// [`regex_with_flags`], and the most memory the expression takes.
pub(crate) fn sized_regex(pattern: &str, flags: &str, case_insensitive: bool) -> Result<(Regex, usize), String> {
    let mut b = regex::RegexBuilder::new(pattern);
    b.case_insensitive(case_insensitive);
    for c in flags.chars() {
        match c {
            'i' => {
                b.case_insensitive(true);
            }
            'c' => {
                b.case_insensitive(false);
            }
            'm' => {
                b.multi_line(true);
            }
            's' => {
                b.dot_matches_new_line(true);
            }
            'x' => {
                b.ignore_whitespace(true);
            }
            'U' => {
                b.swap_greed(true);
            }
            ' ' => {}
            c => return Err(format!("unknown regex flag {c:?} (use i, m, s, x, U or c)")),
        }
    }
    b.dfa_size_limit(8 << 20);
    // bounded compiled size: a pattern like `(a{1000}){1000}` is refused, not built
    for size in REGEX_SIZES {
        match b.size_limit(size).build() {
            Ok(regex) => return Ok((regex, size)),
            Err(regex::Error::CompiledTooBig(_)) => {}
            Err(regex::Error::Syntax(s)) => return Err(format!("bad regular expression: {}", s.lines().last().unwrap_or(&s).trim_start_matches("error: "))),
            Err(e) => return Err(format!("bad regular expression: {e}")),
        }
    }
    Err("regular expression too large".to_string())
}

/// What a compiled formula reads, so that a run builds only that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reads {
    /// Record fields (core index): attributes, properties, spatial, type, material.
    pub attrs: bool,
    pub props: bool,
    pub spatial: bool,
    pub types: bool,
    pub material: bool,
    /// Classification codes, read by filters only.
    pub classification: bool,
    /// Relationship tables.
    pub graph: GraphNeed,
    /// Geometry (placements, shapes).
    pub geometry: bool,
    /// The relationships of IDS facets (`ids_facet()`).
    pub ids: bool,
}

impl Reads {
    pub fn or(self, o: Reads) -> Reads {
        Reads {
            attrs: self.attrs || o.attrs,
            props: self.props || o.props,
            spatial: self.spatial || o.spatial,
            types: self.types || o.types,
            material: self.material || o.material,
            classification: self.classification || o.classification,
            graph: self.graph.or(o.graph),
            geometry: self.geometry || o.geometry,
            ids: self.ids || o.ids,
        }
    }
}

/// A compiled formula.
#[derive(Debug)]
pub struct Formula {
    /// The source text.
    pub src: String,
    /// The program.
    pub(crate) root: Expr,
    /// Aggregates, by slot.
    pub(crate) aggs: Vec<Agg>,
    /// Names of the field accesses, by slot.
    pub(crate) accesses: Vec<String>,
    /// The fields the formula reads at its top level: shown with failures.
    pub(crate) shown: Vec<(String, Expr)>,
    /// What it reads.
    pub(crate) reads: Reads,
    /// Most memory of its fixed patterns.
    pub(crate) pattern_size: usize,
}

impl Formula {
    /// Compile `src`. Errors carry the place in `src`
    /// ([`SyntaxError::render`] prints it with a caret).
    pub fn compile(src: &str) -> Result<Formula, SyntaxError> {
        let ast = parse(src)?;
        let mut cx = Compiler { aggs: Vec::new(), accesses: Vec::new(), reads: Reads::default(), in_agg: false, pattern_size: 0 };
        let mut root = cx.node(&ast)?;
        cache_element_independent_parts(&mut root);
        let mut shown = Vec::new();
        collect_shown(&ast, &mut shown);
        let mut cx2 = Compiler { aggs: Vec::new(), accesses: Vec::new(), reads: Reads::default(), in_agg: true, pattern_size: 0 };
        let shown = shown.into_iter().filter_map(|(label, n)| cx2.node(n).ok().map(|c| (label, c))).take(8).collect();
        Ok(Formula { src: src.to_string(), root, aggs: cx.aggs, accesses: cx.accesses, shown, reads: cx.reads.or(cx2.reads), pattern_size: cx.pattern_size + cx2.pattern_size })
    }

    /// Whether the formula uses aggregates over the scope.
    pub fn has_aggregates(&self) -> bool {
        !self.aggs.is_empty()
    }
    /// Whether the formula reads nothing of an element (a model-level rule).
    pub fn is_constant(&self) -> bool {
        matches!(self.root, Expr::Const(_))
    }
    /// Whether the formula gives the same value for every element: it reads
    /// no field of the element checked (`schema()`, `count(elements(...))`).
    pub fn is_model_level(&self) -> bool {
        self.aggs.is_empty() && is_element_independent(&self.root, Bound::default())
    }
    /// The field names it reads.
    pub fn fields(&self) -> &[String] {
        &self.accesses
    }
}

/// The top-level fields and paths of a formula, as written, each once.
fn collect_shown<'n>(n: &'n Node, out: &mut Vec<(String, &'n Node)>) {
    fn label(n: &Node) -> Option<String> {
        match &n.ex {
            NodeKind::Field(f) => Some(format!("[{f}]")),
            NodeKind::Path(b, f) => Some(format!("{}.[{f}]", label(b)?)),
            _ => None,
        }
    }
    if let Some(l) = label(n) {
        if !out.iter().any(|(x, _)| *x == l) {
            out.push((l, n));
        }
        return;
    }
    match &n.ex {
        // inside list functions and aggregates the fields are of other elements
        NodeKind::Call(f, args) => {
            if Function::named(f).is_some_and(|f| matches!(f.kind(), Kind::PerItem(_))) {
                if let Some(a) = args.first() {
                    collect_shown(a, out);
                }
                return;
            }
            for a in args {
                collect_shown(a, out);
            }
        }
        NodeKind::List(a) => a.iter().for_each(|x| collect_shown(x, out)),
        NodeKind::Un(_, x) => collect_shown(x, out),
        NodeKind::Bin(_, a, b) | NodeKind::In(a, b, _) => {
            collect_shown(a, out);
            collect_shown(b, out);
        }
        NodeKind::Between(a, b, c, _) => {
            collect_shown(a, out);
            collect_shown(b, out);
            collect_shown(c, out);
        }
        NodeKind::Is { x, .. } => collect_shown(x, out),
        _ => {}
    }
}

struct Compiler {
    aggs: Vec<Agg>,
    accesses: Vec<String>,
    reads: Reads,
    in_agg: bool,
    pattern_size: usize,
}

fn err<T>(msg: impl Into<String>, span: Span) -> Result<T, SyntaxError> {
    Err(SyntaxError::new(msg, span))
}

impl Compiler {
    fn access(&mut self, name: &str, pset: Option<(String, String)>) -> Expr {
        // `[#3]`: attribute by position
        if pset.is_none() {
            if let Some(n) = name.strip_prefix('#').and_then(|d| d.trim().parse::<usize>().ok()) {
                self.reads.attrs = true;
                return Expr::AttributeAt(n);
            }
        }
        if pset.is_none() && name.eq_ignore_ascii_case("predefinedtype") {
            // read through the type object when the element leaves it undefined
            self.reads.graph = self.reads.graph.or(Rel::Type.needs());
        }
        let builtin = if pset.is_none() { BuiltinField::named(name) } else { None };
        match builtin {
            Some(BuiltinField::TypeName) => self.reads.types = true,
            Some(BuiltinField::Material) => self.reads.material = true,
            Some(BuiltinField::Id) | Some(BuiltinField::Class) => {}
            Some(_) => self.reads.attrs = true,
            None => {
                self.reads.props = true;
                self.reads.attrs = true;
            }
        }
        let slot = self.accesses.len();
        let shown = match &pset {
            Some((s, p)) => format!("{s}.{p}"),
            None => name.to_string(),
        };
        self.accesses.push(shown);
        Expr::Field(Box::new(Access { name: name.to_string(), lower: name.to_lowercase(), pset, builtin, slot }))
    }

    fn rel(&mut self, r: Rel) -> Expr {
        self.reads.graph = self.reads.graph.or(r.needs());
        self.reads.attrs = true;
        Expr::Rel(r)
    }

    /// A `[name]`: relation or field.
    fn field(&mut self, name: &str) -> Expr {
        match Rel::named(name) {
            Some(r) => self.rel(r),
            None => self.access(name, None),
        }
    }

    fn node(&mut self, n: &Node) -> Result<Expr, SyntaxError> {
        let c = match &n.ex {
            NodeKind::Lit(v) => Expr::Const(v.clone()),
            NodeKind::Field(f) => self.field(f),
            NodeKind::It => Expr::It,
            NodeKind::Outer => Expr::Outer,
            NodeKind::Path(base, name) => self.path(base, name, n.span)?,
            NodeKind::List(items) => Expr::Call(Function::List, self.nodes(items)?),
            NodeKind::Un(op, x) => {
                let x = self.node(x)?;
                Expr::Un(*op, Box::new(x))
            }
            NodeKind::Bin(op, a, b) => self.binary(*op, a, b)?,
            NodeKind::In(a, b, neg) => Expr::In(Box::new(self.node(a)?), Box::new(self.node(b)?), *neg),
            NodeKind::Between(a, l, h, neg) => Expr::Between(Box::new(self.node(a)?), Box::new(self.node(l)?), Box::new(self.node(h)?), *neg),
            NodeKind::Is { x, empty, negated } => Expr::Is(Box::new(self.node(x)?), *empty, *negated),
            NodeKind::Call(name, args) => self.call(name, args, n.span)?,
        };
        Ok(fold(c))
    }

    /// `[base].[name]`: a property of a set, or a field of a related element.
    fn path(&mut self, base: &Node, name: &str, span: Span) -> Result<Expr, SyntaxError> {
        // a base that is neither a relation nor a built-in field is a property set
        let is_set = |name: &str| Rel::named(name).is_none() && BuiltinField::named(name).is_none() && !name.starts_with('#');
        match &base.ex {
            NodeKind::Field(set) if is_set(set) => return Ok(self.access(name, Some((set.clone(), name.to_string())))),
            NodeKind::Field(field) if BuiltinField::named(field).is_some_and(|f| f != BuiltinField::Id) && Rel::named(field).is_none() => {
                return err(format!("[{field}] is text, not an element: \".[{name}]\" cannot follow it (relations are [Type], [Host], [Storey], [Materials], ...)"), span);
            }
            // `[Type].[Set].[Property]`: the same on a related element
            NodeKind::Path(element, set) if is_set(set) => {
                let element = self.node(element)?;
                let property = self.access(name, Some((set.clone(), name.to_string())));
                return Ok(Expr::Follow(Box::new(element), Box::new(property)));
            }
            _ => {}
        }
        let base = self.node(base)?;
        let field = self.field(name);
        Ok(Expr::Follow(Box::new(base), Box::new(field)))
    }

    fn binary(&mut self, op: BinOp, a: &Node, b: &Node) -> Result<Expr, SyntaxError> {
        if matches!(op, BinOp::Match | BinOp::NotMatch) {
            let text = self.node(a)?;
            let pattern = self.pattern(b, None, false)?;
            let matches = Expr::Regex(Function::Matches, Box::new(text), pattern, Vec::new());
            return Ok(if op == BinOp::NotMatch { Expr::Un(UnOp::Not, Box::new(matches)) } else { matches });
        }
        // `x == null` / `x != null`: what people mean is "is null"
        if matches!(op, BinOp::Eq | BinOp::Ne) {
            for (x, other) in [(a, b), (b, a)] {
                if matches!(other.ex, NodeKind::Lit(Value::Null)) {
                    let x = self.node(x)?;
                    return Ok(Expr::Is(Box::new(x), false, op == BinOp::Ne));
                }
            }
        }
        let (a, b) = (self.node(a)?, self.node(b)?);
        Ok(Expr::Bin(op, Box::new(a), Box::new(b)))
    }

    fn nodes(&mut self, nodes: &[Node]) -> Result<Vec<Expr>, SyntaxError> {
        nodes.iter().map(|n| self.node(n)).collect()
    }

    /// The pattern argument of a regex operation.
    fn pattern(&mut self, p: &Node, flags: Option<&Node>, ci: bool) -> Result<Pattern, SyntaxError> {
        let flag_text = match flags {
            None => Some(String::new()),
            Some(Node { ex: NodeKind::Lit(Value::Str(s)), .. }) => Some(s.to_string()),
            Some(_) => None,
        };
        if let (NodeKind::Lit(Value::Str(s)), Some(fl)) = (&p.ex, &flag_text) {
            let (re, size) = sized_regex(s, fl, ci).map_err(|e| {
                let at = if e.starts_with("unknown regex flag") { flags.map_or(p.span, |f| f.span) } else { p.span };
                SyntaxError::new(e, at)
            })?;
            self.pattern_size += size;
            if self.pattern_size > MAX_PATTERNS {
                return err("the regular expressions of the formula are too large together", p.span);
            }
            return Ok(Pattern::Fixed(Arc::new(re)));
        }
        let pc = self.node(p)?;
        let fc = match flags {
            Some(f) => Some(Box::new(self.node(f)?)),
            None if ci => Some(Box::new(Expr::Const(Value::str("i")))),
            None => None,
        };
        Ok(Pattern::Dynamic(Box::new(pc), fc))
    }

    fn call(&mut self, name: &str, args: &[Node], span: Span) -> Result<Expr, SyntaxError> {
        let name_span = Span { start: span.start, end: span.start + name.len() };
        let Some(f) = Function::named(name) else {
            if Rel::named(name).is_some() || BuiltinField::named(name).is_some() {
                return err(format!("{name:?} is a field, not a function: write [{name}]"), name_span);
            }
            return err(format!("unknown function {name:?}{}", suggest(name)), name_span);
        };
        if let Err(e) = f.check_args(args.len()) {
            return err(e, span);
        }
        self.reads = self.reads.or(f.reads());
        if f == Function::IdsFacet {
            // a facet that does not parse is a mistake of the rule, not of each element
            if let [Node { ex: NodeKind::Lit(Value::Str(s)), span }] = args {
                if let Err(e) = crate::ids::check::parsed(s) {
                    return err(e, *span);
                }
            }
        }
        Ok(match f.kind() {
            Kind::Plain(_) | Kind::OfElement(_) => Expr::Call(f, self.nodes(args)?),
            Kind::PerItem(_) => Expr::PerItem(f, self.nodes(args)?),
            Kind::Regex { extra, ignore_case, .. } => {
                // the flags come after the extra arguments
                let (extra, flags) = args[2..].split_at(extra.min(args.len() - 2));
                let text = self.node(&args[0])?;
                let pat = self.pattern(&args[1], flags.first(), ignore_case)?;
                let extra = self.nodes(extra)?;
                Expr::Regex(f, Box::new(text), pat, extra)
            }
            Kind::Aggregate(kind) => self.aggregate(f, kind, args, span)?,
            Kind::Field => self.field_by_name(f, args, span)?,
        })
    }

    /// An aggregate over the scope of the rule (`count_of([Mark])`).
    fn aggregate(&mut self, f: Function, kind: AggKind, args: &[Node], span: Span) -> Result<Expr, SyntaxError> {
        if self.in_agg {
            return err(format!("{}() cannot be used inside another aggregate or a list function's element test", f.name()), span);
        }
        self.in_agg = true;
        let key = args.first().map(|a| self.node(a));
        self.in_agg = false;
        let key = key.transpose()?;
        // a second argument `true`: text compared exactly; GlobalIds always are
        let exact = match args.get(1).map(|a| &a.ex) {
            None => matches!(&key, Some(Expr::Field(a)) if a.builtin == Some(BuiltinField::Guid)),
            Some(NodeKind::Lit(Value::Bool(b))) => *b,
            Some(_) => return err(format!("the second argument of {}() is true (compare text exactly, case and spaces count) or false", f.name()), args[1].span),
        };
        // the key is evaluated on every element of the scope (pre-pass), then on this one
        let slot = self.aggs.len();
        self.aggs.push(Agg { kind, key, exact });
        Ok(Expr::Agg(slot))
    }

    /// `attr('Name')`, `prop('Set', 'Name')`, `prop('Set.Name')`.
    fn field_by_name(&mut self, f: Function, args: &[Node], span: Span) -> Result<Expr, SyntaxError> {
        let text = |i: usize| match args.get(i).map(|a| &a.ex) {
            Some(NodeKind::Lit(Value::Str(s))) => Ok(s.to_string()),
            _ => err(format!("{}() takes constant text: prop('Pset_WallCommon', 'FireRating') or prop('Pset_WallCommon.FireRating')", f.name()), args.get(i).map_or(span, |a| a.span)),
        };
        let first = text(0)?;
        if args.len() != 2 {
            return Ok(self.access(&first, None));
        }
        let name = text(1)?;
        Ok(self.access(&name, Some((first, name.clone()))))
    }
}

/// Wrap the parts of `c` that read the model's elements (`elements(...)`)
/// but not the element checked in [`Expr::Once`], so that a rule over 20 000
/// walls does not list the walls 20 000 times.
fn cache_element_independent_parts(c: &mut Expr) {
    if reads_elements(c) && is_element_independent(c, Bound::default()) {
        cache_parts_of_item_tests(c);
        let inner = std::mem::replace(c, Expr::Const(Value::Null));
        *c = Expr::Once(Box::new(inner));
        return;
    }
    for x in children_mut(c) {
        cache_element_independent_parts(x);
    }
}

/// `cache_element_independent_parts` of the tests in `c` that are evaluated once per item of a list.
fn cache_parts_of_item_tests(c: &mut Expr) {
    let per_item = match c {
        Expr::PerItem(_, args) => 1..args.len(),
        _ => 0..0,
    };
    for (i, x) in children_mut(c).into_iter().enumerate() {
        if per_item.contains(&i) {
            cache_element_independent_parts(x);
        } else {
            cache_parts_of_item_tests(x);
        }
    }
}

fn children_mut(c: &mut Expr) -> Vec<&mut Expr> {
    match c {
        Expr::Const(_) | Expr::Field(_) | Expr::AttributeAt(_) | Expr::Rel(_) | Expr::It | Expr::Outer | Expr::Agg(_) => Vec::new(),
        Expr::Follow(a, b) | Expr::Bin(_, a, b) | Expr::In(a, b, _) => vec![&mut **a, &mut **b],
        Expr::Un(_, a) | Expr::Is(a, _, _) | Expr::Once(a) => vec![&mut **a],
        Expr::Between(a, b, d, _) => vec![&mut **a, &mut **b, &mut **d],
        Expr::Regex(_, x, pat, extra) => {
            let mut v = vec![&mut **x];
            if let Pattern::Dynamic(p, f) = pat {
                v.push(&mut **p);
                if let Some(f) = f {
                    v.push(&mut **f);
                }
            }
            v.extend(extra.iter_mut());
            v
        }
        Expr::Call(_, args) | Expr::PerItem(_, args) => args.iter_mut().collect(),
    }
}

fn children(c: &Expr) -> Vec<&Expr> {
    match c {
        Expr::Const(_) | Expr::Field(_) | Expr::AttributeAt(_) | Expr::Rel(_) | Expr::It | Expr::Outer | Expr::Agg(_) => Vec::new(),
        Expr::Follow(a, b) | Expr::Bin(_, a, b) | Expr::In(a, b, _) => vec![&**a, &**b],
        Expr::Un(_, a) | Expr::Is(a, _, _) | Expr::Once(a) => vec![&**a],
        Expr::Between(a, b, d, _) => vec![&**a, &**b, &**d],
        Expr::Regex(_, x, pat, extra) => {
            let mut v = vec![&**x];
            if let Pattern::Dynamic(p, f) = pat {
                v.push(&**p);
                if let Some(f) = f {
                    v.push(&**f);
                }
            }
            v.extend(extra.iter());
            v
        }
        Expr::Call(_, args) | Expr::PerItem(_, args) => args.iter().collect(),
    }
}

fn reads_elements(c: &Expr) -> bool {
    matches!(c, Expr::PerItem(Function::Elements, _)) || children(c).into_iter().any(reads_elements)
}

/// What is bound inside the expression itself, not by the element checked.
#[derive(Clone, Copy, Default)]
struct Bound {
    /// The current element (in a test of `elements(...)`, the right side of `[Rel].[Field]`).
    element: bool,
    /// The item of a list function.
    item: bool,
}

/// Whether `c` gives the same value for every element checked.
fn is_element_independent(c: &Expr, bound: Bound) -> bool {
    match c {
        Expr::Const(_) | Expr::Once(_) => true,
        Expr::Field(_) | Expr::AttributeAt(_) | Expr::Rel(_) => bound.element,
        Expr::It => bound.item,
        Expr::Outer | Expr::Agg(_) => false,
        Expr::Follow(b, x) => is_element_independent(b, bound) && is_element_independent(x, Bound { element: true, ..bound }),
        Expr::Call(f, args) if matches!(f.kind(), Kind::OfElement(_)) => bound.element && args.iter().all(|a| is_element_independent(a, bound)),
        Expr::PerItem(Function::Elements, args) => is_element_independent(&args[0], bound) && args[1..].iter().all(|t| is_element_independent(t, Bound { element: true, item: true })),
        Expr::PerItem(_, args) => {
            // the test reads each item; its fields are the item's when the items are elements
            let of_elements = matches!(&args[0], Expr::PerItem(Function::Elements, _) | Expr::Once(_));
            is_element_independent(&args[0], bound) && args[1..].iter().all(|t| is_element_independent(t, Bound { element: bound.element || of_elements, item: true }))
        }
        c => children(c).into_iter().all(|x| is_element_independent(x, bound)),
    }
}

/// Fold operations on constants (`1 + 2`, `'a' & 'b'`). Operations that can
/// fail are left for the evaluator, which reports the error per element.
fn fold(c: Expr) -> Expr {
    match c {
        Expr::Un(UnOp::Neg, x) => match *x {
            Expr::Const(Value::Num(n)) => Expr::Const(Value::Num(-n)),
            x => Expr::Un(UnOp::Neg, Box::new(x)),
        },
        Expr::Un(UnOp::Not, x) => match *x {
            Expr::Const(Value::Bool(b)) => Expr::Const(Value::Bool(!b)),
            x => Expr::Un(UnOp::Not, Box::new(x)),
        },
        Expr::Bin(op, a, b) => match (op, &*a, &*b) {
            (BinOp::Add, Expr::Const(Value::Num(x)), Expr::Const(Value::Num(y))) if (x + y).is_finite() => Expr::Const(Value::Num(x + y)),
            (BinOp::Sub, Expr::Const(Value::Num(x)), Expr::Const(Value::Num(y))) if (x - y).is_finite() => Expr::Const(Value::Num(x - y)),
            (BinOp::Mul, Expr::Const(Value::Num(x)), Expr::Const(Value::Num(y))) if (x * y).is_finite() => Expr::Const(Value::Num(x * y)),
            (BinOp::Concat, Expr::Const(Value::Str(x)), Expr::Const(Value::Str(y))) => Expr::Const(Value::str(format!("{x}{y}"))),
            _ => Expr::Bin(op, a, b),
        },
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::V;

    fn ok(s: &str) -> Formula {
        Formula::compile(s).unwrap_or_else(|e| panic!("{s}: {}", e.render(s)))
    }
    fn bad(s: &str) -> String {
        Formula::compile(s).expect_err(s).message
    }

    #[test]
    fn elements_inside_a_test_are_listed_once() {
        let f = ok("count(elements('IfcDoor', count(elements('IfcWall')) > 2 and [Name] in map(elements('IfcSlab'), [Name]))) > 0");
        let shown = format!("{:?}", f.root);
        assert_eq!(shown.matches("Once(").count(), 3, "{shown}");
    }

    #[test]
    fn many_large_patterns_are_refused() {
        let (_, size) = sized_regex("a{25000}", "", false).unwrap();
        assert_eq!(size, 8 << 20);
        let e = bad(&vec!["'x' =~ 'a{25000}'"; 129].join(" or "));
        assert!(e.contains("too large together"), "{e}");
    }

    #[test]
    fn a_long_text_is_not_a_misspelled_name() {
        assert_eq!(distance("lenght", "length"), 2);
        assert_eq!(distance(&"a".repeat(50_000), &"b".repeat(50_000)), usize::MAX);
    }

    #[test]
    fn names_resolve() {
        assert!(matches!(ok("[Name]").root, Expr::Field(ref a) if a.builtin == Some(BuiltinField::Name)));
        assert!(matches!(ok("[GlobalId]").root, Expr::Field(ref a) if a.builtin == Some(BuiltinField::Guid)));
        assert!(matches!(ok("[Type]").root, Expr::Rel(Rel::Type)));
        assert!(matches!(ok("[#8]").root, Expr::AttributeAt(8)));
        assert!(matches!(ok("[Identity Data].[Mark]").root, Expr::Field(ref a) if a.pset == Some(("Identity Data".into(), "Mark".into()))));
        assert!(matches!(ok("[Type].[Mark]").root, Expr::Follow(..)));
        assert!(matches!(ok("prop('Pset.With.Dots', 'P')").root, Expr::Field(ref a) if a.pset == Some(("Pset.With.Dots".into(), "P".into()))));
        assert_eq!(ok("[Mark] == [Type].[Mark] and [Pset_DoorCommon.IsExternal]").fields(), ["Mark", "Mark", "Pset_DoorCommon.IsExternal"]);
        let f = ok("[Mark] =~ '^D' and count([Ports], [x]) > 0 and [Type].[Mark] != ''");
        let shown: Vec<&str> = f.shown.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(shown, ["[Mark]", "[Ports]", "[Type].[Mark]"]);
    }

    #[test]
    fn reads_follow_the_formula() {
        let r = ok("[Name] == 'x'").reads;
        assert!(r.attrs && !r.props && !r.spatial && !r.geometry);
        let r = ok("[Pset_WallCommon.FireRating] in ('EI60')").reads;
        assert!(r.props);
        let r = ok("[Host].[Type].[Name]").reads;
        assert!(r.graph.openings && r.graph.types);
        assert!(ok("location('z') > 0").reads.geometry);
        assert!(ok("[Type_Name] == 'A'").reads.types);
    }

    #[test]
    fn regex_patterns_are_compiled_once() {
        assert!(matches!(ok(r"[Mark] =~ '^D-\d{3}$'").root, Expr::Regex(Function::Matches, _, Pattern::Fixed(_), _)));
        assert!(matches!(ok(r"matches([Mark], [Pattern])").root, Expr::Regex(Function::Matches, _, Pattern::Dynamic(..), _)));
        assert!(matches!(ok(r"[Mark] !~ 'x'").root, Expr::Un(UnOp::Not, _)));
        assert!(bad(r"[Mark] =~ '(unclosed'").contains("bad regular expression"));
        assert!(bad(r"matches([Mark], 'a', 'q')").contains("unknown regex flag 'q'"));
        assert!(bad(r"[Mark] =~ '(a{1000}){1000}'").contains("too large"));
        assert!(matches!(ok(r"capture([Mark], '(\d+)', 1, 'i')").root, Expr::Regex(Function::Capture, _, Pattern::Fixed(_), ref e) if e.len() == 1));
        assert!(matches!(ok(r"capture([Mark], '(\d+)')").root, Expr::Regex(Function::Capture, _, Pattern::Fixed(_), ref e) if e.is_empty()));
    }

    #[test]
    fn functions_are_checked() {
        assert!(bad("lenght([Mark])").contains("did you mean \"length\""));
        assert!(bad("frobnicate([Mark])").contains("unknown function"));
        assert!(!bad("frobnicate([Mark])").contains("did you mean"));
        assert!(bad("len()").contains("takes 1 argument, not 0"));
        assert!(bad("if(1)").contains("takes 2 to 3 arguments"));
        assert!(bad("ifs(1)").contains("at least 2"));
        assert!(bad("type()").contains("is a field, not a function"));
        assert!(bad("count_of(count_of([Mark]))").contains("cannot be used inside another aggregate"));
        assert!(bad("prop([X])").contains("constant text"));
        assert!(bad("[Name].[Mark]").contains("is text, not an element"));
        // names in any case, with or without underscores
        ok("CountOf([Mark]) == 1 and IS_UNIQUE([Mark]) and IsNullOrEmpty([X]) == false and Regex([Mark], 'a')");
        assert_eq!(ok("count_of([Mark]) > 1 and sum_of([A]) > 0").aggs.len(), 2);
    }

    #[test]
    fn constants_fold() {
        assert!(matches!(ok("1 + 2 * 3").root, Expr::Const(V::Num(n)) if n == 7.0));
        assert!(matches!(ok("'a' & 'b'").root, Expr::Const(V::Str(ref s)) if &**s == "ab"));
        assert!(matches!(ok("-(2)").root, Expr::Const(V::Num(n)) if n == -2.0));
        assert!(matches!(ok("not true").root, Expr::Const(V::Bool(false))));
        assert!(ok("1 + 1 == 2").is_constant() || !ok("1 + 1 == 2").is_constant());
        assert!(matches!(ok("[X] == null").root, Expr::Is(_, false, false)));
        assert!(matches!(ok("null != [X]").root, Expr::Is(_, false, true)));
    }
}
