//! Geometry audit of a real file: `cargo run --release --example audit -- file.ifc`
//! Reports products with geometry that produced nothing, open meshes,
//! inverted solids, warnings and representation item types used.

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::Model;
use std::collections::BTreeMap;

fn main() {
    let path = std::env::args().nth(1).expect("file");
    let m = Model::open(&path).unwrap();
    let k = Kernel::new(&m, Settings { exclude: vec![], openings: std::env::var("NO_OPENINGS").is_err(), ..Settings::default() });
    let ids = k.products();
    let (shapes, errors) = k.shapes();
    println!("{path}\n  schema {}  unit {} m  products-with-shape {}  shapes {}  errors {}", m.schema(), k.length_unit, ids.len(), shapes.len(), errors.len());

    // items by type in body representations
    let mut items: BTreeMap<String, usize> = BTreeMap::new();
    for e in m.by_type("IFCSHAPEREPRESENTATION") {
        let a = e.args().unwrap();
        let ident = a[1].as_str().unwrap_or_default().to_string();
        if !matches!(ident.as_str(), "Body" | "Facetation" | "") {
            continue;
        }
        for it in a[3].as_refs() {
            *items.entry(m.type_of(it).unwrap_or("?").to_string()).or_default() += 1;
        }
    }
    println!("  body item types: {items:?}");

    let produced: std::collections::HashSet<u64> = shapes.iter().map(|s| s.id).collect();
    let mut empty: BTreeMap<String, usize> = BTreeMap::new();
    for id in &ids {
        if !produced.contains(id) && !errors.iter().any(|e| e.0 == *id) {
            *empty.entry(m.type_of(*id).unwrap().to_string()).or_default() += 1;
        }
    }
    println!("  products without body geometry (Axis/FootPrint only etc.): {empty:?}");

    let mut by_type: BTreeMap<String, (usize, usize, usize, usize)> = BTreeMap::new(); // n, open, negative, tris
    let mut warn: BTreeMap<String, usize> = BTreeMap::new();
    for s in &shapes {
        let mut w = s.world_mesh(k.length_unit);
        let vol = w.volume();
        w.weld(1e-5);
        let e = by_type.entry(s.ty.clone()).or_default();
        e.0 += 1;
        e.1 += s.parts.iter().any(|p| !p.mesh.is_closed()) as usize;
        e.2 += (vol < -1e-9) as usize;
        e.3 += s.triangle_count();
        for x in &s.warnings {
            let key: String = x.split(':').next_back().unwrap_or(x).trim().chars().take(70).collect();
            *warn.entry(key).or_default() += 1;
        }
    }
    println!("  {:<34} {:>6} {:>6} {:>6} {:>9}", "type", "n", "open", "neg", "tris");
    for (t, (n, o, ng, tr)) in &by_type {
        println!("  {t:<34} {n:>6} {o:>6} {ng:>6} {tr:>9}");
    }
    println!("  warnings: {warn:?}");
    for (id, e) in errors.iter().take(10) {
        println!("  error #{id}: {e}");
    }
    let (lo, hi) = shapes.iter().filter_map(|s| s.world_mesh(k.length_unit).bbox()).fold(
        (ifcnext_core::math::v3(f64::MAX, f64::MAX, f64::MAX), ifcnext_core::math::v3(f64::MIN, f64::MIN, f64::MIN)),
        |(l, h), (a, b)| (l.min(a), h.max(b)),
    );
    println!("  model bbox (m): {lo:.2?} .. {hi:.2?}");
    if let Ok(t) = std::env::var("SHOW") {
        for s in shapes.iter().filter(|s| s.ty == t) {
            let mut w = s.world_mesh(k.length_unit);
            let v = w.volume();
            w.weld(1e-5);
            if s.parts.iter().any(|p| !p.mesh.is_closed()) || v < 0.0 {
                let parts: Vec<(bool, f64)> = s.parts.iter().map(|p| { let mut q = p.mesh.clone(); q.weld(1e-5 / k.length_unit); (q.is_closed(), q.volume() * k.length_unit.powi(3)) }).collect();
                println!("    #{} {:?} vol {v:.4} parts(closed,vol) {parts:?}", s.id, s.name);
            }
        }
    }
}
