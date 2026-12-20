//! Rules that asked for gigabytes: the sizes here are small, and the peak of
//! the memory in use shows whether a limit is checked before or after.
//! One test function: the peak is of the whole program.

mod common;

use ifcnext::Model;
use ifcnext_validate::{evaluate, Formula, RuleSet, V};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator unchanged; only sizes are counted
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let in_use = IN_USE.fetch_add(layout.size(), SeqCst) + layout.size();
        PEAK.fetch_max(in_use, SeqCst);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), SeqCst);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: usize = 1 << 20;

/// What `work` gives, and the most memory it had in use beyond what was in use before.
fn peak_of<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let before = IN_USE.load(SeqCst);
    PEAK.store(before, SeqCst);
    let out = work();
    (out, PEAK.load(SeqCst).saturating_sub(before))
}

fn value(m: &Model, formula: &str) -> Result<V, String> {
    let f = Formula::compile(formula).unwrap_or_else(|e| panic!("{}", e.message));
    evaluate(m, &f, &["IfcDoor".into()], &[], 1).remove(0).value
}

/// A zip archive of stored files.
fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, text) in files {
        let sizes = [(text.len() as u32).to_le_bytes(), (text.len() as u32).to_le_bytes()].concat();
        let name_len = (name.len() as u16).to_le_bytes();
        directory.extend([b"PK\x01\x02", &[0; 16][..], &sizes, &name_len, &[0; 12], &(out.len() as u32).to_le_bytes(), name.as_bytes()].concat());
        out.extend([b"PK\x03\x04", &[0; 14][..], &sizes, &name_len, &[0; 2], name.as_bytes(), text.as_bytes()].concat());
    }
    let start = out.len() as u32;
    let count = (files.len() as u16).to_le_bytes();
    out.extend(&directory);
    out.extend([b"PK\x05\x06", &[0; 4][..], &count, &count, &(directory.len() as u32).to_le_bytes(), &start.to_le_bytes(), &[0; 2]].concat());
    out
}

fn workbook(rows: &str) -> Vec<u8> {
    zip(&[("xl/workbook.xml", r#"<workbook><sheets><sheet name="Rules"/></sheets></workbook>"#), ("xl/worksheets/sheet1.xml", &format!("<worksheet><sheetData>{rows}</sheetData></worksheet>"))])
}

#[test]
fn limits_are_checked_before_the_memory_is_used() {
    let m = common::model();

    // text: 80 to 100 MiB built, then refused
    for formula in [
        "replace(repeat('a', 5000), 'a', repeat('b', 20000))",
        "regex_replace(repeat('a', 5000), 'a', repeat('b', 20000))",
        "regex_replace(repeat('a', 20000), '(a+)', repeat('$1', 5000))",
        "join(split(repeat('a', 5000), ''), repeat('b', 20000))",
    ] {
        let (v, peak) = peak_of(|| value(&m, formula));
        assert!(v.as_ref().is_err_and(|e| e.contains("longer than 1 MiB")), "{formula}");
        assert!(peak < 16 * MIB, "{formula}: {} MiB", peak / MIB);
    }
    // each regex_escape doubles the backslashes
    let nested = "regex_escape(".repeat(22) + "'.'" + &")".repeat(22);
    let v = value(&m, &format!("len({nested})"));
    assert!(v.as_ref().is_err_and(|e| e.contains("longer than 1 MiB")), "{v:?}");

    // lists: the texts are shared, so refusing them by their size costs nothing here
    let long = "b".repeat(50_000);
    for formula in [format!("count(map(split(repeat('a', 4000), ''), '{long}'))"), format!("count(({}))", vec!["repeat('a', 1000000)"; 200].join(", "))] {
        let (v, peak) = peak_of(|| value(&m, &formula));
        assert!(v.as_ref().is_err_and(|e| e.contains("list larger than")), "{}: {v:?}", &formula[..40]);
        assert!(peak < 160 * MIB, "{} MiB", peak / MIB);
    }
    assert_eq!(value(&m, "count(split(repeat('a,', 100000), ','))"), Ok(V::Num(100_001.0)), "a long list is fine");

    // elements(): one list of ids per pattern, kept for the run
    let doors: String = (1..=3000).map(|i| format!("#{i}=IFCDOOR(@,$,'D{i}',$,$,$,$,$,$,$,$,$,$);\n")).collect();
    let many = Model::from_bytes(common::step(&doors).into_bytes()).unwrap();
    let f = Formula::compile("count(elements('IfcDoor,' & [Name]))").unwrap();
    let (values, peak) = peak_of(|| evaluate(&many, &f, &["IfcDoor".into()], &[], usize::MAX));
    assert!(values.iter().all(|v| v.value == Ok(V::Num(3000.0))));
    assert!(peak < 32 * MIB, "elements(): {} MiB", peak / MIB);

    // regular expressions computed per element: about 1 MiB each
    let f = Formula::compile(r"matches('x', '\w{20}' & [Name])").unwrap();
    let (values, peak) = peak_of(|| evaluate(&many, &f, &["IfcDoor".into()], &[], 120));
    assert!(values.iter().all(|v| v.value == Ok(V::Bool(false))));
    assert!(peak < 90 * MIB, "dynamic patterns: {} MiB", peak / MIB);

    // a workbook: 30 bytes of XML are a row of 1000 cells
    let (e, peak) = peak_of(|| RuleSet::parse_bytes(&workbook(&r#"<row><c r="ALK1"/></row>"#.repeat(6000))).unwrap_err().to_string());
    assert!(e.contains("more than") && e.contains("cells"), "{e}");
    assert!(peak < 130 * MIB, "workbook: {} MiB", peak / MIB);
    let cell = |column: &str, text: &str| format!(r#"<c r="{column}1" t="inlineStr"><is><t>{text}</t></is></c>"#);
    let row = |cells: [&str; 2]| format!("<row>{}{}</row>", cell("A", cells[0]), cell("B", cells[1]));
    let set = RuleSet::parse_bytes(&workbook(&(row(["Property", "Predicate"]) + &row(["Name", "exists"])))).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(set.rules.len(), 1, "a normal workbook is read");
}
