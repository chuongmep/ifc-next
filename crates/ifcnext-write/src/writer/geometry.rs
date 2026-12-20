//! Geometry items: meshes, profile extrusions, styles and body shapes.

use super::{Kind, Writer};
use crate::placement::norm;
use crate::{step, Error, Extrusion, Id, Mesh, Placement, Profile, Result, Rgba};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write;

impl<W: Write> Writer<W> {
    pub(super) fn point(&mut self, p: [f64; 3]) -> Result<Id> {
        self.write_entity(&format!("IFCCARTESIANPOINT({})", step::reals(&p)))
    }

    pub(super) fn direction(&mut self, d: [f64; 3]) -> Result<Id> {
        if d == [0.0, 0.0, 1.0] {
            return Ok(self.dir_z);
        }
        if d == [1.0, 0.0, 0.0] {
            return Ok(self.dir_x);
        }
        self.write_entity(&format!("IFCDIRECTION({})", step::reals(&d)))
    }

    /// `IfcAxis2Placement3D` (shared world placement when identity).
    pub(super) fn axis3(&mut self, p: &Placement) -> Result<Id> {
        let (x, z) = p.axes()?;
        if p.origin == [0.0; 3] && (z[2] - 1.0).abs() < 1e-12 && (x[0] - 1.0).abs() < 1e-12 {
            return Ok(self.origin_placement_3d);
        }
        let o = self.point(p.origin)?;
        let (zi, xi) = if (z[2] - 1.0).abs() < 1e-12 && (x[0] - 1.0).abs() < 1e-12 { (self.dir_z, self.dir_x) } else { (self.direction(z)?, self.direction(x)?) };
        self.write_entity(&format!("IFCAXIS2PLACEMENT3D(#{o},#{zi},#{xi})"))
    }

    pub(super) fn style(&mut self, c: Rgba) -> Result<Id> {
        let c = c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 });
        let key = c.map(f64::to_bits);
        if let Some(&s) = self.styles.get(&key) {
            return Ok(s);
        }
        let rgb = self.write_entity(&format!("IFCCOLOURRGB($,{},{},{})", step::real(c[0]), step::real(c[1]), step::real(c[2])))?;
        let rendering = self.write_entity(&format!("IFCSURFACESTYLERENDERING(#{rgb},{},$,$,$,$,$,$,.NOTDEFINED.)", step::real(1.0 - c[3])))?;
        let side = if c[3] < 1.0 { ".BOTH." } else { ".POSITIVE." };
        let ss = self.write_entity(&format!("IFCSURFACESTYLE($,{side},(#{rendering}))"))?;
        // IFC2X3 wraps styles in IfcPresentationStyleAssignment
        let s = if self.ifc4() { ss } else { self.write_entity(&format!("IFCPRESENTATIONSTYLEASSIGNMENT((#{ss}))"))? };
        self.styles.insert(key, s);
        Ok(s)
    }

    pub(super) fn style_item(&mut self, item: Id, c: Rgba) -> Result<()> {
        if self.styled.insert(item) {
            let s = self.style(c)?;
            self.write_entity(&format!("IFCSTYLEDITEM(#{item},(#{s}),$)"))?;
        }
        Ok(())
    }

    /// Check a mesh as [`Writer::add_mesh`] would, without writing anything.
    pub fn check_mesh(&self, m: &Mesh) -> Result<()> {
        if !m.positions.len().is_multiple_of(3) {
            bail!("mesh positions length {} is not a multiple of 3", m.positions.len());
        }
        if !m.indices.len().is_multiple_of(3) {
            bail!("mesh indices length {} is not a multiple of 3", m.indices.len());
        }
        let nv = m.positions.len() / 3;
        if let Some(bad) = m.indices.iter().find(|&&i| i as usize >= nv) {
            bail!("mesh index {bad} out of range ({nv} vertices)");
        }
        if let Some(i) = m.positions.iter().position(|v| !v.is_finite()) {
            bail!("mesh vertex {} is not finite", i / 3);
        }
        if !m.indices.chunks_exact(3).any(is_proper) {
            bail!("mesh has no triangles");
        }
        Ok(())
    }

    /// Check an extrusion as [`Writer::add_extrusion`] would, without
    /// writing anything: a refused extrusion leaves no partial profile.
    pub fn check_extrusion(&self, x: &Extrusion) -> Result<()> {
        if !(x.depth > 0.0 && x.depth.is_finite()) {
            bail!("extrusion depth must be positive");
        }
        let poly = |pts: &[[f64; 2]]| -> Result<()> {
            if pts.len() < 3 {
                bail!("a profile polygon needs at least 3 points");
            }
            if pts.iter().flatten().any(|v| !v.is_finite()) {
                bail!("profile point is not finite");
            }
            Ok(())
        };
        match &x.profile {
            Profile::Rectangle { x: a, y: b } => {
                if !(*a > 0.0 && *b > 0.0 && a.is_finite() && b.is_finite()) {
                    bail!("rectangle profile sizes must be positive");
                }
            }
            Profile::Circle { radius } => {
                if !(*radius > 0.0 && radius.is_finite()) {
                    bail!("circle profile radius must be positive");
                }
            }
            Profile::Polygon { outer, holes } => {
                poly(outer)?;
                for h in holes {
                    poly(h)?;
                }
            }
        }
        x.position.axes()?;
        norm(x.direction).ok_or_else(|| Error("extrusion direction is zero".into()))?;
        Ok(())
    }

    /// Add a triangle mesh; returns the geometry item to pass in
    /// [`ElementDef::items`]. An item may be shared by several elements.
    pub fn add_mesh(&mut self, m: &Mesh) -> Result<Id> {
        self.check_mesh(m)?;
        let mesh = UsedMesh::new(m);
        if mesh.triangles.len() < m.indices.len() / 3 {
            self.warn("degenerate triangles (repeated vertex) were dropped".into());
        }
        let closed = is_closed(&mesh.triangles);
        let (id, kind) = if self.ifc4() { (self.write_face_set(&mesh, closed)?, Kind::Tessellation) } else { self.write_faces(&mesh, closed)? };
        self.items.insert(id, kind);
        self.summary.items += 1;
        self.summary.triangles += mesh.triangles.len() as u64;
        if let Some(c) = m.color {
            self.style_item(id, c)?;
        }
        Ok(id)
    }

    /// `mesh` as an `IfcTriangulatedFaceSet` (IFC4).
    fn write_face_set(&mut self, mesh: &UsedMesh, closed: bool) -> Result<Id> {
        let mut s = String::with_capacity(mesh.vertices.len() * 40 + 32);
        s.push_str("IFCCARTESIANPOINTLIST3D((");
        for (k, p) in mesh.points().enumerate() {
            if k > 0 {
                s.push(',');
            }
            s.push_str(&step::reals(&p));
        }
        s.push_str("))");
        let points = self.write_entity(&s)?;
        let mut s = String::with_capacity(mesh.triangles.len() * 20 + 64);
        let _ = write!(s, "IFCTRIANGULATEDFACESET(#{points},$,{},(", if closed { ".T." } else { ".F." });
        for (k, t) in mesh.triangles.iter().enumerate() {
            if k > 0 {
                s.push(',');
            }
            let _ = write!(s, "({},{},{})", t[0] + 1, t[1] + 1, t[2] + 1);
        }
        s.push_str("),$)");
        self.write_entity(&s)
    }

    /// `mesh` face by face (IFC2X3): a brep when `closed`, else a surface model.
    fn write_faces(&mut self, mesh: &UsedMesh, closed: bool) -> Result<(Id, Kind)> {
        let mut points = Vec::with_capacity(mesh.vertices.len());
        for p in mesh.points() {
            points.push(self.point(p)?);
        }
        let mut faces = Vec::with_capacity(mesh.triangles.len());
        for t in &mesh.triangles {
            let [a, b, c] = t.map(|i| points[i as usize]);
            let polygon = self.write_entity(&format!("IFCPOLYLOOP((#{a},#{b},#{c}))"))?;
            let bound = self.write_entity(&format!("IFCFACEOUTERBOUND(#{polygon},.T.)"))?;
            faces.push(self.write_entity(&format!("IFCFACE((#{bound}))"))?);
        }
        if closed {
            let shell = self.write_entity(&format!("IFCCLOSEDSHELL({})", step::refs(&faces)))?;
            Ok((self.write_entity(&format!("IFCFACETEDBREP(#{shell})"))?, Kind::Brep))
        } else {
            let shell = self.write_entity(&format!("IFCOPENSHELL({})", step::refs(&faces)))?;
            Ok((self.write_entity(&format!("IFCSHELLBASEDSURFACEMODEL((#{shell}))"))?, Kind::Surface))
        }
    }

    fn polyline(&mut self, pts: &[[f64; 2]]) -> Result<Id> {
        if pts.len() < 3 {
            bail!("a profile polygon needs at least 3 points");
        }
        if pts.iter().flatten().any(|v| !v.is_finite()) {
            bail!("profile point is not finite");
        }
        let mut ids = Vec::with_capacity(pts.len() + 1);
        for p in pts {
            ids.push(self.write_entity(&format!("IFCCARTESIANPOINT({})", step::reals(p)))?);
        }
        ids.push(ids[0]);
        self.write_entity(&format!("IFCPOLYLINE({})", step::refs(&ids)))
    }

    /// Add a profile extrusion; returns the geometry item.
    pub fn add_extrusion(&mut self, x: &Extrusion) -> Result<Id> {
        self.check_extrusion(x)?;
        let profile = match &x.profile {
            Profile::Rectangle { x: a, y: b } => {
                if !(*a > 0.0 && *b > 0.0 && a.is_finite() && b.is_finite()) {
                    bail!("rectangle profile sizes must be positive");
                }
                self.write_entity(&format!("IFCRECTANGLEPROFILEDEF(.AREA.,$,#{},{},{})", self.origin_placement_2d, step::real(*a), step::real(*b)))?
            }
            Profile::Circle { radius } => {
                if !(*radius > 0.0 && radius.is_finite()) {
                    bail!("circle profile radius must be positive");
                }
                self.write_entity(&format!("IFCCIRCLEPROFILEDEF(.AREA.,$,#{},{})", self.origin_placement_2d, step::real(*radius)))?
            }
            Profile::Polygon { outer, holes } => {
                let o = self.polyline(outer)?;
                if holes.is_empty() {
                    self.write_entity(&format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{o})"))?
                } else {
                    let mut hs = vec![];
                    for h in holes {
                        hs.push(self.polyline(h)?);
                    }
                    self.write_entity(&format!("IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#{o},{})", step::refs(&hs)))?
                }
            }
        };
        let pos = self.axis3(&x.position)?;
        let d = norm(x.direction).ok_or_else(|| Error("extrusion direction is zero".into()))?;
        let d = self.direction(d)?;
        let id = self.write_entity(&format!("IFCEXTRUDEDAREASOLID(#{profile},#{pos},#{d},{})", step::real(x.depth)))?;
        self.items.insert(id, Kind::Swept);
        self.summary.items += 1;
        if let Some(c) = x.color {
            self.style_item(id, c)?;
        }
        Ok(id)
    }

    pub(super) fn item_kinds(&self, items: &[Id]) -> Result<Vec<Kind>> {
        items
            .iter()
            .map(|i| self.items.get(i).copied().ok_or_else(|| Error(format!("#{i} is not a geometry item added to this writer"))))
            .collect()
    }

    /// `IfcProductDefinitionShape` with one 'Body' representation (or `$`).
    pub(super) fn body_shape(&mut self, items: &[Id]) -> Result<String> {
        let kinds = self.item_kinds(items)?;
        if items.is_empty() {
            return Ok("$".to_string());
        }
        let rt = match (kinds.iter().all(|k| *k == kinds[0]), kinds[0]) {
            (true, Kind::Tessellation) => "Tessellation",
            (true, Kind::Brep) => "Brep",
            (true, Kind::Surface) => "SurfaceModel",
            (true, Kind::Swept) => "SweptSolid",
            (false, _) if kinds.iter().all(|k| matches!(k, Kind::Brep | Kind::Swept)) => "SolidModel",
            (false, _) if !kinds.contains(&Kind::Tessellation) => "SurfaceModel",
            _ => "Tessellation",
        };
        let rep = self.write_entity(&format!("IFCSHAPEREPRESENTATION(#{},'Body','{rt}',{})", self.body_context, step::refs(items)))?;
        Ok(format!("#{}", self.write_entity(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))?))
    }
}

/// Whether a triangle has three different vertices.
fn is_proper(t: &[u32]) -> bool {
    t[0] != t[1] && t[1] != t[2] && t[0] != t[2]
}

/// A mesh without its degenerate triangles and the vertices no triangle
/// uses: the vertices are numbered in the order the triangles use them.
struct UsedMesh<'a> {
    positions: &'a [f64],
    /// The vertex of `positions` each vertex was.
    vertices: Vec<u32>,
    triangles: Vec<[u32; 3]>,
}

impl<'a> UsedMesh<'a> {
    fn new(m: &Mesh<'a>) -> UsedMesh<'a> {
        let mut new_index = vec![u32::MAX; m.positions.len() / 3];
        let mut vertices: Vec<u32> = Vec::new();
        let mut renumber = |i: u32| {
            let new = &mut new_index[i as usize];
            if *new == u32::MAX {
                *new = vertices.len() as u32;
                vertices.push(i);
            }
            *new
        };
        let triangles = m.indices.chunks_exact(3).filter(|t| is_proper(t)).map(|t| [renumber(t[0]), renumber(t[1]), renumber(t[2])]).collect();
        UsedMesh { positions: m.positions, vertices, triangles }
    }

    fn points(&self) -> impl Iterator<Item = [f64; 3]> + '_ {
        self.vertices.iter().map(|&i| {
            let at = i as usize * 3;
            [self.positions[at], self.positions[at + 1], self.positions[at + 2]]
        })
    }
}

/// Every directed edge has its twin: the triangles bound a closed volume.
fn is_closed(tris: &[[u32; 3]]) -> bool {
    let mut edges: HashMap<(u32, u32), i32> = HashMap::with_capacity(tris.len() * 3);
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (k, d) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            *edges.entry(k).or_insert(0) += d;
        }
    }
    // each undirected edge must be used once in each direction
    let mut uses: HashMap<(u32, u32), u32> = HashMap::with_capacity(edges.len());
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    edges.values().all(|&d| d == 0) && uses.values().all(|&n| n == 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::testing::{cube, opts, write};
    use crate::{ElementDef, LengthUnit, Options, Schema, TypeDef};

    #[test]
    fn closed_detection() {
        let (_, i) = cube();
        let t: Vec<[u32; 3]> = i.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        assert!(is_closed(&t));
        assert!(!is_closed(&t[1..]));
    }

    #[test]
    fn ifc2x3_uses_breps_and_style_assignments() {
        let s = write(Schema::Ifc2x3, |w| {
            let (p, i) = cube();
            let closed = w.add_mesh(&Mesh { positions: &p, indices: &i, color: Some([1.0, 0.0, 0.0, 1.0]) }).unwrap();
            let open = w.add_mesh(&Mesh { positions: &p, indices: &i[..6], color: None }).unwrap();
            w.add_element(&ElementDef { class: "IfcDoor".into(), items: vec![closed], overall_height: Some(2.1), ..Default::default() }).unwrap();
            w.add_element(&ElementDef { class: "IfcWall".into(), items: vec![open], ..Default::default() }).unwrap();
            w.add_type(&TypeDef { class: "IfcDoor".into(), ..Default::default() }).unwrap();
            w.add_element(&ElementDef { class: "IfcQuantumThing".into(), ..Default::default() }).unwrap();
        });
        assert!(s.contains("FILE_SCHEMA(('IFC2X3'));"));
        assert!(s.contains("IFCFACETEDBREP(#"));
        assert!(s.contains("IFCSHELLBASEDSURFACEMODEL((#"));
        assert!(s.contains("IFCPRESENTATIONSTYLEASSIGNMENT((#"));
        assert!(s.contains(",2.1,$);"), "door height/width");
        assert!(s.contains("IFCDOORSTYLE("));
        assert!(s.contains("'IfcQuantumThing',#"), "unknown class kept in ObjectType");
        assert!(!s.contains("IFCTRIANGULATEDFACESET"));
        assert!(s.contains("IFCMATERIAL") || !s.contains("IFCMATERIAL("));
    }

    #[test]
    fn extrusions_and_units() {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, Options { length_unit: LengthUnit::Foot, ..opts(Schema::Ifc4) }).unwrap();
        let a = w.add_extrusion(&Extrusion::rectangle(4.0, 0.5, 10.0)).unwrap();
        let b = w.add_extrusion(&Extrusion { profile: Profile::Circle { radius: 0.5 }, position: Placement::default(), direction: [0.0, 0.0, 2.0], depth: 3.0, color: None }).unwrap();
        let c = w
            .add_extrusion(&Extrusion {
                profile: Profile::Polygon { outer: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]], holes: vec![vec![[1.0, 0.5], [2.0, 0.5], [2.0, 1.0]]] },
                position: Placement::default(),
                direction: [0.0, 0.0, 1.0],
                depth: 1.0,
                color: Some([0.0, 1.0, 0.0, 0.5]),
            })
            .unwrap();
        w.add_element(&ElementDef { class: "column".into(), items: vec![a, b, c], ..Default::default() }).unwrap();
        assert!(w.add_extrusion(&Extrusion::rectangle(0.0, 1.0, 1.0)).is_err());
        assert!(w.add_element(&ElementDef { class: "IfcWall".into(), items: vec![999_999], ..Default::default() }).is_err());
        assert!(w.add_element(&ElementDef { class: "IfcWall".into(), storey: Some(1), ..Default::default() }).is_err());
        let sum = w.finish().unwrap();
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains("IFCCONVERSIONBASEDUNIT(#"));
        assert!(s.contains("'FOOT'"));
        assert!(s.contains("IFCRECTANGLEPROFILEDEF(.AREA.,$,#"));
        assert!(s.contains("IFCARBITRARYPROFILEDEFWITHVOIDS("));
        assert!(s.contains("'Body','SweptSolid'"));
        assert!(s.contains("IFCSURFACESTYLERENDERING(#") && s.contains(",0.5,$,$,$,$,$,$,.NOTDEFINED.)"));
        assert_eq!(sum.elements, 1);
        assert_eq!(sum.items, 3);
    }

    #[test]
    fn mesh_validation() {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, opts(Schema::Ifc4)).unwrap();
        assert!(w.add_mesh(&Mesh { positions: &[0.0; 4], indices: &[], color: None }).is_err());
        assert!(w.add_mesh(&Mesh { positions: &[0.0; 9], indices: &[0, 1, 5], color: None }).is_err());
        assert!(w.add_mesh(&Mesh { positions: &[0.0; 9], indices: &[0, 0, 1], color: None }).is_err());
        assert!(w.add_mesh(&Mesh { positions: &[0.0, 0.0, f64::NAN, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], indices: &[0, 1, 2], color: None }).is_err());
        // unused vertices are dropped and indices renumbered
        let id = w.add_mesh(&Mesh { positions: &[9.0, 9.0, 9.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], indices: &[1, 2, 3, 1, 1, 2], color: None }).unwrap();
        assert!(id > 0);
        let sum = w.finish().unwrap();
        assert_eq!(sum.warnings.len(), 1);
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains("IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)))"), "{s}");
        assert!(s.contains("IFCTRIANGULATEDFACESET(#") && s.contains(",$,.F.,((1,2,3)),$)"));
    }
}
