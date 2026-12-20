//! The functions of the formula language. Each one is declared once, in
//! [`functions!`] below: its names, number of arguments, the data it reads
//! and how it runs. To add a function, add its line and write what it runs.

use crate::compile::{distance, AggKind, Expr, Reads};
use crate::eval::{date, geometry, list, logic, math, model, regex, text, Env, EvalResult};
use ::regex::Regex;

/// A function that evaluates its arguments itself, in its own order.
type Run = fn(&Env, &[Expr]) -> EvalResult;

/// How a function compiles and runs.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// Reads nothing of the element checked but through its arguments.
    Plain(Run),
    /// Reads the element checked without naming it.
    OfElement(Run),
    /// A list function: the arguments after the first are evaluated on each item.
    PerItem(Run),
    /// `(text, pattern, [extra..], [flags])`, with at most `extra` extra arguments.
    Regex { extra: usize, ignore_case: bool, run: fn(&Env, &Regex, &str, &[Expr]) -> EvalResult },
    /// Computed over the scope before the checks.
    Aggregate(AggKind),
    /// `prop()`: a field named by constant text.
    Field,
}
use Kind::{Aggregate, Field, OfElement, PerItem, Plain};

/// A regex function whose flags are its last argument.
const fn with_flags(extra: usize, run: fn(&Env, &Regex, &str, &[Expr]) -> EvalResult) -> Kind {
    Kind::Regex { extra, ignore_case: false, run }
}

struct Declaration {
    /// As messages and lists show them: words joined by `_`. Any spelling
    /// works, case and `_` are ignored (`count_of` = `CountOf`).
    names: &'static [&'static str],
    min_args: usize,
    max_args: usize,
    kind: Kind,
}

/// "Any number" of arguments.
const ANY: usize = usize::MAX;

/// `Function(names; least arguments, most arguments; fields of [`Reads`]) = kind;`
macro_rules! functions {
    ($($(#[$doc:meta])* $function:ident($($name:literal),+; $min:expr, $max:expr; $($read:ident),*) = $kind:expr;)+) => {
        /// A function of the formula language.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Function {
            $($(#[$doc])* $function,)+
        }

        static DECLARATIONS: &[Declaration] = &[$(Declaration { names: &[$($name),+], min_args: $min, max_args: $max, kind: $kind }),+];

        const ALL: &[Function] = &[$(Function::$function),+];

        impl Function {
            /// The data the function itself reads, besides its arguments.
            pub(crate) fn reads(self) -> Reads {
                match self {
                    $(Function::$function => Reads { $($read: true,)* ..Reads::default() },)+
                }
            }
        }
    };
}

functions! {
    // conditions
    If("if"; 2, 3;) = Plain(logic::if_);
    Ifs("ifs"; 2, ANY;) = Plain(logic::ifs);
    Switch("switch"; 3, ANY;) = Plain(logic::switch);
    And("and"; 1, ANY;) = Plain(logic::and);
    Or("or"; 1, ANY;) = Plain(logic::or);
    Not("not"; 1, 1;) = Plain(logic::not);
    Xor("xor"; 2, 2;) = Plain(logic::xor);
    Coalesce("coalesce", "first_value"; 1, ANY;) = Plain(logic::coalesce);
    IfError("iferror"; 2, 2;) = Plain(logic::if_error);
    // kinds of values
    IsNull("is_null"; 1, 1;) = Plain(logic::is_null);
    IsEmpty("is_empty", "IsNullOrEmpty", "is_blank"; 1, 1;) = Plain(logic::is_empty);
    Exists("exists", "has_value", "is_not_empty"; 1, 1;) = Plain(logic::exists);
    TypeOf("typeof", "kind"; 1, 1;) = Plain(logic::type_of);
    IsNumber("is_number", "is_numeric"; 1, 1;) = Plain(logic::is_number);
    IsInteger("is_integer", "is_int"; 1, 1;) = Plain(logic::is_integer);
    IsText("is_text", "is_string"; 1, 1;) = Plain(logic::is_text);
    IsBool("is_bool", "is_boolean", "is_logical"; 1, 1;) = Plain(logic::is_bool);
    Text("text", "str", "string", "to_string"; 1, 1;) = Plain(text::to_text);
    Num("num", "number", "value", "to_number"; 1, 1;) = Plain(math::to_number);
    Bool("bool", "boolean", "to_bool"; 1, 1;) = Plain(logic::to_bool);
    // lists and their items
    Any("any", "some"; 1, 2;) = PerItem(list::any);
    All("all", "every"; 1, 2;) = PerItem(list::all);
    NoneOf("none"; 1, 2;) = PerItem(list::none);
    Count("count", "size"; 1, 2;) = PerItem(list::count);
    First("first"; 1, 2;) = PerItem(list::first);
    Filter("filter", "where"; 2, 2;) = PerItem(list::filter);
    Map("map", "select"; 2, 2;) = PerItem(list::map);
    Sum("sum"; 1, 2;) = PerItem(list::sum);
    Avg("avg", "average", "mean"; 1, 2;) = PerItem(list::avg);
    MinBy("min_by"; 2, 2;) = PerItem(list::min_by);
    MaxBy("max_by"; 2, 2;) = PerItem(list::max_by);
    /// `elements('IfcWall', [test])`: the elements of a type.
    Elements("elements", "objects"; 1, 2; attrs) = PerItem(list::elements);
    List("list", "array"; 0, ANY;) = Plain(list::list);
    At("at", "item", "nth"; 2, 2;) = Plain(list::at);
    Last("last"; 1, 1;) = Plain(list::last);
    Distinct("distinct"; 1, 1;) = Plain(list::distinct);
    Sort("sort"; 1, 1;) = Plain(list::sort);
    // over the elements of the rule's scope
    CountOf("count_of"; 0, 2;) = Aggregate(AggKind::CountOf);
    IsUnique("is_unique", "unique"; 1, 2;) = Aggregate(AggKind::IsUnique);
    DistinctOf("distinct_of", "count_distinct"; 1, 2;) = Aggregate(AggKind::DistinctOf);
    SumOf("sum_of"; 1, 1;) = Aggregate(AggKind::SumOf);
    MinOf("min_of"; 1, 1;) = Aggregate(AggKind::MinOf);
    MaxOf("max_of"; 1, 1;) = Aggregate(AggKind::MaxOf);
    AvgOf("avg_of", "average_of", "mean_of"; 1, 1;) = Aggregate(AggKind::AvgOf);
    // text
    Len("len", "length"; 1, 1;) = Plain(text::len);
    Upper("upper", "to_upper", "ucase"; 1, 1;) = Plain(text::upper);
    Lower("lower", "to_lower", "lcase"; 1, 1;) = Plain(text::lower);
    Trim("trim"; 1, 1;) = Plain(text::trim);
    LTrim("ltrim", "trim_start"; 1, 1;) = Plain(text::trim_start);
    RTrim("rtrim", "trim_end"; 1, 1;) = Plain(text::trim_end);
    Contains("contains", "includes"; 2, 3;) = Plain(text::contains);
    StartsWith("starts_with", "begins"; 2, 3;) = Plain(text::starts_with);
    EndsWith("ends_with", "ends"; 2, 3;) = Plain(text::ends_with);
    Substring("substring", "substr"; 2, 3;) = Plain(text::substring);
    Mid("mid"; 3, 3;) = Plain(text::mid);
    Left("left"; 2, 2;) = Plain(text::left);
    Right("right"; 2, 2;) = Plain(text::right);
    Replace("replace", "substitute"; 3, 3;) = Plain(text::replace);
    Concat("concat", "concatenate"; 0, ANY;) = Plain(text::concat);
    IndexOf("index_of", "find", "search"; 2, 2;) = Plain(text::index_of);
    Split("split"; 2, 2;) = Plain(text::split);
    Join("join", "text_join"; 1, 2;) = Plain(text::join);
    Repeat("repeat", "rept"; 2, 2;) = Plain(text::repeat);
    PadLeft("pad_left", "lpad"; 2, 3;) = Plain(text::pad_left);
    PadRight("pad_right", "rpad"; 2, 3;) = Plain(text::pad_right);
    Same("same", "eqi", "equals_ignore_case"; 2, 2;) = Plain(text::same);
    Format("format", "fixed"; 2, 2;) = Plain(text::format);
    Rank("rank"; 2, 2;) = Plain(text::rank);
    IsGuid("is_guid", "guid_valid", "is_ifc_guid"; 1, 1;) = Plain(text::is_guid);
    IsDate("is_date"; 1, 1;) = Plain(date::is_date);
    Today("today"; 0, 0;) = Plain(date::today);
    // regular expressions
    RegexCi("Regex", "IsMatch"; 2, 2;) = Kind::Regex { extra: 0, ignore_case: true, run: regex::matches };
    Matches("matches", "regex_match", "re_match"; 2, 3;) = with_flags(0, regex::matches);
    Capture("capture", "extract", "regex_extract"; 2, 4;) = with_flags(1, regex::capture);
    Captures("captures", "groups"; 2, 3;) = with_flags(0, regex::captures);
    RegexReplace("regex_replace", "re_replace"; 3, 4;) = with_flags(1, regex::replace);
    RegexSplit("regex_split", "re_split"; 2, 3;) = with_flags(0, regex::split);
    RegexCount("regex_count", "count_matches"; 2, 3;) = with_flags(0, regex::count);
    RegexFindAll("regex_findall", "find_all"; 2, 3;) = with_flags(0, regex::find_all);
    RegexEscape("regex_escape", "escape"; 1, 1;) = Plain(regex::escape);
    // math
    Abs("abs"; 1, 1;) = Plain(math::abs);
    Round("round"; 1, 2;) = Plain(math::round);
    RoundUp("round_up"; 1, 2;) = Plain(math::round_up);
    RoundDown("round_down"; 1, 2;) = Plain(math::round_down);
    Floor("floor"; 1, 1;) = Plain(math::floor);
    Ceil("ceil", "ceiling"; 1, 1;) = Plain(math::ceil);
    Trunc("trunc", "int"; 1, 1;) = Plain(math::trunc);
    Sqrt("sqrt"; 1, 1;) = Plain(math::sqrt);
    Pow("pow", "power"; 2, 2;) = Plain(math::pow);
    Exp("exp"; 1, 1;) = Plain(math::exp);
    Ln("ln"; 1, 1;) = Plain(math::ln);
    Log("log"; 1, 2;) = Plain(math::log);
    Log10("log10"; 1, 1;) = Plain(math::log10);
    Sin("sin"; 1, 1;) = Plain(math::sin);
    Cos("cos"; 1, 1;) = Plain(math::cos);
    Tan("tan"; 1, 1;) = Plain(math::tan);
    Asin("asin"; 1, 1;) = Plain(math::asin);
    Acos("acos"; 1, 1;) = Plain(math::acos);
    Atan("atan"; 1, 1;) = Plain(math::atan);
    Atan2("atan2"; 2, 2;) = Plain(math::atan2);
    Pi("pi"; 0, 0;) = Plain(math::pi);
    Min("min"; 1, ANY;) = Plain(math::min);
    Max("max"; 1, ANY;) = Plain(math::max);
    Sign("sign"; 1, 1;) = Plain(math::sign);
    Mod("mod"; 2, 2;) = Plain(math::modulo);
    Clamp("clamp"; 3, 3;) = Plain(math::clamp);
    Approx("approx", "near"; 3, 3;) = Plain(math::approx);
    Degrees("degrees", "deg"; 1, 1;) = Plain(math::degrees);
    Radians("radians", "rad"; 1, 1;) = Plain(math::radians);
    // units, model, element
    Convert("convert", "convert_to"; 2, 3;) = Plain(model::convert);
    Unit("unit"; 1, 1;) = Plain(model::unit);
    Schema("schema"; 0, 0;) = Plain(model::schema);
    Prop("prop", "property", "param", "parameter"; 1, 2;) = Field;
    IsA("is_a", "is_type"; 1, 2; attrs) = OfElement(model::is_a);
    HasPset("has_pset", "has_property_set"; 1, 2; props) = OfElement(model::has_pset);
    Psets("psets", "property_sets"; 0, 1; props) = OfElement(model::psets);
    Attr("attr", "attribute"; 1, 2; attrs) = OfElement(model::attr);
    /// `ids_facet('{...}')`: an IDS facet, checked natively (see `ids::check`).
    IdsFacet("idsfacet"; 1, 1; attrs, ids) = OfElement(model::ids_facet);
    Location("location", "position"; 1, 1; geometry) = OfElement(geometry::location);
    BboxMin("bbox_min"; 1, 1; geometry) = OfElement(geometry::bbox_min);
    BboxMax("bbox_max"; 1, 1; geometry) = OfElement(geometry::bbox_max);
    BboxSize("bbox_size"; 1, 1; geometry) = OfElement(geometry::bbox_size);
}

/// A name without case and underscores.
fn norm(name: &str) -> String {
    let mut s = name.to_ascii_lowercase();
    s.retain(|c| c != '_');
    s
}

impl Function {
    fn declaration(self) -> &'static Declaration {
        &DECLARATIONS[self as usize]
    }

    /// The function of this name, in any spelling.
    pub(crate) fn named(name: &str) -> Option<Function> {
        let key = norm(name);
        let is_key = |n: &&str| n.bytes().filter(|b| *b != b'_').map(|b| b.to_ascii_lowercase()).eq(key.bytes());
        ALL.iter().copied().find(|f| f.declaration().names.iter().any(is_key))
    }

    pub(crate) fn kind(self) -> Kind {
        self.declaration().kind
    }

    /// The name messages about its arguments use.
    pub(crate) fn name(self) -> String {
        norm(self.declaration().names[0])
    }

    /// What is wrong with calling it with `n` arguments, if anything.
    pub(crate) fn check_args(self, n: usize) -> Result<(), String> {
        let (min, max) = (self.declaration().min_args, self.declaration().max_args);
        if (min..=max).contains(&n) {
            return Ok(());
        }
        let want = match (min, max) {
            (a, b) if a == b => format!("{a}"),
            (a, ANY) => format!("at least {a}"),
            (a, b) => format!("{a} to {b}"),
        };
        Err(format!("{}() takes {want} argument{}, not {n}", self.name(), if max == 1 && min == 1 { "" } else { "s" }))
    }
}

fn names() -> impl Iterator<Item = &'static str> {
    DECLARATIONS.iter().flat_map(|d| d.names.iter().copied())
}

/// Every function name, for help and suggestions.
pub fn function_names() -> Vec<&'static str> {
    let mut v: Vec<&str> = names().collect();
    v.sort_unstable();
    v
}

/// The function name closest to `name`, for "did you mean".
pub(crate) fn suggest(name: &str) -> String {
    let n = norm(name);
    let best = names().map(|shown| (norm(shown), shown)).map(|(key, shown)| (distance(&n, &key), key, shown)).min();
    match best {
        Some((d, _, shown)) if d <= 2 && d < n.len() => format!(" (did you mean \"{shown}\"?)"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_name_is_unique() {
        let names: Vec<String> = names().map(norm).collect();
        let mut d = names.clone();
        d.sort_unstable();
        d.dedup();
        assert_eq!(names.len(), d.len(), "a name is listed twice");
        // every spelling finds the function it is declared for
        for f in ALL {
            for n in f.declaration().names {
                assert_eq!(Function::named(n), Some(*f), "{n}");
            }
        }
    }

    /// A box of 4 x 2 x 3 m at (1, 2, 0), named `W1`.
    const WALL: &str = "ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;DATA;\
        #1=IFCCARTESIANPOINT((0.,0.,0.));#2=IFCAXIS2PLACEMENT3D(#1,$,$);#3=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#2,$);\
        #4=IFCCARTESIANPOINT((1.,2.,0.));#5=IFCAXIS2PLACEMENT3D(#4,$,$);#6=IFCLOCALPLACEMENT($,#5);\
        #7=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4.,2.);#8=IFCDIRECTION((0.,0.,1.));#9=IFCEXTRUDEDAREASOLID(#7,#2,#8,3.);\
        #10=IFCSHAPEREPRESENTATION(#3,'Body','SweptSolid',(#9));#11=IFCPRODUCTDEFINITIONSHAPE($,$,(#10));\
        #12=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'W1',$,$,#6,#11,$,$);ENDSEC;END-ISO-10303-21;";

    /// The value of `formula` on the wall, as text.
    fn value(m: &ifcnext::Model, formula: &str) -> String {
        let f = crate::Formula::compile(formula).unwrap_or_else(|e| panic!("{}", e.render(formula)));
        match &crate::evaluate(m, &f, &["IfcWall".into()], &[], 1)[0].value {
            Ok(crate::Value::Null) => "null".into(),
            Ok(v) => v.to_string(),
            Err(e) => format!("error: {e}"),
        }
    }

    /// What every function does with missing values and with an argument that
    /// fails. What each one computes is in `tests/functions.rs`.
    #[test]
    fn null_and_failing_arguments() {
        let m = ifcnext::Model::from_bytes(WALL.into()).unwrap();
        // the functions that do not give null when every argument is null
        const NO_AXIS: &str = "error: axis \"\": use 'x', 'y' or 'z'";
        let not_null = [
            ("isnull", "true"), ("isempty", "true"), ("exists", "false"), ("isnumber", "false"), ("isinteger", "false"), ("istext", "false"), ("isbool", "false"),
            ("any", "false"), ("all", "true"), ("none", "true"), ("count", "0"), ("filter", ""), ("map", ""), ("sum", "0"), ("elements", ""), ("list", ""), ("distinct", ""), ("sort", ""),
            ("concat", ""), ("join", ""), ("pi", "3.141592653589793"), ("schema", "IFC4"), ("psets", ""),
            ("location", NO_AXIS), ("bboxmin", NO_AXIS), ("bboxmax", NO_AXIS), ("bboxsize", NO_AXIS),
        ];
        let mut seen = Vec::new();
        for f in ALL.iter().filter(|f| !matches!(f.kind(), Kind::Aggregate(_) | Kind::Field)) {
            let (name, n) = (f.name(), f.declaration().min_args);
            let got = value(&m, &format!("{name}({})", vec!["[Nope]"; n].join(", ")));
            if got != "null" && *f != Function::Today {
                seen.push((name.clone(), got));
            }
            if n > 0 {
                let failing = value(&m, &format!("{name}({})", [&["1 / 0"], &vec!["'x'"; n - 1][..]].concat().join(", ")));
                assert_eq!(failing, if *f == Function::IfError { "x" } else { "error: division by zero" }, "{name}");
            }
        }
        assert_eq!(seen, not_null.map(|(n, v)| (n.to_string(), v.to_string())));
    }

    #[test]
    fn geometry_and_rest() {
        let m = ifcnext::Model::from_bytes(WALL.into()).unwrap();
        for (formula, want) in [
            ("location('Y')", "2"),
            ("bbox_min('x')", "-1"),
            ("bbox_max('x')", "3"),
            ("bbox_size('z')", "3"),
            ("bbox_size('w')", "error: axis \"w\": use 'x', 'y' or 'z'"),
            ("round(tan(pi() / 4), 9)", "1"),
            ("round(degrees(acos(0)), 9)", "90"),
            ("round(degrees(atan(1)), 9)", "45"),
            (r#"idsfacet('{"facet": "attribute", "name": "Name", "value": "W1"}')"#, "true"),
            (r#"idsfacet('{"facet": "attribute", "name": "Name", "value": "W2"}')"#, "false"),
        ] {
            assert_eq!(value(&m, formula), want, "{formula}");
        }
    }
}
