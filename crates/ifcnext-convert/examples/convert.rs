//! Convert an IFC file: `cargo run -p ifcnext-convert --example convert -- house.ifc house.sqlite`.
//! The format comes from the output's extension (`.csv`, `.xlsx`, `.parquet`, `.glb`, ...).

use ifcnext::Model;
use ifcnext_convert::{convert_file, Options};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: convert INPUT.ifc OUTPUT.{{csv,json,xlsx,sqlite,parquet,duckdb,xer,obj,stl,glb,gltf,usda}}");
        std::process::exit(2);
    };
    let m = Model::open(input)?;
    let o = Options { overwrite: true, source: Some(input.clone()), ..Options::default() };
    let r = convert_file(&m, output.as_ref(), &o)?;
    for t in &r.tables {
        println!("{}: {} rows, {} columns", t.name, t.rows, t.columns);
    }
    if let Some(g) = &r.geometry {
        println!("{} products, {} triangles, {} failed", g.products, g.triangles, g.failed.len());
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    println!("{} bytes in {:?} ({:.2}s)", r.bytes, r.files, r.seconds);
    Ok(())
}
