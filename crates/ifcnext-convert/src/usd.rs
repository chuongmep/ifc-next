//! Universal Scene Description, text (`.usda`).
//!
//! The stage has one root, `/Model` (the default prim); each product is an
//! `Xform` named `<CLASS>_<id>` (`IFCWALL_123`) holding one `Mesh` per colour,
//! with `primvars:displayColor` / `displayOpacity`. The product's GlobalId,
//! class, name and STEP id are custom attributes (`ifc:globalId`, `ifc:class`,
//! `ifc:name`, `ifc:id`). Units are metres (`metersPerUnit = 1`), Z-up unless
//! Y-up was asked for.

use ifcnext::export::{color_of, ExportOptions};
use ifcnext::geom::Shape;
use ifcnext::mesh::Mesh;
use std::io::{self, Write};

pub(crate) struct UsdWriter<W: Write> {
    out: W,
    o: ExportOptions,
}

/// A USD string literal.
fn usd_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A prim name: letters, digits and `_`, not starting with a digit.
fn prim_name(s: &str) -> String {
    let mut n: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if n.is_empty() || n.as_bytes()[0].is_ascii_digit() {
        n.insert(0, '_');
    }
    n
}

impl<W: Write> UsdWriter<W> {
    pub fn new(mut out: W, o: &ExportOptions, y_up: bool) -> io::Result<UsdWriter<W>> {
        writeln!(out, "#usda 1.0")?;
        writeln!(out, "(")?;
        writeln!(out, "    defaultPrim = \"Model\"")?;
        writeln!(out, "    doc = {}", usd_str(&format!("ifcnext-convert {}", env!("CARGO_PKG_VERSION"))))?;
        writeln!(out, "    metersPerUnit = 1")?;
        writeln!(out, "    upAxis = \"{}\"", if y_up { "Y" } else { "Z" })?;
        writeln!(out, ")")?;
        writeln!(out)?;
        writeln!(out, "def Xform \"Model\" (\n    kind = \"assembly\"\n)\n{{")?;
        Ok(UsdWriter { out, o: o.clone() })
    }

    /// One product: an Xform with a Mesh per colour, in world coordinates.
    pub fn add(&mut self, s: &Shape) -> io::Result<()> {
        let tf = self.o.world(s);
        // parts merged by colour (to 8 bits per channel, like the OBJ and glTF writers)
        let mut groups: Vec<([u8; 4], [f32; 4], Mesh)> = Vec::new();
        for p in &s.parts {
            let c = color_of(p.color, &s.ty);
            let k = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
            let m = p.resolved().into_owned().transformed(&tf);
            match groups.iter_mut().find(|g| g.0 == k) {
                Some(g) => g.2.append(&m),
                None => groups.push((k, c, m)),
            }
        }
        groups.retain(|g| !g.2.tri.is_empty());
        if groups.is_empty() {
            return Ok(());
        }
        let w = &mut self.out;
        writeln!(w, "    def Xform {}\n    {{", usd_str(&prim_name(&format!("{}_{}", s.ty, s.id))))?;
        writeln!(w, "        custom string ifc:globalId = {}", usd_str(&s.guid))?;
        writeln!(w, "        custom string ifc:class = {}", usd_str(&s.ty))?;
        writeln!(w, "        custom string ifc:name = {}", usd_str(&s.name))?;
        writeln!(w, "        custom int64 ifc:id = {}", s.id)?;
        for (i, (_, c, m)) in groups.iter().enumerate() {
            let (lo, hi) = m.bbox().map(|(a, b)| (a.to_f32(), b.to_f32())).unwrap_or(([0.0; 3], [0.0; 3]));
            writeln!(w, "\n        def Mesh \"part{i}\"\n        {{")?;
            writeln!(w, "            float3[] extent = [({}, {}, {}), ({}, {}, {})]", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])?;
            write!(w, "            int[] faceVertexCounts = [")?;
            for k in 0..m.tri.len() {
                w.write_all(if k == 0 { b"3" } else { b", 3" })?;
            }
            writeln!(w, "]")?;
            write!(w, "            int[] faceVertexIndices = [")?;
            for (k, t) in m.tri.iter().enumerate() {
                if k > 0 {
                    w.write_all(b", ")?;
                }
                write!(w, "{}, {}, {}", t[0], t[1], t[2])?;
            }
            writeln!(w, "]")?;
            write!(w, "            point3f[] points = [")?;
            for (k, p) in m.pos.iter().enumerate() {
                let f = p.to_f32();
                if k > 0 {
                    w.write_all(b", ")?;
                }
                write!(w, "({}, {}, {})", f[0], f[1], f[2])?;
            }
            writeln!(w, "]")?;
            writeln!(w, "            color3f[] primvars:displayColor = [({}, {}, {})] (\n                interpolation = \"constant\"\n            )", c[0], c[1], c[2])?;
            writeln!(w, "            float[] primvars:displayOpacity = [{}] (\n                interpolation = \"constant\"\n            )", c[3])?;
            writeln!(w, "            uniform bool doubleSided = 1")?;
            writeln!(w, "            uniform token orientation = \"rightHanded\"")?;
            writeln!(w, "            uniform token subdivisionScheme = \"none\"")?;
            writeln!(w, "        }}")?;
        }
        writeln!(w, "    }}")?;
        Ok(())
    }

    /// Close the root prim; the stream.
    pub fn finish(mut self) -> io::Result<W> {
        writeln!(self.out, "}}")?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_and_strings() {
        assert_eq!(super::prim_name("IFCWALL_12"), "IFCWALL_12");
        assert_eq!(super::prim_name("3d-part"), "_3d_part");
        assert_eq!(super::usd_str("a\"b\\c\nd"), r#""a\"b\\c\nd""#);
    }
}
