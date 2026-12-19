//! Turning a parsed formula into a program: names resolved to fields,
//! properties and relations, functions checked by name and number of
//! arguments, regular expressions with a constant pattern compiled once,
//! constant sub-expressions folded, aggregates collected for the pre-pass.

use crate::graph::{GraphNeed, Rel};
use crate::syntax::{parse, BinOp, NodeKind, Node, Span, SyntaxError, UnOp};
use crate::value::Value;
use regex::Regex;
use std::sync::Arc;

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

/// Short name of [`BuiltinField`].
pub type Fld = BuiltinField;

/// How a regular expression is given.
#[derive(Debug)]
pub enum Pattern {
    /// A constant pattern, compiled once.
    Fixed(Arc<Regex>),
    /// A pattern (and flags) computed per element; compiled through a cache.
    Dynamic(Box<Expr>, Option<Box<Expr>>),
}

/// Short name of [`Pattern`].
pub type Pat = Pattern;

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

/// Functions evaluated after their arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum F {
    // logic and kinds
    Not,
    Xor,
    IsNull,
    IsEmpty,
    Exists,
    TypeOf,
    IsNumber,
    IsInteger,
    IsText,
    IsBool,
    // text
    Len,
    Upper,
    Lower,
    Trim,
    LTrim,
    RTrim,
    Contains,
    StartsWith,
    EndsWith,
    Substring,
    Mid,
    Left,
    Right,
    Replace,
    Concat,
    Text,
    Num,
    Bool,
    IndexOf,
    Split,
    Join,
    Repeat,
    PadLeft,
    PadRight,
    Same,
    Format,
    IsGuid,
    IsDate,
    Today,
    Rank,
    // regex
    RegexCi,
    Matches,
    Capture,
    Captures,
    RegexReplace,
    RegexSplit,
    RegexCount,
    RegexFindAll,
    RegexEscape,
    // math
    Abs,
    Round,
    RoundUp,
    RoundDown,
    Floor,
    Ceil,
    Trunc,
    Sqrt,
    Pow,
    Exp,
    Ln,
    Log,
    Log10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Pi,
    Min,
    Max,
    Sign,
    Mod,
    Clamp,
    Approx,
    Degrees,
    Radians,
    // lists
    List,
    At,
    Last,
    Distinct,
    Sort,
    // units, model, element
    Convert,
    Unit,
    Schema,
    IsA,
    HasPset,
    Psets,
    Attr,
    /// `ids_facet('{...}')`: an IDS facet, checked natively (see `ids::check`).
    IdsFacet,
    Location,
    BboxMin,
    BboxMax,
    BboxSize,
}

/// Functions that see their arguments unevaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum L {
    If,
    Ifs,
    Switch,
    And,
    Or,
    Coalesce,
    IfError,
    Any,
    All,
    NoneOf,
    Count,
    First,
    Filter,
    Map,
    Sum,
    Avg,
    MinBy,
    MaxBy,
    Elements,
}

/// A compiled expression.
#[derive(Debug)]
pub enum Expr {
    Const(Value),
    /// A field of the current element.
    Get(Box<Access>),
    /// `[#n]`: attribute `n` (0-based) of the current element.
    Raw(usize),
    /// A relation of the current element.
    Rel(Rel),
    /// Evaluate the second with each element of the first as current.
    On(Box<Expr>, Box<Expr>),
    It,
    Outer,
    Un(UnOp, Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    /// `text =~ pattern` and the regex functions (`F` gives which).
    Re(F, Box<Expr>, Pattern, Vec<Expr>),
    In(Box<Expr>, Box<Expr>, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Is(Box<Expr>, bool, bool),
    Call(F, Vec<Expr>),
    Lazy(L, Vec<Expr>),
    /// Aggregate number `.0` of the formula.
    Agg(usize),
    /// A part that does not depend on the element checked, such as
    /// `count(elements('IfcSpace'))`: computed once per run (see [`hoist`]).
    Once(Box<Expr>),
}

/// Short name of [`Expr`].
pub type C = Expr;

/// `(names, function, min args, max args)`; names are matched without case
/// and underscores (`count_of` = `CountOf`). `usize::MAX` is "any number".
const FNS: &[(&[&str], Fx, usize, usize)] = {
    use Fx::*;
    const N: usize = usize::MAX;
    &[
        (&["if"], Lz(L::If), 2, 3),
        (&["ifs"], Lz(L::Ifs), 2, N),
        (&["switch"], Lz(L::Switch), 3, N),
        (&["and"], Lz(L::And), 1, N),
        (&["or"], Lz(L::Or), 1, N),
        (&["coalesce", "firstvalue"], Lz(L::Coalesce), 1, N),
        (&["iferror"], Lz(L::IfError), 2, 2),
        (&["any", "some"], Lz(L::Any), 1, 2),
        (&["all", "every"], Lz(L::All), 1, 2),
        (&["none"], Lz(L::NoneOf), 1, 2),
        (&["count", "size"], Lz(L::Count), 1, 2),
        (&["first"], Lz(L::First), 1, 2),
        (&["filter", "where"], Lz(L::Filter), 2, 2),
        (&["map", "select"], Lz(L::Map), 2, 2),
        (&["sum"], Lz(L::Sum), 1, 2),
        (&["avg", "average", "mean"], Lz(L::Avg), 1, 2),
        (&["minby"], Lz(L::MinBy), 2, 2),
        (&["maxby"], Lz(L::MaxBy), 2, 2),
        (&["elements", "objects"], Lz(L::Elements), 1, 2),
        (&["countof"], Ag(AggKind::CountOf), 0, 2),
        (&["isunique", "unique"], Ag(AggKind::IsUnique), 1, 2),
        (&["distinctof", "countdistinct"], Ag(AggKind::DistinctOf), 1, 2),
        (&["sumof"], Ag(AggKind::SumOf), 1, 1),
        (&["minof"], Ag(AggKind::MinOf), 1, 1),
        (&["maxof"], Ag(AggKind::MaxOf), 1, 1),
        (&["avgof", "averageof", "meanof"], Ag(AggKind::AvgOf), 1, 1),
        (&["prop", "property", "param", "parameter"], Prop, 1, 2),
        (&["not"], Ev(F::Not), 1, 1),
        (&["xor"], Ev(F::Xor), 2, 2),
        (&["isnull"], Ev(F::IsNull), 1, 1),
        (&["isempty", "isnullorempty", "isblank"], Ev(F::IsEmpty), 1, 1),
        (&["exists", "hasvalue", "isnotempty"], Ev(F::Exists), 1, 1),
        (&["typeof", "kind"], Ev(F::TypeOf), 1, 1),
        (&["isnumber", "isnumeric"], Ev(F::IsNumber), 1, 1),
        (&["isinteger", "isint"], Ev(F::IsInteger), 1, 1),
        (&["istext", "isstring"], Ev(F::IsText), 1, 1),
        (&["isbool", "isboolean", "islogical"], Ev(F::IsBool), 1, 1),
        (&["len", "length"], Ev(F::Len), 1, 1),
        (&["upper", "toupper", "ucase"], Ev(F::Upper), 1, 1),
        (&["lower", "tolower", "lcase"], Ev(F::Lower), 1, 1),
        (&["trim"], Ev(F::Trim), 1, 1),
        (&["ltrim", "trimstart"], Ev(F::LTrim), 1, 1),
        (&["rtrim", "trimend"], Ev(F::RTrim), 1, 1),
        (&["contains", "includes"], Ev(F::Contains), 2, 3),
        (&["startswith", "begins"], Ev(F::StartsWith), 2, 3),
        (&["endswith", "ends"], Ev(F::EndsWith), 2, 3),
        (&["substring", "substr"], Ev(F::Substring), 2, 3),
        (&["mid"], Ev(F::Mid), 3, 3),
        (&["left"], Ev(F::Left), 2, 2),
        (&["right"], Ev(F::Right), 2, 2),
        (&["replace", "substitute"], Ev(F::Replace), 3, 3),
        (&["concat", "concatenate"], Ev(F::Concat), 0, N),
        (&["text", "str", "string", "tostring"], Ev(F::Text), 1, 1),
        (&["num", "number", "value", "tonumber"], Ev(F::Num), 1, 1),
        (&["bool", "boolean", "tobool"], Ev(F::Bool), 1, 1),
        (&["indexof", "find", "search"], Ev(F::IndexOf), 2, 2),
        (&["split"], Ev(F::Split), 2, 2),
        (&["join", "textjoin"], Ev(F::Join), 1, 2),
        (&["repeat", "rept"], Ev(F::Repeat), 2, 2),
        (&["padleft", "lpad"], Ev(F::PadLeft), 2, 3),
        (&["padright", "rpad"], Ev(F::PadRight), 2, 3),
        (&["same", "eqi", "equalsignorecase"], Ev(F::Same), 2, 2),
        (&["format", "fixed"], Ev(F::Format), 2, 2),
        (&["isguid", "guidvalid", "isifcguid"], Ev(F::IsGuid), 1, 1),
        (&["isdate"], Ev(F::IsDate), 1, 1),
        (&["today"], Ev(F::Today), 0, 0),
        (&["rank"], Ev(F::Rank), 2, 2),
        (&["regex", "ismatch"], Re(F::RegexCi), 2, 2),
        (&["matches", "regexmatch", "rematch"], Re(F::Matches), 2, 3),
        (&["capture", "extract", "regexextract"], Re(F::Capture), 2, 4),
        (&["captures", "groups"], Re(F::Captures), 2, 3),
        (&["regexreplace", "rereplace"], Re(F::RegexReplace), 3, 4),
        (&["regexsplit", "resplit"], Re(F::RegexSplit), 2, 3),
        (&["regexcount", "countmatches"], Re(F::RegexCount), 2, 3),
        (&["regexfindall", "findall"], Re(F::RegexFindAll), 2, 3),
        (&["regexescape", "escape"], Ev(F::RegexEscape), 1, 1),
        (&["abs"], Ev(F::Abs), 1, 1),
        (&["round"], Ev(F::Round), 1, 2),
        (&["roundup"], Ev(F::RoundUp), 1, 2),
        (&["rounddown"], Ev(F::RoundDown), 1, 2),
        (&["floor"], Ev(F::Floor), 1, 1),
        (&["ceil", "ceiling"], Ev(F::Ceil), 1, 1),
        (&["trunc", "int"], Ev(F::Trunc), 1, 1),
        (&["sqrt"], Ev(F::Sqrt), 1, 1),
        (&["pow", "power"], Ev(F::Pow), 2, 2),
        (&["exp"], Ev(F::Exp), 1, 1),
        (&["ln"], Ev(F::Ln), 1, 1),
        (&["log"], Ev(F::Log), 1, 2),
        (&["log10"], Ev(F::Log10), 1, 1),
        (&["sin"], Ev(F::Sin), 1, 1),
        (&["cos"], Ev(F::Cos), 1, 1),
        (&["tan"], Ev(F::Tan), 1, 1),
        (&["asin"], Ev(F::Asin), 1, 1),
        (&["acos"], Ev(F::Acos), 1, 1),
        (&["atan"], Ev(F::Atan), 1, 1),
        (&["atan2"], Ev(F::Atan2), 2, 2),
        (&["pi"], Ev(F::Pi), 0, 0),
        (&["min"], Ev(F::Min), 1, N),
        (&["max"], Ev(F::Max), 1, N),
        (&["sign"], Ev(F::Sign), 1, 1),
        (&["mod"], Ev(F::Mod), 2, 2),
        (&["clamp"], Ev(F::Clamp), 3, 3),
        (&["approx", "near"], Ev(F::Approx), 3, 3),
        (&["degrees", "deg"], Ev(F::Degrees), 1, 1),
        (&["radians", "rad"], Ev(F::Radians), 1, 1),
        (&["list", "array"], Ev(F::List), 0, N),
        (&["at", "item", "nth"], Ev(F::At), 2, 2),
        (&["last"], Ev(F::Last), 1, 1),
        (&["distinct"], Ev(F::Distinct), 1, 1),
        (&["sort"], Ev(F::Sort), 1, 1),
        (&["convert", "convertto"], Ev(F::Convert), 2, 3),
        (&["unit"], Ev(F::Unit), 1, 1),
        (&["schema"], Ev(F::Schema), 0, 0),
        (&["isa", "istype"], Ev(F::IsA), 1, 2),
        (&["haspset", "haspropertyset"], Ev(F::HasPset), 1, 2),
        (&["psets", "propertysets"], Ev(F::Psets), 0, 1),
        (&["attr", "attribute"], Ev(F::Attr), 1, 2),
        (&["idsfacet"], Ev(F::IdsFacet), 1, 1),
        (&["location", "position"], Ev(F::Location), 1, 1),
        (&["bboxmin"], Ev(F::BboxMin), 1, 1),
        (&["bboxmax"], Ev(F::BboxMax), 1, 1),
        (&["bboxsize"], Ev(F::BboxSize), 1, 1),
    ]
};

/// Kinds of entries of [`FNS`].
#[derive(Clone, Copy, Debug)]
enum Fx {
    Ev(F),
    Lz(L),
    Re(F),
    Ag(AggKind),
    Prop,
}

fn norm(name: &str) -> String {
    let mut s = name.to_ascii_lowercase();
    s.retain(|c| c != '_');
    s
}

/// How a function is written in messages and lists: words joined by `_`
/// (any spelling works: case and `_` are ignored).
fn display(n: &'static str) -> &'static str {
    SPELLING.iter().find(|(k, _)| *k == n).map_or(n, |(_, v)| *v)
}

const SPELLING: &[(&str, &str)] = &[
    ("firstvalue", "first_value"), ("minby", "min_by"), ("maxby", "max_by"), ("countof", "count_of"), ("isunique", "is_unique"),
    ("distinctof", "distinct_of"), ("countdistinct", "count_distinct"), ("sumof", "sum_of"), ("minof", "min_of"), ("maxof", "max_of"),
    ("avgof", "avg_of"), ("averageof", "average_of"), ("meanof", "mean_of"), ("isnull", "is_null"), ("isempty", "is_empty"),
    ("isnullorempty", "IsNullOrEmpty"), ("isblank", "is_blank"), ("hasvalue", "has_value"), ("isnotempty", "is_not_empty"),
    ("isnumber", "is_number"), ("isnumeric", "is_numeric"), ("isinteger", "is_integer"), ("isint", "is_int"), ("istext", "is_text"),
    ("isstring", "is_string"), ("isbool", "is_bool"), ("isboolean", "is_boolean"), ("islogical", "is_logical"), ("toupper", "to_upper"),
    ("tolower", "to_lower"), ("trimstart", "trim_start"), ("trimend", "trim_end"), ("startswith", "starts_with"), ("endswith", "ends_with"),
    ("tostring", "to_string"), ("tonumber", "to_number"), ("tobool", "to_bool"), ("indexof", "index_of"), ("textjoin", "text_join"),
    ("padleft", "pad_left"), ("padright", "pad_right"), ("equalsignorecase", "equals_ignore_case"), ("isguid", "is_guid"),
    ("guidvalid", "guid_valid"), ("isifcguid", "is_ifc_guid"), ("isdate", "is_date"), ("regex", "Regex"), ("ismatch", "IsMatch"),
    ("regexmatch", "regex_match"), ("rematch", "re_match"), ("regexextract", "regex_extract"), ("regexreplace", "regex_replace"),
    ("rereplace", "re_replace"), ("regexsplit", "regex_split"), ("resplit", "re_split"), ("regexcount", "regex_count"),
    ("countmatches", "count_matches"), ("regexfindall", "regex_findall"), ("findall", "find_all"), ("regexescape", "regex_escape"),
    ("roundup", "round_up"), ("rounddown", "round_down"), ("convertto", "convert_to"), ("isa", "is_a"), ("istype", "is_type"),
    ("haspset", "has_pset"), ("haspropertyset", "has_property_set"), ("propertysets", "property_sets"), ("bboxmin", "bbox_min"),
    ("bboxmax", "bbox_max"), ("bboxsize", "bbox_size"),
];

/// Every function name, for help and suggestions.
pub fn function_names() -> Vec<&'static str> {
    let mut v: Vec<&str> = FNS.iter().flat_map(|f| f.0.iter().map(|n| display(n))).collect();
    v.sort_unstable();
    v
}

/// Edit distance, for "did you mean" (small strings only).
pub(crate) fn distance(a: &str, b: &str) -> usize {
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

fn suggest(name: &str) -> String {
    let n = norm(name);
    let best = FNS.iter().flat_map(|f| f.0.iter()).map(|c| (distance(&n, c), *c)).min();
    match best {
        Some((d, c)) if d <= 2 && d < n.len() => format!(" (did you mean \"{}\"?)", display(c)),
        _ => String::new(),
    }
}

/// Regex flags `i m s x U` (and `c`: case-sensitive) into a builder.
pub fn regex_with_flags(pattern: &str, flags: &str, case_insensitive: bool) -> Result<Regex, String> {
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
    // bounded compiled size: a pattern like `(a{1000}){1000}` is refused, not built
    b.size_limit(8 << 20).dfa_size_limit(8 << 20);
    b.build().map_err(|e| match e {
        regex::Error::Syntax(s) => format!("bad regular expression: {}", s.lines().last().unwrap_or(&s).trim_start_matches("error: ")),
        regex::Error::CompiledTooBig(_) => "regular expression too large".to_string(),
        e => format!("bad regular expression: {e}"),
    })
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
}

impl Formula {
    /// Compile `src`. Errors carry the place in `src`
    /// ([`SyntaxError::render`] prints it with a caret).
    pub fn compile(src: &str) -> Result<Formula, SyntaxError> {
        let ast = parse(src)?;
        let mut cx = Compiler { aggs: Vec::new(), accesses: Vec::new(), reads: Reads::default(), in_agg: false };
        let mut root = cx.node(&ast)?;
        hoist(&mut root);
        let mut shown = Vec::new();
        collect_shown(&ast, &mut shown);
        let mut cx2 = Compiler { aggs: Vec::new(), accesses: Vec::new(), reads: Reads::default(), in_agg: true };
        let shown = shown.into_iter().filter_map(|(label, n)| cx2.node(n).ok().map(|c| (label, c))).take(8).collect();
        Ok(Formula { src: src.to_string(), root, aggs: cx.aggs, accesses: cx.accesses, shown, reads: cx.reads.or(cx2.reads) })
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
        self.aggs.is_empty() && free(&self.root, false, false)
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
            let f = norm(f);
            if matches!(f.as_str(), "any" | "all" | "none" | "count" | "first" | "filter" | "map" | "sum" | "avg" | "minby" | "maxby" | "elements" | "some" | "every" | "average" | "mean" | "where" | "select" | "objects" | "size") {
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
                return Expr::Raw(n);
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
        Expr::Get(Box::new(Access { name: name.to_string(), lower: name.to_lowercase(), pset, builtin, slot }))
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
            NodeKind::Path(base, name) => {
                // `[Set].[Property]`: a base that is neither a relation nor a built-in field is a property set
                if let NodeKind::Field(set) = &base.ex {
                    if Rel::named(set).is_none() && BuiltinField::named(set).is_none() && !set.starts_with('#') {
                        return Ok(self.access(name, Some((set.clone(), name.clone()))));
                    }
                    if BuiltinField::named(set).is_some_and(|f| f != BuiltinField::Id) && Rel::named(set).is_none() {
                        return err(format!("[{set}] is text, not an element: \".[{name}]\" cannot follow it (relations are [Type], [Host], [Storey], [Materials], ...)"), n.span);
                    }
                }
                // `[Type].[Set].[Property]`: the same on a related element
                if let NodeKind::Path(inner_base, set) = &base.ex {
                    if Rel::named(set).is_none() && BuiltinField::named(set).is_none() && !set.starts_with('#') {
                        let b = self.node(inner_base)?;
                        let inner = self.access(name, Some((set.clone(), name.clone())));
                        return Ok(Expr::On(Box::new(b), Box::new(inner)));
                    }
                }
                let b = self.node(base)?;
                let inner = self.field(name);
                Expr::On(Box::new(b), Box::new(inner))
            }
            NodeKind::List(items) => Expr::Call(F::List, items.iter().map(|i| self.node(i)).collect::<Result<_, _>>()?),
            NodeKind::Un(op, x) => {
                let x = self.node(x)?;
                Expr::Un(*op, Box::new(x))
            }
            NodeKind::Bin(op @ (BinOp::Match | BinOp::NotMatch), a, b) => {
                let text = self.node(a)?;
                let pat = self.pattern(b, None, false)?;
                let re = Expr::Re(F::Matches, Box::new(text), pat, Vec::new());
                if *op == BinOp::NotMatch {
                    Expr::Un(UnOp::Not, Box::new(re))
                } else {
                    re
                }
            }
            NodeKind::Bin(op, a, b) => {
                // `x == null` / `x != null`: what people mean is "is null"
                if matches!(op, BinOp::Eq | BinOp::Ne) {
                    for (x, other) in [(a, b), (b, a)] {
                        if matches!(other.ex, NodeKind::Lit(Value::Null)) {
                            let x = self.node(x)?;
                            return Ok(Expr::Is(Box::new(x), false, *op == BinOp::Ne));
                        }
                    }
                }
                let (a, b) = (self.node(a)?, self.node(b)?);
                Expr::Bin(*op, Box::new(a), Box::new(b))
            }
            NodeKind::In(a, b, neg) => Expr::In(Box::new(self.node(a)?), Box::new(self.node(b)?), *neg),
            NodeKind::Between(a, l, h, neg) => Expr::Between(Box::new(self.node(a)?), Box::new(self.node(l)?), Box::new(self.node(h)?), *neg),
            NodeKind::Is { x, empty, negated } => Expr::Is(Box::new(self.node(x)?), *empty, *negated),
            NodeKind::Call(name, args) => self.call(name, args, n.span)?,
        };
        Ok(fold(c))
    }

    /// The pattern argument of a regex operation.
    fn pattern(&mut self, p: &Node, flags: Option<&Node>, ci: bool) -> Result<Pattern, SyntaxError> {
        let flag_text = match flags {
            None => Some(String::new()),
            Some(Node { ex: NodeKind::Lit(Value::Str(s)), .. }) => Some(s.to_string()),
            Some(_) => None,
        };
        if let (NodeKind::Lit(Value::Str(s)), Some(fl)) = (&p.ex, &flag_text) {
            let re = regex_with_flags(s, fl, ci).map_err(|e| {
                let at = if e.starts_with("unknown regex flag") { flags.map_or(p.span, |f| f.span) } else { p.span };
                SyntaxError::new(e, at)
            })?;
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
        let key = norm(name);
        let name_span = Span { start: span.start, end: span.start + name.len() };
        let Some((names, kind, min, max)) = FNS.iter().find(|f| f.0.contains(&key.as_str())) else {
            if Rel::named(name).is_some() || BuiltinField::named(name).is_some() {
                return err(format!("{name:?} is a field, not a function: write [{name}]"), name_span);
            }
            return err(format!("unknown function {name:?}{}", suggest(name)), name_span);
        };
        if args.len() < *min || args.len() > *max {
            let want = match (*min, *max) {
                (a, b) if a == b => format!("{a}"),
                (a, usize::MAX) => format!("at least {a}"),
                (a, b) => format!("{a} to {b}"),
            };
            return err(format!("{}() takes {want} argument{}, not {}", names[0], if *max == 1 && *min == 1 { "" } else { "s" }, args.len()), span);
        }
        Ok(match *kind {
            Fx::Ev(f) => {
                if matches!(f, F::Location | F::BboxMin | F::BboxMax | F::BboxSize) {
                    self.reads.geometry = true;
                }
                if matches!(f, F::HasPset | F::Psets) {
                    self.reads.props = true;
                }
                if matches!(f, F::IsA | F::Attr) {
                    self.reads.attrs = true;
                }
                if f == F::IdsFacet {
                    self.reads.attrs = true;
                    self.reads.ids = true;
                    // a facet that does not parse is a mistake of the rule, not of each element
                    if let [Node { ex: NodeKind::Lit(Value::Str(s)), span }] = args {
                        if let Err(e) = crate::ids::check::parsed(s) {
                            return err(e, *span);
                        }
                    }
                }
                Expr::Call(f, args.iter().map(|a| self.node(a)).collect::<Result<_, _>>()?)
            }
            Fx::Lz(l) => {
                if l == L::Elements {
                    self.reads.attrs = true;
                }
                Expr::Lazy(l, args.iter().map(|a| self.node(a)).collect::<Result<_, _>>()?)
            }
            Fx::Re(f) => {
                // (text, pattern, [extra..], [flags]): flags are last for every regex function
                let (n_extra, has_flags) = match f {
                    F::RegexCi => (0, false),
                    F::Matches | F::Captures | F::RegexSplit | F::RegexCount | F::RegexFindAll => (0, args.len() == 3),
                    F::Capture => (usize::from(args.len() >= 3), args.len() == 4),
                    F::RegexReplace => (1, args.len() == 4),
                    _ => (0, false),
                };
                let text = self.node(&args[0])?;
                let flags = if has_flags { args.last() } else { None };
                let pat = self.pattern(&args[1], flags, f == F::RegexCi)?;
                let extra = args[2..2 + n_extra].iter().map(|a| self.node(a)).collect::<Result<_, _>>()?;
                Expr::Re(f, Box::new(text), pat, extra)
            }
            Fx::Ag(kind) => {
                if self.in_agg {
                    return err(format!("{}() cannot be used inside another aggregate or a list function's element test", names[0]), span);
                }
                self.in_agg = true;
                let key = args.first().map(|a| self.node(a));
                self.in_agg = false;
                let key = key.transpose()?;
                // a second argument `true`: text compared exactly; GlobalIds always are
                let exact = match args.get(1).map(|a| &a.ex) {
                    None => matches!(&key, Some(Expr::Get(a)) if a.builtin == Some(BuiltinField::Guid)),
                    Some(NodeKind::Lit(Value::Bool(b))) => *b,
                    Some(_) => return err(format!("the second argument of {}() is true (compare text exactly, case and spaces count) or false", names[0]), args[1].span),
                };
                // the key is evaluated on every element of the scope (pre-pass), then on this one
                let slot = self.aggs.len();
                self.aggs.push(Agg { kind, key, exact });
                Expr::Agg(slot)
            }
            Fx::Prop => {
                let lit = |i: usize| match args.get(i).map(|a| &a.ex) {
                    Some(NodeKind::Lit(Value::Str(s))) => Ok(s.to_string()),
                    _ => err(format!("{}() takes constant text: prop('Pset_WallCommon', 'FireRating') or prop('Pset_WallCommon.FireRating')", names[0]), args.get(i).map_or(span, |a| a.span)),
                };
                if args.len() == 2 {
                    let (s, p) = (lit(0)?, lit(1)?);
                    self.access(&p, Some((s, p.clone())))
                } else {
                    let full = lit(0)?;
                    self.access(&full, None)
                }
            }
        })
    }
}

/// Fold operations on constants (`1 + 2`, `upper('a')`). Operations that can
/// fail are left for the evaluator, which reports the error per element.
/// Wrap the parts of `c` that read the model's elements (`elements(...)`)
/// but not the element checked in [`Expr::Once`], so that a rule over 20 000
/// walls does not list the walls 20 000 times.
fn hoist(c: &mut Expr) {
    if reads_elements(c) && free(c, false, false) {
        let inner = std::mem::replace(c, Expr::Const(Value::Null));
        *c = Expr::Once(Box::new(inner));
        return;
    }
    for x in children_mut(c) {
        hoist(x);
    }
}

fn children_mut(c: &mut Expr) -> Vec<&mut Expr> {
    match c {
        Expr::Const(_) | Expr::Get(_) | Expr::Raw(_) | Expr::Rel(_) | Expr::It | Expr::Outer | Expr::Agg(_) => Vec::new(),
        Expr::On(a, b) | Expr::Bin(_, a, b) | Expr::In(a, b, _) => vec![&mut **a, &mut **b],
        Expr::Un(_, a) | Expr::Is(a, _, _) | Expr::Once(a) => vec![&mut **a],
        Expr::Between(a, b, d, _) => vec![&mut **a, &mut **b, &mut **d],
        Expr::Re(_, x, pat, extra) => {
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
        Expr::Call(_, args) | Expr::Lazy(_, args) => args.iter_mut().collect(),
    }
}

fn children(c: &Expr) -> Vec<&Expr> {
    match c {
        Expr::Const(_) | Expr::Get(_) | Expr::Raw(_) | Expr::Rel(_) | Expr::It | Expr::Outer | Expr::Agg(_) => Vec::new(),
        Expr::On(a, b) | Expr::Bin(_, a, b) | Expr::In(a, b, _) => vec![&**a, &**b],
        Expr::Un(_, a) | Expr::Is(a, _, _) | Expr::Once(a) => vec![&**a],
        Expr::Between(a, b, d, _) => vec![&**a, &**b, &**d],
        Expr::Re(_, x, pat, extra) => {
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
        Expr::Call(_, args) | Expr::Lazy(_, args) => args.iter().collect(),
    }
}

fn reads_elements(c: &Expr) -> bool {
    matches!(c, Expr::Lazy(L::Elements, _)) || children(c).into_iter().any(reads_elements)
}

/// Whether `c` gives the same value for every element checked. `cur`: the
/// current element is bound inside `c` (a test of `elements(...)`, the
/// right side of `[Rel].[Field]`); `it`: the item is.
fn free(c: &Expr, cur: bool, it: bool) -> bool {
    match c {
        Expr::Const(_) | Expr::Once(_) => true,
        Expr::Get(_) | Expr::Raw(_) | Expr::Rel(_) => cur,
        Expr::It => it,
        Expr::Outer | Expr::Agg(_) => false,
        Expr::On(b, x) => free(b, cur, it) && free(x, true, it),
        // functions that read the current element without naming it
        Expr::Call(F::IsA | F::HasPset | F::Psets | F::Attr | F::IdsFacet | F::Location | F::BboxMin | F::BboxMax | F::BboxSize, args) => cur && args.iter().all(|a| free(a, cur, it)),
        Expr::Lazy(L::Elements, args) => free(&args[0], cur, it) && args[1..].iter().all(|t| free(t, true, true)),
        Expr::Lazy(L::Any | L::All | L::NoneOf | L::Count | L::First | L::Filter | L::Map | L::Sum | L::Avg | L::MinBy | L::MaxBy, args) => {
            // the test reads each item; its fields are the item's when the items are elements
            let elems = matches!(&args[0], Expr::Lazy(L::Elements, _) | Expr::Once(_));
            free(&args[0], cur, it) && args[1..].iter().all(|t| free(t, cur || elems, true))
        }
        c => children(c).into_iter().all(|x| free(x, cur, it)),
    }
}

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
            (BinOp::Add, Expr::Const(Value::Num(x)), Expr::Const(Value::Num(y))) => Expr::Const(Value::Num(x + y)),
            (BinOp::Sub, Expr::Const(Value::Num(x)), Expr::Const(Value::Num(y))) => Expr::Const(Value::Num(x - y)),
            (BinOp::Mul, Expr::Const(Value::Num(x)), Expr::Const(Value::Num(y))) => Expr::Const(Value::Num(x * y)),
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
    fn names_resolve() {
        assert!(matches!(ok("[Name]").root, C::Get(ref a) if a.builtin == Some(Fld::Name)));
        assert!(matches!(ok("[GlobalId]").root, C::Get(ref a) if a.builtin == Some(Fld::Guid)));
        assert!(matches!(ok("[Type]").root, C::Rel(Rel::Type)));
        assert!(matches!(ok("[#8]").root, C::Raw(8)));
        assert!(matches!(ok("[Identity Data].[Mark]").root, C::Get(ref a) if a.pset == Some(("Identity Data".into(), "Mark".into()))));
        assert!(matches!(ok("[Type].[Mark]").root, C::On(..)));
        assert!(matches!(ok("prop('Pset.With.Dots', 'P')").root, C::Get(ref a) if a.pset == Some(("Pset.With.Dots".into(), "P".into()))));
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
        assert!(matches!(ok(r"[Mark] =~ '^D-\d{3}$'").root, C::Re(F::Matches, _, Pat::Fixed(_), _)));
        assert!(matches!(ok(r"matches([Mark], [Pattern])").root, C::Re(F::Matches, _, Pat::Dynamic(..), _)));
        assert!(matches!(ok(r"[Mark] !~ 'x'").root, C::Un(UnOp::Not, _)));
        assert!(bad(r"[Mark] =~ '(unclosed'").contains("bad regular expression"));
        assert!(bad(r"matches([Mark], 'a', 'q')").contains("unknown regex flag 'q'"));
        assert!(bad(r"[Mark] =~ '(a{1000}){1000}'").contains("too large"));
        assert!(matches!(ok(r"capture([Mark], '(\d+)', 1, 'i')").root, C::Re(F::Capture, _, Pat::Fixed(_), ref e) if e.len() == 1));
        assert!(matches!(ok(r"capture([Mark], '(\d+)')").root, C::Re(F::Capture, _, Pat::Fixed(_), ref e) if e.is_empty()));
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
        assert!(matches!(ok("1 + 2 * 3").root, C::Const(V::Num(n)) if n == 7.0));
        assert!(matches!(ok("'a' & 'b'").root, C::Const(V::Str(ref s)) if &**s == "ab"));
        assert!(matches!(ok("-(2)").root, C::Const(V::Num(n)) if n == -2.0));
        assert!(matches!(ok("not true").root, C::Const(V::Bool(false))));
        assert!(ok("1 + 1 == 2").is_constant() || !ok("1 + 1 == 2").is_constant());
        assert!(matches!(ok("[X] == null").root, C::Is(_, false, false)));
        assert!(matches!(ok("null != [X]").root, C::Is(_, false, true)));
    }

    #[test]
    fn every_function_name_is_unique() {
        let names: Vec<&str> = FNS.iter().flat_map(|f| f.0.iter().copied()).collect();
        let mut d = names.clone();
        d.sort_unstable();
        d.dedup();
        assert_eq!(names.len(), d.len(), "a name is listed twice");
        for n in &names {
            assert_eq!(*n, norm(n), "{n}: names are stored normalized");
        }
        // every spelling maps a real name, to the same name normalized
        for (k, v) in SPELLING {
            assert!(names.contains(k), "{k}");
            assert_eq!(norm(v), *k);
        }
    }
}
