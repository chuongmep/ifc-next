//! Textures: the picture on the faces of a face set (IfcIndexedTriangleTextureMap,
//! IfcIndexedPolygonalTextureMap). They are read when asked for
//! ([`Kernel::read_textures`]): only the GLB and glTF writers draw them.

use super::face_colours::{Coordinates, FaceTexture};
use super::solid::ints;
use super::{zero_based, ArgsExt, Kernel};
use crate::math::V3;
use crate::mesh::Mesh;
use crate::{attr, FxMap, Value};
use std::sync::Arc;

/// Most pixels of an IfcPixelTexture (each is a value of its own in the file).
const PIXELS_MAX: usize = 1 << 24;

/// A picture and how it goes on a surface.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    /// The picture itself, or where it is.
    pub picture: Picture,
    /// Whether the picture repeats past its edges: along its width, along its height.
    pub repeat: [bool; 2],
}

/// Where the picture of a [`Texture`] is.
#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    /// The bytes of a PNG or JPEG file.
    Bytes(Vec<u8>),
    /// A reference to a file, as the model has it (a path or a URL).
    Reference(String),
}

impl Picture {
    /// The bytes as a picture when they are a PNG or JPEG file, the only ones glTF has.
    pub fn from_bytes(bytes: Vec<u8>) -> Option<Picture> {
        mime(&bytes).map(|_| Picture::Bytes(bytes))
    }

    /// Whether some of the picture may be see-through, as far as its kind tells.
    pub fn has_alpha(&self) -> bool {
        // PNG: the colour type in the header, grey or RGB with alpha
        matches!(self, Picture::Bytes(b) if mime(b) == Some("image/png") && matches!(b.get(25), Some(4 | 6)))
    }
}

/// The media type of a PNG or JPEG file.
pub fn mime(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        _ => None,
    }
}

/// The bytes of a STEP binary: how many bits of the first digit are unused, then hexadecimal digits.
fn binary(v: &Value) -> Option<Vec<u8>> {
    let Value::Binary([b'0', digits @ ..]) = v else { return None };
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    (digits.len() % 2 == 0).then(|| digits.chunks_exact(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect())?
}

/// A PNG file of `rows` (top first) of 8-bit samples, not compressed.
fn png(width: usize, components: usize, rows: &[&[u8]]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let crc = !out[start..].iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }));
        out.extend_from_slice(&crc.to_be_bytes());
    }
    // colour types: grey, grey and alpha, RGB, RGBA
    let colour_type = [0, 4, 2, 6][components - 1];
    let header = [&(width as u32).to_be_bytes()[..], &(rows.len() as u32).to_be_bytes(), &[8, colour_type, 0, 0, 0]].concat();
    // each row starts with its filter: none
    let raw: Vec<u8> = rows.iter().flat_map(|r| std::iter::once(0).chain(r.iter().copied())).collect();
    let mut data = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff).count();
    for (i, block) in raw.chunks(0xffff).enumerate() {
        let len = block.len() as u16;
        data.push(u8::from(i + 1 == blocks));
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(&(!len).to_le_bytes());
        data.extend_from_slice(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), x| {
        let a = (a + u32::from(*x)) % 65521;
        (a, (b + a) % 65521)
    });
    data.extend_from_slice(&(b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The picture of an IfcPixelTexture with arguments `a`.
fn pixels(a: &[Value]) -> Result<Picture, String> {
    // (.., Width, Height, ColourComponents, Pixel); the first pixel is at the bottom left
    let size = |i: usize| a.at(i).as_f64().filter(|n| *n >= 1.0 && *n <= PIXELS_MAX as f64).map(|n| n as usize);
    let (Some(width), Some(height), Some(components @ 1..=4)) = (size(5), size(6), size(7)) else { return Err("has no valid size".into()) };
    let list = a.at(8).as_list().unwrap_or(&[]);
    if width.checked_mul(height).is_none_or(|n| n > PIXELS_MAX || n != list.len()) {
        return Err(format!("has {} pixels, not {width} x {height}", list.len()));
    }
    let samples: Option<Vec<Vec<u8>>> = list.iter().map(|p| binary(p).filter(|b| b.len() == components)).collect();
    let samples = samples.ok_or("has a pixel that is not valid")?.concat();
    let rows: Vec<&[u8]> = samples.chunks(width * components).rev().collect();
    Ok(Picture::Bytes(png(width, components, &rows)))
}

impl Kernel<'_> {
    /// Read the textures of the model: from here on [`Shape::by_look`](super::Shape::by_look) has them. `load`
    /// gives the bytes of the file that a texture refers to, or `None` to keep the reference. The answer: what
    /// cannot be drawn, and which files were not loaded.
    pub fn read_textures(&mut self, load: impl Fn(&str) -> Option<Vec<u8>>) -> Vec<String> {
        let mut warnings = vec![];
        let mut known: FxMap<u64, Option<Arc<Texture>>> = FxMap::default();
        for ty in ["IFCINDEXEDTRIANGLETEXTUREMAP", "IFCINDEXEDPOLYGONALTEXTUREMAP"] {
            for e in self.model.by_type(ty) {
                // (Maps, MappedTo, TexCoords, ..)
                let Ok(a) = e.args() else { continue };
                let (Some(&id), Some(item)) = (a.at(0).as_refs().first(), a.opt_reference(1)) else { continue };
                let texture = known.entry(id).or_insert_with(|| match self.texture(id, &load, &mut warnings) {
                    Ok(t) => Some(Arc::new(t)),
                    Err(why) => {
                        warnings.push(format!("texture #{id} {why}: it is left out"));
                        None
                    }
                });
                if let Some(t) = texture {
                    self.texture_maps.insert(item, (e.id(), t.clone()));
                }
            }
        }
        warnings
    }

    fn texture(&self, id: u64, load: &impl Fn(&str) -> Option<Vec<u8>>, warnings: &mut Vec<String>) -> Result<Texture, String> {
        let (ty, a) = self.type_and_args(id).map_err(|e| e.0)?;
        let picture = match ty {
            "IFCIMAGETEXTURE" => {
                let name = attr::text(&a, 5).filter(|n| !n.is_empty()).ok_or("names no file")?;
                match load(&name).map(Picture::from_bytes) {
                    Some(Some(p)) => p,
                    Some(None) => return Err(format!("{name:?} is no PNG or JPEG")),
                    None => {
                        if !name.starts_with("data:") {
                            warnings.push(format!("the picture {name:?} of texture #{id} is not in the output, which only refers to it"));
                        }
                        Picture::Reference(name)
                    }
                }
            }
            "IFCBLOBTEXTURE" => {
                let format = attr::text(&a, 5).unwrap_or_default();
                Picture::from_bytes(binary(a.at(6)).ok_or("has no valid bytes")?).ok_or(format!("({format}) is no PNG or JPEG"))?
            }
            "IFCPIXELTEXTURE" => pixels(&a)?,
            _ => return Err(format!("is a {ty}")),
        };
        let repeats = |i: usize| a.at(i).as_bool() != Some(false);
        Ok(Texture { picture, repeat: [repeats(0), repeats(1)] })
    }

    /// The texture of face set `id`, whose triangles are `faces`, `face_of` telling the face of each.
    pub(super) fn face_texture(&self, id: u64, ty: &str, a: &[Value], faces: &Mesh, face_of: &[usize]) -> Option<FaceTexture> {
        let (map, texture) = self.texture_maps.get(&id)?;
        // (Maps, MappedTo, TexCoords, TexCoordIndex or TexCoordIndices)
        let (_, m) = self.type_and_args(*map).ok()?;
        let (_, list) = self.type_and_args(m.opt_reference(2)?).ok()?;
        // the picture is upside down in glTF: 0 is its upper edge
        let vertices: Vec<Coordinates> = list.at(0).as_list()?.iter().map(|v| v.as_list().map_or([0.0; 2], |v| [v.opt_number(0).unwrap_or(0.0), 1.0 - v.opt_number(1).unwrap_or(0.0)])).collect();
        let vertex = |i: i64| vertices.get(zero_based(i)?).copied();
        let of_triangle: Vec<Option<[Coordinates; 3]>> = if ty == "IFCTRIANGULATEDFACESET" {
            // without an index of its own the texture has the one of the points
            let index = m.at(3).as_list().or_else(|| a.at(3).as_list())?;
            let corners = |f: &usize| match ints(index.get(*f)?)[..] {
                [i, j, k] => Some([vertex(i)?, vertex(j)?, vertex(k)?]),
                _ => None,
            };
            face_of.iter().map(corners).collect()
        } else {
            let rings = self.texture_rings(&m);
            let polygons = a.at(2).as_refs();
            let point_index = ints(a.at(3));
            let point = |i: i64| -> Option<V3> {
                let i = if point_index.is_empty() { i } else { *point_index.get(zero_based(i)?)? };
                faces.pos.get(zero_based(i)?).copied()
            };
            // the corners of one polygon, by where they are: a triangle of it has some of them
            let corners = |f: usize| -> FxMap<[u64; 3], Coordinates> {
                let Some((polygon, ring)) = polygons.get(f).and_then(|p| Some((p, rings.get(p)?))) else { return FxMap::default() };
                let Ok((_, p)) = self.type_and_args(*polygon) else { return FxMap::default() };
                // (CoordIndex, InnerCoordIndices)
                let points = ints(p.at(0)).into_iter().chain(p.at(1).as_list().unwrap_or(&[]).iter().flat_map(ints));
                points.zip(ring).filter_map(|(i, t)| Some((place(point(i)?), vertex(*t)?))).collect()
            };
            let mut of_triangle = Vec::with_capacity(faces.tri.len());
            let mut current = (usize::MAX, FxMap::default());
            for (t, &f) in faces.tri.iter().zip(face_of) {
                if current.0 != f {
                    current = (f, corners(f));
                }
                let at = |i: u32| current.1.get(&place(faces.pos[i as usize])).copied();
                of_triangle.push(at(t[0]).zip(at(t[1])).zip(at(t[2])).map(|((x, y), z)| [x, y, z]));
            }
            of_triangle
        };
        of_triangle.iter().any(Option::is_some).then(|| FaceTexture { texture: texture.clone(), of_triangle: Arc::new(of_triangle) })
    }

    /// For each polygon of the IfcIndexedPolygonalTextureMap `m`: the texture vertex of each corner, those of its holes last.
    fn texture_rings(&self, m: &[Value]) -> FxMap<u64, Vec<i64>> {
        let mut rings = FxMap::default();
        for indices in m.at(3).as_refs() {
            // (TexCoordIndex, TexCoordsOf, InnerTexCoordIndices)
            let Ok((_, i)) = self.type_and_args(indices) else { continue };
            let ring: Vec<i64> = ints(i.at(0)).into_iter().chain(i.at(2).as_list().unwrap_or(&[]).iter().flat_map(ints)).collect();
            rings.extend(i.at(1).as_refs().into_iter().map(|polygon| (polygon, ring.clone())));
        }
        rings
    }
}

/// A point as the key of a map.
fn place(p: V3) -> [u64; 3] {
    // 0 and -0 are one place
    [p.x + 0.0, p.y + 0.0, p.z + 0.0].map(f64::to_bits)
}
