//! Every function and operator, evaluated on door D1 of the `common` model
//! (Tag `D-001`, OverallWidth 900, in wall W1, type `Single`).

mod common;

use ifcnext::query::Filter;
use ifcnext::Model;
use ifcnext_validate::{evaluate, function_names, Formula, V};
use std::sync::OnceLock;

fn model() -> &'static Model {
    static M: OnceLock<Model> = OnceLock::new();
    M.get_or_init(common::model)
}

/// The value of `f` on D1, as text: `null`, `'text'`, `[a, b]`, numbers and
/// booleans as they print, `ERR: message` for an evaluation error.
fn ev(f: &str) -> String {
    let c = Formula::compile(f).unwrap_or_else(|e| panic!("{f}: {}", e.render(f)));
    let r = evaluate(model(), &c, &["IfcDoor".into()], &[Filter::parse("name=D1").unwrap()], 1);
    show(&r[0].value)
}

fn show(v: &Result<V, String>) -> String {
    fn one(v: &V) -> String {
        match v {
            V::Null => "null".into(),
            V::Str(s) => format!("'{s}'"),
            V::List(l) => format!("[{}]", l.iter().map(one).collect::<Vec<_>>().join(", ")),
            v => v.to_string(),
        }
    }
    match v {
        Ok(v) => one(v),
        Err(e) => format!("ERR: {e}"),
    }
}

fn table(cases: &[(&str, &str)]) {
    let mut bad = Vec::new();
    for (f, want) in cases {
        let got = ev(f);
        let ok = match want.strip_prefix("ERR~") {
            Some(part) => got.starts_with("ERR: ") && got.contains(part),
            None => got == *want,
        };
        if !ok {
            bad.push(format!("{f}\n   want {want}\n   got  {got}"));
        }
    }
    assert!(bad.is_empty(), "{} of {} cases wrong:\n{}", bad.len(), cases.len(), bad.join("\n"));
}

#[test]
fn arithmetic_and_comparison() {
    table(&[
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("2 ^ 3 ^ 2", "512"),
        ("-2 ^ 2", "-4"),
        ("7 % 3", "1"),
        ("-7 % 3", "2"),
        ("7 / 2", "3.5"),
        ("1 / 0", "ERR~division by zero"),
        ("1 % 0", "ERR~modulo by zero"),
        ("0.1 + 0.2 == 0.3", "true"),
        ("'10' > 9", "true"),
        ("'10' > '9'", "true"),
        ("'b' > 'a'", "true"),
        ("'abc' > 1", "ERR~cannot compare"),
        ("[OverallWidth] + 100", "1000"),
        ("[Nope] + 1", "null"),
        ("'3' * '4'", "12"),
        ("'a' + 1", "ERR~join text with &"),
        ("'a' & 1 & [Nope] & true", "'a1true'"),
        ("1 == '1'", "true"),
        ("1 == 'x'", "false"),
        ("true == 'Yes'", "true"),
        ("true == 1", "true"),
        ("[Tag] == 'D-001'", "true"),
        ("[Tag] == 'd-001'", "false"),
        ("[Tag] != 'x'", "true"),
        ("[Nope] != 'x'", "null"),
        ("[Host] == 'W1'", "true"),
        ("[OverallWidth] between 800 and 900", "true"),
        ("[OverallWidth] not between 800 and 900", "false"),
        ("[Nope] between 1 and 2", "null"),
        ("[Tag] in ('D-001', 'D-002')", "true"),
        ("[Tag] not in ('D-001')", "false"),
        ("[Nope] in (1, 2)", "null"),
        ("[Tag] in 'D-001'", "true"),
        ("[Tag] in ()", "false"),
        ("(1, 2) == (1, 2)", "true"),
        ("(1, 2) == 1", "ERR~cannot be compared with a single value"),
        ("2 ^ 2000", "ERR~not a finite number"),
    ]);
}

#[test]
fn logic() {
    table(&[
        ("true and false", "false"),
        ("true or false", "true"),
        ("true xor true", "false"),
        ("false implies false", "true"),
        ("true implies false", "false"),
        ("[Nope] implies false", "null"),
        ("[Nope] implies true", "true"),
        ("not [Nope]", "null"),
        ("!true", "false"),
        ("AND(true, true, [Nope])", "null"),
        ("AND(true, false, [Nope])", "false"),
        ("OR(false, [Nope], true)", "true"),
        ("NOT(false)", "true"),
        ("xor(true, [Nope])", "null"),
        ("if([OverallWidth] > 800, 'wide', 'narrow')", "'wide'"),
        ("if(false, 1)", "null"),
        ("ifs([OverallWidth] < 800, 'S', [OverallWidth] < 1000, 'M', 'L')", "'M'"),
        ("ifs(false, 1)", "null"),
        ("switch([Tag], 'D-002', 2, 'D-001', 1, 0)", "1"),
        ("switch([Tag], 'x', 2)", "null"),
        ("coalesce([Nope], '', 'x')", "'x'"),
        ("iferror(1 / 0, 'div')", "'div'"),
        ("'yes' and 'no'", "false"),
        ("'maybe' and true", "ERR~is not true or false"),
        ("1 and 2", "true"),
        ("[Nope] is null", "true"),
        ("[Tag] is not null", "true"),
        ("'' is empty", "true"),
        ("'  ' is empty", "true"),
        ("isnull([Nope])", "true"),
        ("isempty([Nope])", "true"),
        ("IsNullOrEmpty('')", "true"),
        ("exists([Tag])", "true"),
        ("hasvalue([Nope])", "false"),
    ]);
}

#[test]
fn text() {
    table(&[
        ("len([Tag])", "5"),
        ("len([Nope])", "null"),
        ("length('ü日本')", "3"),
        ("upper('ab')", "'AB'"),
        ("lower('AB')", "'ab'"),
        ("trim('  a  ')", "'a'"),
        ("ltrim('  a ')", "'a '"),
        ("rtrim(' a  ')", "' a'"),
        ("contains([Tag], '-0')", "true"),
        ("contains([Tag], 'd-', true)", "true"),
        ("contains([Tag], 'd-')", "false"),
        ("startswith([Tag], 'D')", "true"),
        ("endswith([Tag], '01')", "true"),
        ("contains(('a', 'b'), 'b')", "true"),
        ("contains([Materials], 'x')", "false"),
        ("substring('abcdef', 2)", "'cdef'"),
        ("substring('abcdef', 1, 3)", "'bcd'"),
        ("substring('abcdef', -2)", "'ef'"),
        ("substring('abc', 10)", "''"),
        ("substring('abc', 1, -1)", "''"),
        ("mid('abcdef', 2, 3)", "'bcd'"),
        ("left('abcdef', 2)", "'ab'"),
        ("right('abcdef', 2)", "'ef'"),
        ("right('ab', 9)", "'ab'"),
        ("left('ü日本', 2)", "'ü日'"),
        ("replace('a-b-c', '-', '_')", "'a_b_c'"),
        ("replace('abc', '', 'x')", "'abc'"),
        ("concat('a', 1, [Nope], true)", "'a1true'"),
        ("text(3)", "'3'"),
        ("text([Host])", "'W1'"),
        ("text([Nope])", "null"),
        ("num(' 12.5 ')", "12.5"),
        ("num('x')", "null"),
        ("num(true)", "1"),
        ("bool('No')", "false"),
        ("bool('maybe')", "null"),
        ("indexof('abcabc', 'c')", "2"),
        ("indexof('ab', 'z')", "-1"),
        ("indexof('日本語', '語')", "2"),
        ("split('a,b,,c', ',')", "['a', 'b', '', 'c']"),
        ("split('ab', '')", "['a', 'b']"),
        ("join(('a', 1, true))", "'a, 1, true'"),
        ("join(split('a b', ' '), '-')", "'a-b'"),
        ("repeat('ab', 3)", "'ababab'"),
        ("repeat('ab', 10000000)", "ERR~longer than 1 MiB"),
        ("padleft('7', 3, '0')", "'007'"),
        ("padright('7', 3)", "'7  '"),
        ("padleft('1234', 3, '0')", "'1234'"),
        ("same(' D-001 ', 'd-001')", "true"),
        ("same('3', 3.0)", "true"),
        ("format(2.5, 0)", "'3'"),
        ("format(3.14159, 2)", "'3.14'"),
        ("format(2, 3)", "'2.000'"),
        ("isguid([GlobalId])", "true"),
        ("isguid('nope')", "false"),
        ("isdate('2026-02-29')", "false"),
        ("isdate('2028-02-29')", "true"),
        ("isdate(today())", "true"),
        ("isdate('2024-02-29T25:99')", "false"),
        ("isdate('2024-02-29T23:59:60.5Z')", "true"),
        ("isdate('2024-02-29 24:00')", "true"),
        ("isdate('2024-02-29T24:01')", "false"),
        ("rank('EI60', 'EI30, EI60, EI90')", "2"),
        ("rank('ei90', ('EI30', 'EI90'))", "2"),
        ("rank('EI45', 'EI30,EI60')", "null"),
        ("typeof([Tag])", "'text'"),
        ("typeof([OverallWidth])", "'number'"),
        ("typeof([Host])", "'element'"),
        ("typeof([Materials])", "'list'"),
        ("isnumber('12')", "true"),
        ("isnumber('1,2')", "false"),
        ("isinteger(3.0)", "true"),
        ("isinteger(true)", "false"),
        ("istext([Tag])", "true"),
        ("isbool('Yes')", "true"),
        ("isbool('')", "false"),
    ]);
}

#[test]
fn regex() {
    table(&[
        (r"[Tag] =~ '^D-\d{3}$'", "true"),
        (r"[Tag] !~ '^D-\d{3}$'", "false"),
        (r"[Nope] =~ 'x'", "null"),
        (r"matches([Tag], '^d', 'i')", "true"),
        (r"matches([Tag], '^d')", "false"),
        (r"Regex([Tag], '^d')", "true"),
        (r"IsMatch([Tag], '^d')", "true"),
        (r"matches('a\nb', '^b$', 'm')", "false"),
        (r"capture([Tag], '-(\d+)')", "'001'"),
        (r"capture([Tag], '(?P<n>\d+)', 'n')", "'001'"),
        (r"capture([Tag], 'D-(\d)(\d+)', 2)", "'01'"),
        (r"capture([Tag], '-(\d+)', 0)", "'-001'"),
        (r"capture([Tag], 'x(\d)')", "null"),
        (r"capture([Tag], '-(\d+)', 5)", "null"),
        (r"capture([Tag], 'd-(\d+)', 1, 'i')", "'001'"),
        (r"captures('A-12-b', '(\w)-(\d+)-(x)?')", "['A', '12', null]"),
        (r"captures('A', 'z(\d)')", "[]"),
        (r"regex_replace([Tag], '\d', '#')", "'D-###'"),
        (r"regex_replace('a1b22', '(\d+)', '<$1>')", "'a<1>b<22>'"),
        (r"regex_replace('AbA', 'a', '_', 'i')", "'_b_'"),
        (r"regex_split('a1b22c', '\d+')", "['a', 'b', 'c']"),
        (r"regex_count('a1b22c3', '\d+')", "3"),
        (r"regex_findall('W-1, W-22', 'W-\d+')", "['W-1', 'W-22']"),
        (r"regex_escape('a.b*')", r"'a\.b\*'"),
        (r"matches('a.b', regex_escape('a.b'))", "true"),
        (r"matches([Tag], [Name])", "false"),
        (r"matches('D1', [Name])", "true"),
        (r"matches('x', '(' & '')", "ERR~bad regular expression"),
        (r"matches('x', 'x', 'q' & '')", "ERR~unknown regex flag"),
        (r"'[NEU]x' =~ '^\[NEU\]'", "true"),
        (r"'it''s' =~ '''s$'", "true"),
        (r"'C:\dir' =~ '^C:\\dir$'", "true"),
    ]);
}

#[test]
fn math() {
    table(&[
        ("abs(-3)", "3"),
        ("round(5e15) - 5e15", "0"),
        ("round_down(1e16, 0) == 1e16", "true"),
        ("round(123456789012345.0, 2)", "123456789012345"),
        ("round(2.5)", "3"),
        ("round(-2.5)", "-3"),
        ("round(2.675, 2)", "2.68"),
        ("round(1234, -2)", "1200"),
        ("roundup(1.01)", "2"),
        ("rounddown(1.99)", "1"),
        ("floor(-1.5)", "-2"),
        ("ceiling(1.2)", "2"),
        ("trunc(-1.7)", "-1"),
        ("sqrt(16)", "4"),
        ("sqrt(-1)", "ERR~negative"),
        ("pow(2, 10)", "1024"),
        ("exp(0)", "1"),
        ("ln(1)", "0"),
        ("log(1000)", "3"),
        ("log(8, 2)", "3"),
        ("log(8, 1)", "ERR~base"),
        ("log(0)", "ERR~must be > 0"),
        ("log10(100)", "2"),
        ("round(sin(pi() / 2), 9)", "1"),
        ("round(cos(0), 9)", "1"),
        ("round(degrees(atan2(1, 1)), 9)", "45"),
        ("round(radians(180) - pi, 12)", "0"),
        ("asin(2)", "ERR~not a finite number"),
        ("min(3, 1, 2)", "1"),
        ("max((1, 5), 3, [Nope])", "5"),
        ("min([Nope])", "null"),
        ("max('a')", "ERR~not a number"),
        ("sign(-2)", "-1"),
        ("mod(-7, 3)", "2"),
        ("clamp(15, 0, 10)", "10"),
        ("clamp(1, 5, 0)", "ERR~low bound"),
        ("approx(1.004, 1, 0.005)", "true"),
        ("approx(1.006, 1, 0.005)", "false"),
        // on the bound, although 1.000002 - 1 rounds to just over 2e-6
        ("approx(1.000002, 1, 0.000002)", "true"),
        ("approx(-1000001.0000011, -1000000, 1.000001)", "false"),
        ("approx(-0.0000009000001, 0.0000001, 0.0000010000001)", "true"),
        ("approx(-0.0000009000002, 0.0000001, 0.0000010000001)", "false"),
        ("convert(1, 'm', 'mm')", "1000"),
        ("convert([OverallWidth], 'm')", "0.9"),
        ("convert(1, 'm', 'parsec')", "ERR~unknown unit"),
        ("unit('LENGTHUNIT')", "'mm'"),
        ("unit('area')", "'m²'"),
        ("unit('mass')", "null"),
    ]);
}

#[test]
fn lists_and_relations() {
    table(&[
        ("list(1, 2)", "[1, 2]"),
        ("count((1, 2, 3))", "3"),
        ("count((1, 2, 3), it > 1)", "2"),
        ("count([Nope])", "0"),
        ("count([Host])", "1"),
        ("any((1, 2), it > 1)", "true"),
        ("all((1, 2), it > 1)", "false"),
        ("none((1, 2), it > 5)", "true"),
        ("all(())", "true"),
        ("first((1, 2, 3), it > 1)", "2"),
        ("first(())", "null"),
        ("last((1, 2, 3))", "3"),
        ("at((1, 2, 3), 0)", "1"),
        ("at((1, 2, 3), -1)", "3"),
        ("at((1, 2, 3), 9)", "null"),
        ("filter((1, 2, 3), it != 2)", "[1, 3]"),
        ("map((1, 2), it * 10)", "[10, 20]"),
        ("sum((1, 2, 3))", "6"),
        ("sum((1, [Nope], 3))", "4"),
        ("avg((1, 2, 3, 4))", "2.5"),
        ("avg(())", "null"),
        ("sum(('a'))", "ERR~not a number"),
        ("distinct(('a', 'A ', 'b', 2, '2'))", "['a', 'b', 2]"),
        ("sort((3, 1, 2))", "[1, 2, 3]"),
        ("sort(('b', 'a'))", "['a', 'b']"),
        ("it", "ERR~item inside"),
        ("outer", "ERR~list function"),
        ("[Materials]", "[]"),
        ("[Host].[Materials]", "['Concrete', 'Insulation']"),
        ("map([Host].[Materials], [Pset_MaterialCommon.MassDensity])", "[2400, null]"),
        ("map([Host].[Materials], [Name])", "['Concrete', 'Insulation']"),
        ("minby([Host].[Materials], len([Name]))", "'Concrete'"),
        ("maxby([Host].[Materials], len([Name]))", "'Insulation'"),
        ("sum([Host].[Materials], len([Name]))", "18"),
        ("count([Host].[Materials], outer == 'D1')", "2"),
        ("count(('a', [Nope], 'b'))", "2"),
        ("first(([Nope], 'a'))", "'a'"),
        ("[Host].[Name] & '/' & [Name]", "'W1/D1'"),
        ("[Host].[Host]", "null"),
        ("[Storey].[Elevation]", "0"),
        ("[Storey].[Name]", "'Level 1'"),
        ("[Type].[Name]", "'Single'"),
        ("[Type].[Type].[Name]", "null"),
        ("first(('a')).[X]", "ERR~text, not an element"),
        ("count(elements('IfcWall'))", "3"),
        ("count(elements('ifcw*'))", "3"),
        ("count(elements('IfcDoor'), [OverallWidth] >= 900)", "3"),
        ("map(elements('IfcDoor', [Tag] == outer.[Tag]), [Name])", "['D1', 'D3']"),
        ("count(elements('IfcNothing'))", "0"),
    ]);
}

#[test]
fn element_fields_and_attributes() {
    table(&[
        ("[Name]", "'D1'"),
        ("[name]", "'D1'"),
        ("[Class]", "'IFCDOOR'"),
        ("[Id]", "30"),
        ("[Tag]", "'D-001'"),
        ("[GlobalId] == [Guid]", "true"),
        ("[Description]", "null"),
        ("[Type_Name]", "'Single'"),
        ("[#8]", "2100"),
        ("[#7]", "'D-001'"),
        ("[#99]", "null"),
        ("attr(9)", "900"),
        ("attr(2, [Host])", "'W1'"),
        ("attr(-1)", "ERR~start at 0"),
        ("[OverallHeight]", "2100"),
        ("[Pset_DoorCommon.FireRating]", "'EI30'"),
        ("[Pset_DoorCommon].[FireRating]", "'EI30'"),
        ("[FireRating]", "'EI30'"),
        ("[Mark]", "'M1'"),
        ("[Identity Data.Type Mark]", "'DT-1'"),
        ("is_a('IfcDoor')", "true"),
        ("is_a('IfcWall, IfcDoor*')", "true"),
        ("is_a([Host], 'IfcDoor')", "false"),
        ("has_pset('Pset_DoorCommon')", "true"),
        ("has_pset('pset_door*')", "true"),
        ("has_pset('Pset_WallCommon')", "false"),
        ("has_pset('Pset_WallCommon', [Host])", "true"),
        ("psets()", "['Identity Data', 'Pset_DoorCommon', 'Dims.v2']"),
        ("schema()", "'IFC4'"),
        ("location('z')", "null"),
        ("location('w')", "ERR~axis"),
        // attributes by name, from the schema; the predefined type from the type object
        ("attr('Tag')", "'D-001'"),
        ("attr('OverallWidth')", "900"),
        ("attr('Mark')", "null"),
        ("attr('OperationType', [Type])", "'SINGLE_SWING_LEFT'"),
        ("attr('CompositionType', [Storey])", "'ELEMENT'"),
        ("[PredefinedType]", "'DOOR'"),
        // an attribute that points at another entity, then its field
        ("[Classification].[Source].[Name]", "'Uniclass'"),
        ("[Type].[Classification].[Source].[Name]", "'Uniclass'"),
        // several type globs; a glob leaves type objects out unless it names them
        ("count(elements('IfcDoor, IfcWall'))", "7"),
        ("count(elements('IfcDoor*'))", "4"),
        ("count(elements('IfcDoorType'))", "1"),
        ("count(elements('IfcDoor*Type'))", "1"),
        // whole numbers are equal only when they are the same
        ("1000000000 == 1000000001", "false"),
        ("'1234567890123' == 1234567890124", "false"),
        ("0.1 + 0.2 == 0.3", "true"),
    ]);
}

/// Whole numbers above 2^53, which a real rounds: `9007199254740993` is one.
#[test]
fn long_integers_keep_their_digits() {
    let data = common::DATA.replace("IFCLABEL('EI60')", "IFCINTEGER(9007199254740993)").replace("IFCLABEL('')", "IFCINTEGER(9007199254740992)");
    let m = Model::from_bytes(common::step(&data).into_bytes()).unwrap();
    let on = |wall: &str, f: &str| show(&evaluate(&m, &Formula::compile(f).unwrap(), &["IfcWall".into()], &[Filter::parse(wall).unwrap()], 1)[0].value);
    for (formula, wall_1, wall_2) in [
        ("[Pset_WallCommon].[FireRating] == 9007199254740993", "true", "false"),
        ("[Pset_WallCommon].[FireRating] > 9007199254740992", "true", "false"),
        ("[Pset_WallCommon].[FireRating] < 9007199254740993", "false", "true"),
        ("[Pset_WallCommon].[FireRating] > 5", "true", "true"),
        ("is_number([Pset_WallCommon].[FireRating])", "true", "true"),
        ("'no ' & [Pset_WallCommon].[FireRating]", "'no 9007199254740993'", "'no 9007199254740992'"),
        ("9007199254740993 == 9007199254740992", "false", "false"),
        // text is still compared as text
        ("'09007199254740993' == '9007199254740993'", "false", "false"),
    ] {
        assert_eq!((on("name=W1", formula).as_str(), on("name=W2", formula).as_str()), (wall_1, wall_2), "{formula}");
    }
}

#[test]
fn every_listed_function_compiles() {
    // each name is a known function: a call with the right number of
    // arguments compiles (we only check that the name resolves)
    for name in function_names() {
        let err = Formula::compile(&format!("{name}()")).err().map(|e| e.message).unwrap_or_default();
        assert!(!err.contains("unknown function"), "{name}: {err}");
    }
}

#[test]
fn function_names_are_readable_and_unique() {
    let names = function_names();
    for n in ["regex_replace", "is_unique", "count_of", "has_pset", "IsNullOrEmpty", "Regex", "len"] {
        assert!(names.contains(&n), "{n}");
    }
    // every listed spelling compiles back to a function, and no two entries collide
    let mut norm: Vec<String> = names.iter().map(|n| n.to_lowercase().replace('_', "")).collect();
    norm.sort();
    let before = norm.len();
    norm.dedup();
    assert_eq!(before, norm.len(), "two functions share a name");
    assert!(names.iter().all(|n| !n.contains("regexreplace")));
}
