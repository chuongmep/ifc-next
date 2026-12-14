//! Random formulas never panic: they compile or report a syntax error, and
//! what compiles evaluates to a value or an error on every element.

mod common;

use ifcnext_validate::{evaluate, function_names, Formula, RuleSet};

/// xorshift: the same formulas on every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[(self.next() % xs.len() as u64) as usize]
    }
}

const ATOMS: &[&str] = &[
    "1", "0", "-2.5", "1e300", "'D-001'", "''", "'(?i)d'", "'['", "true", "null", "[Tag]", "[Name]", "[OverallWidth]", "[Nope]",
    "[Host]", "[Materials]", "[Type]", "[Storey].[Elevation]", "[Pset_DoorCommon.FireRating]", "[Identity Data].[Mark]", "it",
    "outer", "pi", "(1, 'a', null)", "()", "[#8]", "[Host].[Materials]",
];
const OPS: &[&str] = &[
    "+", "-", "*", "/", "%", "^", "&", "==", "!=", "<", ">=", "=~", "!~", "and", "or", "xor", "implies", "in", "not in",
];

fn expr(r: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return r.pick(ATOMS).to_string();
    }
    match r.next() % 7 {
        0 | 1 => format!("{} {} {}", expr(r, depth - 1), r.pick(OPS), expr(r, depth - 1)),
        2 => format!("not ({})", expr(r, depth - 1)),
        3 => format!("{} between {} and {}", expr(r, depth - 1), expr(r, 0), expr(r, 0)),
        4 => format!("({}) is {}", expr(r, depth - 1), r.pick(&["null", "not null", "empty", "not empty"])),
        _ => {
            let names = function_names();
            let f = names[(r.next() % names.len() as u64) as usize];
            let n = r.next() % 4;
            let args: Vec<String> = (0..n).map(|_| expr(r, depth - 1)).collect();
            format!("{f}({})", args.join(", "))
        }
    }
}

#[test]
fn random_formulas_do_not_panic() {
    let m = common::model();
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let types = ["IfcDoor".to_string(), "IfcWall".to_string(), "IfcDuctSegment".to_string()];
    let (mut compiled, mut values) = (0, 0);
    for _ in 0..3000 {
        let depth = 1 + (r.next() % 3) as u32;
        let src = expr(&mut r, depth);
        let Ok(f) = Formula::compile(&src) else { continue };
        compiled += 1;
        if f.has_aggregates() {
            // aggregates need a rule: run it as one
            let set = RuleSet::from_json(&serde_json::json!([{ "types": "IfcDoor", "check": src }])).unwrap();
            let _ = ifcnext_validate::validate(&m, &set, &Default::default());
            continue;
        }
        for e in evaluate(&m, &f, &types, &[], 100) {
            values += e.value.is_ok() as usize;
        }
    }
    assert!(compiled > 500, "only {compiled} formulas compiled");
    assert!(values > 500, "only {values} values");
}

#[test]
fn random_bytes_do_not_panic() {
    let mut r = Rng(12345);
    let alphabet: Vec<char> = "[]().,;'\"\\ =!<>~&|^%*/+-#{}az09_ \n\tINIFnotandorüé日".chars().collect();
    for _ in 0..20000 {
        let n = (r.next() % 40) as usize;
        let s: String = (0..n).map(|_| alphabet[(r.next() % alphabet.len() as u64) as usize]).collect();
        let _ = Formula::compile(&s);
        let _ = RuleSet::parse(&s);
    }
}
