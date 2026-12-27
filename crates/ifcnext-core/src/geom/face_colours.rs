//! Colours per face of a face set (IfcIndexedColourMap) and per shell of a
//! surface model (a style on the shell), and the texture on its faces. A part keeps the
//! faces as the file has them beside its mesh, which is welded and cut like
//! any other. Whoever draws it looks up which face each triangle comes from.

use super::solid::ints;
use super::{zero_based, ArgsExt, Kernel, Part, Rgba, Shape, Texture};
use crate::math::{Transform, V3};
use crate::mesh::Mesh;
use crate::{FxMap, Value};
use std::borrow::Cow;
use std::sync::Arc;

/// Tests of a point against a face one part may take. Past this, what is left
/// of its triangles keeps the colour of the part.
const TESTS_MAX: usize = 50_000_000;

/// A place in a picture: 0 to 1 along its width, and down its height.
pub(super) type Coordinates = [f64; 2];

/// The picture on the faces of a face set.
#[derive(Clone, Debug)]
pub(super) struct FaceTexture {
    pub(super) texture: Arc<Texture>,
    /// The place in the picture of the corners of each triangle; `None`: it is not on this one.
    pub(super) of_triangle: Arc<Vec<Option<[Coordinates; 3]>>>,
}

/// A picture on the triangles of a [`Part`] (see [`Shape::by_look`]).
#[derive(Clone, Debug)]
pub struct Textured {
    /// The picture and how it repeats.
    pub texture: Arc<Texture>,
    /// For each vertex of the mesh, its place in the picture from the upper left corner, as in glTF.
    pub coordinates: Vec<[f32; 2]>,
}

/// The coloured or textured faces of a face set.
#[derive(Clone, Debug)]
pub struct FaceColours {
    /// The triangles of the faces, as the file has them.
    faces: Arc<Mesh>,
    /// Colour of each triangle, an index into `colours`; `None`: that of the part.
    colour: Arc<Vec<Option<u32>>>,
    colours: Arc<Vec<Rgba>>,
    texture: Option<FaceTexture>,
    /// Coordinates of the faces to those of the part.
    to_part: Transform,
}

impl FaceColours {
    pub(super) fn placed(&self, t: &Transform) -> FaceColours {
        FaceColours { to_part: t.mul(&self.to_part), ..self.clone() }
    }

    /// The triangles of `m` by colour; `None`: that of the part, as where an opening is cut.
    /// With `textured`, those with the picture on them come apart, too.
    fn split(&self, m: &Mesh, textured: bool) -> Vec<(Option<Rgba>, Mesh, Option<Textured>)> {
        let faces = self.faces.as_ref().clone().transformed(&self.to_part);
        let finder = Finder::new(&faces);
        let texture = self.texture.as_ref().filter(|_| textured);
        let mut groups: FxMap<Option<u32>, Vec<[u32; 3]>> = FxMap::default();
        let mut pictured: FxMap<Option<u32>, OnPicture> = FxMap::default();
        let (mut at, mut tests) = (0, 0);
        for t in &m.tri {
            let found = finder.face_of(m, t, at, &mut tests);
            if let Some(f) = found {
                at = f + 1; // mostly they are in the same order
            }
            let colour = found.and_then(|f| self.colour[f]);
            match found.and_then(|f| Some((f, texture?.of_triangle[f]?))) {
                Some((f, coordinates)) => pictured.entry(colour).or_default().add(m, t, &finder, f, &coordinates),
                None => groups.entry(colour).or_default().push(*t),
            }
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_unstable_by_key(|g| g.0);
        let mut pictured: Vec<_> = pictured.into_iter().collect();
        pictured.sort_unstable_by_key(|g| g.0);
        let colour = |c: Option<u32>| c.map(|c| self.colours[c as usize]);
        let plain = groups.into_iter().map(|(c, tri)| (colour(c), only_used(m, tri), None));
        plain.chain(pictured.into_iter().map(|(c, p)| (colour(c), p.mesh, texture.map(|t| Textured { texture: t.texture.clone(), coordinates: p.coordinates })))).collect()
    }
}

/// Triangles with a place in a picture at each corner.
#[derive(Default)]
struct OnPicture {
    mesh: Mesh,
    coordinates: Vec<[f32; 2]>,
    /// The vertex of a point of the first mesh at a place in the picture: at a seam there are several.
    vertices: FxMap<(u32, [u32; 2]), u32>,
}

impl OnPicture {
    /// Add triangle `t` of `m`, a piece of face `f`, which has the picture at `coordinates`.
    fn add(&mut self, m: &Mesh, t: &[u32; 3], finder: &Finder, f: usize, coordinates: &[Coordinates; 3]) {
        let corners = t.map(|i| {
            let p = m.pos[i as usize];
            let weights = finder.weights(f, p);
            let at = [0, 1].map(|k| (0..3).map(|c| weights[c] * coordinates[c][k]).sum::<f64>() as f32);
            *self.vertices.entry((i, at.map(f32::to_bits))).or_insert_with(|| {
                self.coordinates.push(at);
                self.mesh.add_vertex(p)
            })
        });
        self.mesh.tri.push(corners);
    }
}

/// The triangles `tri` of `m` with the vertices they use.
fn only_used(m: &Mesh, mut tri: Vec<[u32; 3]>) -> Mesh {
    let mut new: FxMap<u32, u32> = FxMap::default();
    let mut pos = Vec::new();
    for i in tri.iter_mut().flatten() {
        *i = *new.entry(*i).or_insert_with(|| {
            pos.push(m.pos[*i as usize]);
            pos.len() as u32 - 1
        });
    }
    Mesh { pos, tri }
}

/// Finds the face a triangle is a piece of.
struct Finder<'m> {
    faces: &'m Mesh,
    normals: Vec<Option<V3>>,
    /// How far beside its face a triangle may lie: what welding moves a point, and more.
    tol: f64,
}

impl Finder<'_> {
    fn new(faces: &Mesh) -> Finder<'_> {
        let size = faces.bbox().map_or(0.0, |(a, b)| (b - a).len());
        Finder { faces, normals: faces.tri.iter().map(|t| faces.tri_normal(t).normalized()).collect(), tol: size * 1e-5 }
    }

    /// The face that triangle `t` of `m` lies in; those from `at` on are tried first.
    fn face_of(&self, m: &Mesh, t: &[u32; 3], at: usize, tests: &mut usize) -> Option<usize> {
        let corners = t.map(|i| m.pos[i as usize]);
        let (p, n) = ((corners[0] + corners[1] + corners[2]) * (1.0 / 3.0), m.tri_normal(t).normalized()?);
        let count = self.faces.tri.len();
        let mut found = None;
        for f in (0..count).map(|k| (at + k) % count) {
            // a better face than one found is looked for with half of the tests
            if *tests >= if found.is_none() { TESTS_MAX } else { TESTS_MAX / 2 } {
                break;
            }
            *tests += 1;
            if self.lies_in_plane(f, p, n) && self.holds(f, p) {
                // of faces on top of each other, a door against its wall, it is a piece of the one that holds it all
                if corners.iter().all(|c| self.holds(f, *c)) {
                    return Some(f);
                }
                found = found.or(Some(f));
            }
        }
        found
    }

    /// Whether the point `p` of a triangle with normal `n` (either way round) is in the plane of face `f`.
    fn lies_in_plane(&self, f: usize, p: V3, n: V3) -> bool {
        let Some(fnormal) = self.normals[f] else { return false };
        (p - self.faces.pos[self.faces.tri[f][0] as usize]).dot(fnormal).abs() <= self.tol && fnormal.dot(n).abs() >= 0.99
    }

    /// How much of each corner of face `f` the point `p` in its plane has: 1 in all.
    fn weights(&self, f: usize, p: V3) -> [f64; 3] {
        let [a, b, c] = self.faces.tri[f].map(|i| self.faces.pos[i as usize]);
        let n = (b - a).cross(c - a);
        let area = n.dot(n);
        let part = |u: V3, v: V3| (v - u).cross(p - u).dot(n) / area;
        let (x, y) = (part(b, c), part(c, a));
        // a corner of the face is that corner, without rounding
        let exact = |w: f64| if w.abs() < 1e-9 { 0.0 } else if (w - 1.0).abs() < 1e-9 { 1.0 } else { w };
        [exact(x), exact(y), exact(1.0 - x - y)]
    }

    /// Whether the point `p` in the plane of face `f` is within its edges.
    fn holds(&self, f: usize, p: V3) -> bool {
        let Some(fnormal) = self.normals[f] else { return false };
        let [a, b, c] = self.faces.tri[f].map(|i| self.faces.pos[i as usize]);
        [(a, b), (b, c), (c, a)].into_iter().all(|(u, v)| (v - u).cross(p - u).dot(fnormal) >= -self.tol * (v - u).len())
    }
}

impl Shape {
    /// The shape with one colour per part: parts whose faces have colours of
    /// their own ([`Part::faces`]) are divided by colour, for drawing. The
    /// pieces are open surfaces, so measure the shape itself, not this one.
    pub fn by_colour(&self) -> Cow<'_, Shape> {
        self.divided(false)
    }

    /// [`by_colour`](Shape::by_colour), and the faces with a texture in parts of their own
    /// ([`Part::textured`]), when [`Kernel::read_textures`] has read them.
    pub fn by_look(&self) -> Cow<'_, Shape> {
        self.divided(true)
    }

    fn divided(&self, textured: bool) -> Cow<'_, Shape> {
        let divides = |p: &Part| p.faces.as_ref().is_some_and(|f| !f.colours.is_empty() || (textured && f.texture.is_some()));
        if !self.parts.iter().any(divides) {
            return Cow::Borrowed(self);
        }
        let mut parts = Vec::with_capacity(self.parts.len() + 1);
        for p in &self.parts {
            let Some(faces) = p.faces.as_ref().filter(|_| divides(p)) else {
                parts.push(p.clone());
                continue;
            };
            parts.extend(faces.split(&p.resolved(), textured).into_iter().map(|(c, mesh, textured)| match c {
                Some(_) => Part { mesh, color: c, textured, ..Part::default() },
                None => Part { mesh, color: p.color, finish: p.finish.clone(), textured, ..Part::default() },
            }));
        }
        Cow::Owned(Shape { parts, ..self.clone() })
    }
}

impl Kernel<'_> {
    /// The IfcIndexedColourMap of each face set.
    pub(super) fn read_colour_maps(&mut self) {
        let maps = self.model.by_type("IFCINDEXEDCOLOURMAP").filter_map(|e| Some((e.args().ok()?.opt_reference(0)?, e.id())));
        self.colour_maps = maps.collect();
    }

    /// The colours of the faces of item `id`, when it is a face set with a colour
    /// map or a texture, or a surface model with a style on a shell.
    pub(super) fn face_colours(&self, id: u64) -> Option<FaceColours> {
        let (ty, a) = self.type_and_args(id).ok()?;
        if matches!(ty, "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL") {
            return self.shell_colours(&a);
        }
        if !self.colour_maps.contains_key(&id) && !self.texture_maps.contains_key(&id) {
            return None;
        }
        // (its warnings are those of the shape itself)
        let (mut face, mut told) = (Vec::new(), Vec::new());
        let faces = match ty {
            "IFCTRIANGULATEDFACESET" => self.triangulated_face_set(id, ty, &a, Some(&mut face), &mut told),
            "IFCPOLYGONALFACESET" => self.polygonal_face_set(id, &a, Some(&mut face), &mut told),
            _ => return None,
        };
        let (faces, _) = faces.ok()?;
        let texture = self.face_texture(id, ty, &a, &faces, &face);
        let (colour, colours) = self.indexed_colours(id, &face).unwrap_or_else(|| (vec![None; face.len()], vec![]));
        (texture.is_some() || !colours.is_empty()).then(|| FaceColours { faces: Arc::new(faces), colour: Arc::new(colour), colours: Arc::new(colours), texture, to_part: Transform::IDENTITY })
    }

    /// The IfcIndexedColourMap of face set `id`: for each triangle, `face` telling its face, an index into the colours.
    fn indexed_colours(&self, id: u64, face: &[usize]) -> Option<(Vec<Option<u32>>, Vec<Rgba>)> {
        let map = *self.colour_maps.get(&id)?;
        // (MappedTo, Opacity, Colours, ColourIndex)
        let (_, m) = self.type_and_args(map).ok()?;
        let alpha = m.opt_number(1).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        let (_, list) = self.type_and_args(m.opt_reference(2)?).ok()?;
        let part = |v: Option<f64>| v.unwrap_or(0.8).clamp(0.0, 1.0) as f32;
        let colours: Vec<Rgba> = list.at(0).as_list()?.iter().filter_map(|c| c.as_list()).map(|c| [part(c.opt_number(0)), part(c.opt_number(1)), part(c.opt_number(2)), alpha]).collect();
        let index = ints(m.at(3));
        // a face without a colour in the list is drawn like the rest of the product
        let colour_of = |f: usize| index.get(f).and_then(|&i| zero_based(i)).filter(|&i| i < colours.len()).map(|i| i as u32);
        let colour: Vec<Option<u32>> = face.iter().map(|&f| colour_of(f)).collect();
        colour.iter().any(Option::is_some).then_some((colour, colours))
    }

    /// The colours of the shells of a surface model with arguments `a`, when one has a style.
    fn shell_colours(&self, a: &[Value]) -> Option<FaceColours> {
        let shells = a.at(0).as_refs();
        if !shells.iter().any(|s| self.styles.contains_key(s)) {
            return None;
        }
        let (mut faces, mut colour, mut colours) = (Mesh::default(), Vec::new(), Vec::new());
        for s in shells {
            // what is wrong with a shell is said when the model itself is built
            let Ok((mesh, ..)) = self.solid(s, &mut Vec::new()) else { continue };
            // a shell without a style is drawn like the rest of the product
            let own = self.styles.get(&s).map(|look| {
                colours.push(look.color);
                colours.len() as u32 - 1
            });
            colour.resize(colour.len() + mesh.tri.len(), own);
            faces.append(&mesh);
        }
        Some(FaceColours { faces: Arc::new(faces), colour: Arc::new(colour), colours: Arc::new(colours), texture: None, to_part: Transform::IDENTITY })
    }
}
