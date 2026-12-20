//! Generate a large synthetic IFC4 model for benchmarking:
//! `cargo run --release --example gen -- out.ifc 20000`
//! Each cell has a wall with two openings, a mapped column, a slab and a
//! triangulated furniture item.

use std::io::{BufWriter, Write};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "bench.ifc".into());
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(10_000);
    let mut w = BufWriter::new(std::fs::File::create(&path)?);
    writeln!(w, "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');\nFILE_NAME('bench.ifc','2026-01-01T00:00:00',(''),(''),'ifcnext gen','ifcnext gen','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;")?;
    writeln!(w, "#1=IFCPROJECT('0000000000000000000001',$,'Bench',$,$,$,$,(#20),#10);\n#10=IFCUNITASSIGNMENT((#11,#12));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);\n#21=IFCAXIS2PLACEMENT3D(#22,$,$);\n#22=IFCCARTESIANPOINT((0.,0.,0.));\n#23=IFCDIRECTION((0.,0.,1.));\n#24=IFCDIRECTION((0.,0.,-1.));\n#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);\n#30=IFCLOCALPLACEMENT($,#21);")?;
    // shared column type geometry (mapped)
    writeln!(w, "#40=IFCISHAPEPROFILEDEF(.AREA.,$,$,200.,300.,10.,20.,12.,$,$);\n#41=IFCEXTRUDEDAREASOLID(#40,#21,#23,3000.);\n#42=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#41));\n#43=IFCREPRESENTATIONMAP(#21,#42);\n#44=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);")?;
    let mut id = 100u64;
    let mut next = || {
        id += 1;
        id
    };
    let guid = |i: u64| format!("{:022}", i);
    for c in 0..n {
        let (x, y) = ((c % 100) as f64 * 6000.0, (c / 100) as f64 * 6000.0);
        // placement of the cell
        let (pt, ax, lp) = (next(), next(), next());
        writeln!(w, "#{pt}=IFCCARTESIANPOINT(({x:.1},{y:.1},0.));\n#{ax}=IFCAXIS2PLACEMENT3D(#{pt},$,$);\n#{lp}=IFCLOCALPLACEMENT(#30,#{ax});")?;
        // wall 5000 x 200 x 3000 with two openings
        let (p2, a2, prof, sol, rep, pds, wall) = (next(), next(), next(), next(), next(), next(), next());
        writeln!(w, "#{p2}=IFCCARTESIANPOINT((2500.,100.));\n#{a2}=IFCAXIS2PLACEMENT2D(#{p2},$);\n#{prof}=IFCRECTANGLEPROFILEDEF(.AREA.,$,#{a2},5000.,200.);\n#{sol}=IFCEXTRUDEDAREASOLID(#{prof},#21,#23,3000.);\n#{rep}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{sol}));\n#{pds}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}));\n#{wall}=IFCWALL('{}',$,'Wall {c}',$,$,#{lp},#{pds},$,.STANDARD.);", guid(wall))?;
        for k in 0..2 {
            let (op, oa, ol, oprof, osol, orep, opds, open, rel, oc, oc2) = (next(), next(), next(), next(), next(), next(), next(), next(), next(), next(), next());
            // the profile position must be its own entity: STEP has no inline instances
            writeln!(w, "#{op}=IFCCARTESIANPOINT(({}.,-100.,{}.));\n#{oa}=IFCAXIS2PLACEMENT3D(#{op},$,$);\n#{ol}=IFCLOCALPLACEMENT(#{lp},#{oa});\n#{oc}=IFCCARTESIANPOINT((450.,200.));\n#{oc2}=IFCAXIS2PLACEMENT2D(#{oc},$);\n#{oprof}=IFCRECTANGLEPROFILEDEF(.AREA.,$,#{oc2},900.,400.);", 800 + k * 2200, if k == 0 { 0 } else { 900 })?;
            writeln!(w, "#{osol}=IFCEXTRUDEDAREASOLID(#{oprof},#21,#23,{}.);\n#{orep}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{osol}));\n#{opds}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{orep}));\n#{open}=IFCOPENINGELEMENT('{}',$,$,$,$,#{ol},#{opds},$,.OPENING.);\n#{rel}=IFCRELVOIDSELEMENT('{}',$,$,$,#{wall},#{open});", if k == 0 { 2100 } else { 1200 }, guid(open), guid(rel))?;
        }
        // mapped column
        let (mi, mr, mp, col) = (next(), next(), next(), next());
        writeln!(w, "#{mi}=IFCMAPPEDITEM(#43,#44);\n#{mr}=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#{mi}));\n#{mp}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{mr}));\n#{col}=IFCCOLUMN('{}',$,'Column',$,$,#{lp},#{mp},$,.COLUMN.);", guid(col))?;
        // slab, extruded downward
        let (sp, ss, sr, sd, slab) = (next(), next(), next(), next(), next());
        writeln!(w, "#{sp}=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,6000.,6000.);\n#{ss}=IFCEXTRUDEDAREASOLID(#{sp},#21,#24,200.);\n#{sr}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{ss}));\n#{sd}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{sr}));\n#{slab}=IFCSLAB('{}',$,'Slab',$,$,#{lp},#{sd},$,.FLOOR.);", guid(slab))?;
        // tessellated furniture (octahedron-ish box)
        let (pl, tf, tr, td, fu) = (next(), next(), next(), next(), next());
        writeln!(w, "#{pl}=IFCCARTESIANPOINTLIST3D(((1000.,1000.,0.),(1800.,1000.,0.),(1800.,1600.,0.),(1000.,1600.,0.),(1000.,1000.,750.),(1800.,1000.,750.),(1800.,1600.,750.),(1000.,1600.,750.)));\n#{tf}=IFCTRIANGULATEDFACESET(#{pl},$,.T.,((1,4,3),(1,3,2),(5,6,7),(5,7,8),(1,2,6),(1,6,5),(4,8,7),(4,7,3),(1,5,8),(1,8,4),(2,3,7),(2,7,6)),$);\n#{tr}=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#{tf}));\n#{td}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{tr}));\n#{fu}=IFCFURNITURE('{}',$,'Table',$,$,#{lp},#{td},$,$);", guid(fu))?;
    }
    writeln!(w, "ENDSEC;\nEND-ISO-10303-21;")?;
    w.flush()?;
    eprintln!("wrote {path} with {n} cells ({} entities)", id - 100 + 20);
    Ok(())
}
