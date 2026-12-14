//! `cargo run --release -p ifcnext-validate --example validate -- model.ifc rules.json [checks.csv handover.ids ...]`
//!
//! Runs rule sets on a model and prints the report and the time taken.

use ifcnext::Model;
use ifcnext_validate::{validate, Options, RuleSet};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, rules @ ..] = args.as_slice() else {
        eprintln!("usage: validate MODEL.ifc RULES [RULES ...] (JSON, IDS, a CSV check table, or formulas)");
        std::process::exit(2);
    };
    let t = std::time::Instant::now();
    let m = Model::open(model).unwrap_or_else(|e| panic!("{model}: {e}"));
    println!("opened {model} ({} entities) in {:.0} ms", m.len(), t.elapsed().as_secs_f64() * 1e3);
    for r in rules {
        let text = std::fs::read_to_string(r).unwrap_or_else(|e| panic!("{r}: {e}"));
        let set = RuleSet::parse(&text).unwrap_or_else(|e| panic!("{r}:\n{e}"));
        let report = validate(&m, &set, &Options { max_failures: Some(3), ..Options::default() });
        println!("\n== {} ({r})", set.name);
        print!("{}", report.to_text(3));
    }
}
