//! Textures of face sets in a GLB: where the picture lies on the faces, and the picture itself.

use ifcnext::export::{write_glb, ExportOptions};
use ifcnext::geom::{Kernel, Settings};
use ifcnext::Model;
use serde_json::Value as Json;

const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4X3_ADD2'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0YvctVUKr0kugbFTf53O9L',$,'p',$,$,$,$,(#20),#10);\n#10=IFCUNITASSIGNMENT((#11));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);\n#21=IFCAXIS2PLACEMENT3D(#22,$,$);\n#22=IFCCARTESIANPOINT((0.,0.,0.));\n\
#30=IFCLOCALPLACEMENT($,#21);\n#50=IFCSHAPEREPRESENTATION(#20,'Body','Tessellation',(#41));\n#51=IFCPRODUCTDEFINITIONSHAPE($,$,(#50));\n\
#60=IFCWALL('0YvctVUKr0kugbFTf53P60',$,'x',$,$,#30,#51,$,$);\n#70=IFCCOLOURRGB($,0.8,0.7,0.6);\n#71=IFCSURFACESTYLESHADING(#70,0.);\n\
#72=IFCSURFACESTYLE('T',.BOTH.,(#71,#74));\n#73=IFCSTYLEDITEM(#41,(#72),$);\n#74=IFCSURFACESTYLEWITHTEXTURES((#75));\n";

/// A square of 2 x 2 m as two triangles, the picture once on each metre.
const SQUARE: &str = "#40=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(2.,0.,0.),(2.,2.,0.),(0.,2.,0.)),$);\n\
#41=IFCTRIANGULATEDFACESET(#40,$,.F.,((1,2,3),(1,3,4)),$);\n#76=IFCTEXTUREVERTEXLIST(((0.,0.),(2.,0.),(2.,2.),(0.,2.)));\n\
#77=IFCINDEXEDTRIANGLETEXTUREMAP((#75),#41,#76,((1,2,3),(1,3,4)));\n";

/// One red pixel and a blue one above it.
const PIXELS: &str = "#75=IFCPIXELTEXTURE(.T.,.F.,$,$,$,1,2,3,(\"0FF0000\",\"00000FF\"));\n";

/// The JSON and the binary buffer of the GLB of a file with `body`, and what the textures warn of.
fn glb(body: &str) -> (Json, Vec<u8>, Vec<String>) {
    let model = Model::from_bytes(format!("{HEAD}{body}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap();
    let mut kernel = Kernel::new(&model, Settings::default());
    let warnings = kernel.read_textures(|name| (name == "known.jpg").then(|| vec![0xff, 0xd8, 0xff, 0xe0, 1]));
    let shapes: Vec<_> = kernel.products().into_iter().filter_map(|id| kernel.shape(id).unwrap()).collect();
    let mut out = vec![];
    write_glb(&shapes, &ExportOptions::default(), &mut out).unwrap();
    let json_len = u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
    (serde_json::from_slice(&out[20..20 + json_len]).unwrap(), out[20 + json_len + 8..].to_vec(), warnings)
}

/// The bytes of buffer view `i`.
fn view<'a>(g: &Json, bin: &'a [u8], i: &Json) -> &'a [u8] {
    let v = &g["bufferViews"][i.as_u64().unwrap() as usize];
    let at = v["byteOffset"].as_u64().unwrap() as usize;
    &bin[at..at + v["byteLength"].as_u64().unwrap() as usize]
}

/// Each vertex of the primitive with a texture: x, y, z, and its place in the picture.
fn vertices(g: &Json, bin: &[u8]) -> Vec<[f32; 5]> {
    let primitives = g["meshes"][0]["primitives"].as_array().unwrap();
    let a = &primitives.iter().find(|p| p["attributes"]["TEXCOORD_0"].is_number()).expect("a texture")["attributes"];
    let numbers = |name: &str| -> Vec<f32> {
        let accessor = &g["accessors"][a[name].as_u64().unwrap() as usize];
        view(g, bin, &accessor["bufferView"]).chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
    };
    let (p, t) = (numbers("POSITION"), numbers("TEXCOORD_0"));
    assert_eq!(p.len() / 3, t.len() / 2);
    p.chunks_exact(3).zip(t.chunks_exact(2)).map(|(p, t)| [p[0], p[1], p[2], t[0], t[1]]).collect()
}

/// Whether the picture lies on `v` as on [`SQUARE`]: once each metre, its lower edge at y = 0.
fn lies_flat(v: &[[f32; 5]]) -> bool {
    v.iter().all(|[x, y, _, s, t]| (s - x).abs() < 1e-5 && (t - (1.0 - y)).abs() < 1e-5)
}

#[test]
fn pixels_become_a_png() {
    let (g, bin, warnings) = glb(&format!("{SQUARE}{PIXELS}"));
    assert_eq!(warnings, Vec::<String>::new());
    let v = vertices(&g, &bin);
    assert!(v.len() == 4 && lies_flat(&v), "{v:?}");
    let png = view(&g, &bin, &g["images"][0]["bufferView"]);
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png[16..26] == [0, 0, 0, 1, 0, 0, 0, 2, 8, 2], "{png:?}");
    // the upper row comes first in a PNG: blue
    let rows = [0, 0, 0, 255, 0, 255, 0, 0];
    assert!(png.windows(8).any(|w| w == rows), "{png:?}");
    assert_eq!(g["samplers"][0], serde_json::json!({"wrapS": 10497, "wrapT": 33071}));
    let material = &g["materials"][0];
    assert_eq!(material["pbrMetallicRoughness"]["baseColorTexture"]["index"], 0, "{material}");
    // the colour of the style would tint the picture
    assert_eq!(material["pbrMetallicRoughness"]["baseColorFactor"], serde_json::json!([1, 1, 1, 1]));
    assert_eq!(material["name"], "T");
}

#[test]
fn files_are_put_in_or_referred_to() {
    let with = |name: &str| glb(&format!("{SQUARE}#75=IFCIMAGETEXTURE(.T.,.T.,'DIFFUSE',$,$,'{name}');\n"));
    let (g, bin, warnings) = with("known.jpg");
    assert!(warnings.is_empty() && view(&g, &bin, &g["images"][0]["bufferView"]).starts_with(&[0xff, 0xd8, 0xff, 0xe0, 1]), "{warnings:?}");
    assert_eq!(g["images"][0]["mimeType"], "image/jpeg");
    let (g, _, warnings) = with("my pictures\\\\brick.png");
    assert_eq!(g["images"][0], serde_json::json!({"uri": "my%20pictures/brick.png"}));
    assert!(warnings.len() == 1 && warnings[0].contains("brick.png"), "{warnings:?}");
}

#[test]
fn a_blob_is_the_file_itself() {
    let blob = |format: &str, bytes: &str| glb(&format!("{SQUARE}#75=IFCBLOBTEXTURE(.T.,.T.,$,$,$,'{format}',\"0{bytes}\");\n"));
    let (g, bin, _) = blob("JPG", "FFD8FFE012");
    assert!(view(&g, &bin, &g["images"][0]["bufferView"]).starts_with(&[0xff, 0xd8, 0xff, 0xe0, 0x12]));
    // glTF has no GIF: the wall keeps its colour
    let (g, _, warnings) = blob("GIF", "474946383961");
    assert!(g["images"].is_null() && warnings.len() == 1 && warnings[0].contains("(GIF)"), "{warnings:?}");
    assert_eq!(g["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"][0], 0.8);
}

/// A polygon with a hole: every triangle of it has the picture where the polygon has it.
#[test]
fn polygons_with_holes() {
    let body = "#40=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(4.,0.,0.),(4.,4.,0.),(0.,4.,0.),(1.,1.,0.),(1.,2.,0.),(2.,2.,0.),(2.,1.,0.)),$);\n\
#41=IFCPOLYGONALFACESET(#40,$,(#42),$);\n#42=IFCINDEXEDPOLYGONALFACEWITHVOIDS((1,2,3,4),((5,6,7,8)));\n\
#76=IFCTEXTUREVERTEXLIST(((0.,4.),(4.,4.),(4.,0.),(0.,0.),(2.,1.),(2.,2.),(1.,2.),(1.,1.)));\n\
#77=IFCINDEXEDPOLYGONALTEXTUREMAP((#75),#41,#76,(#78));\n#78=IFCTEXTURECOORDINATEINDICESWITHVOIDS((4,3,2,1),(#42),((8,7,6,5)));\n";
    let (g, bin, _) = glb(&format!("{body}{PIXELS}"));
    let v = vertices(&g, &bin);
    // (0, 0) is vertex 4 of the list, and so on: the vertices in x and y once more, in another order
    assert!(v.len() == 8 && lies_flat(&v), "{v:?}");
}

/// An opening cuts the triangles: the pieces keep the picture in its place, and the new faces have none.
#[test]
fn an_opening_leaves_the_picture_in_place() {
    let block = "#40=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(2.,0.,0.),(2.,2.,0.),(0.,2.,0.),(0.,0.,1.),(2.,0.,1.),(2.,2.,1.),(0.,2.,1.)),$);\n\
#41=IFCTRIANGULATEDFACESET(#40,$,.T.,((1,3,2),(1,4,3),(5,6,7),(5,7,8),(1,2,6),(1,6,5),(2,3,7),(2,7,6),(3,4,8),(3,8,7),(4,1,5),(4,5,8)),$);\n\
#76=IFCTEXTUREVERTEXLIST(((0.,0.),(2.,0.),(2.,2.),(0.,2.)));\n\
#77=IFCINDEXEDTRIANGLETEXTUREMAP((#75),#41,#76,((1,3,2),(1,4,3),(1,2,3),(1,3,4)));\n\
#80=IFCOPENINGELEMENT('0YvctVUKr0kugbFTf53P80',$,'o',$,$,#81,#85,$,$);\n#81=IFCLOCALPLACEMENT(#30,#82);\n#82=IFCAXIS2PLACEMENT3D(#83,$,$);\n\
#83=IFCCARTESIANPOINT((1.,1.,-1.));\n#84=IFCSHAPEREPRESENTATION(#20,'Body','SweptSolid',(#86));\n#85=IFCPRODUCTDEFINITIONSHAPE($,$,(#84));\n\
#86=IFCEXTRUDEDAREASOLID(#87,#21,#88,3.);\n#87=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.5,0.7);\n#88=IFCDIRECTION((0.,0.,1.));\n\
#89=IFCRELVOIDSELEMENT('0YvctVUKr0kugbFTf53P89',$,$,$,#60,#80);\n";
    let (g, bin, _) = glb(&format!("{block}{PIXELS}"));
    let v = vertices(&g, &bin);
    assert!(v.len() >= 16 && lies_flat(&v), "{v:?}");
    assert!(v.iter().any(|v| (v[0] - 0.75).abs() < 1e-6), "the edge of the opening: {v:?}");
    // the sides have no place in the picture: they, and those of the opening, have the colour of the style
    assert_eq!(g["meshes"][0]["primitives"].as_array().unwrap().len(), 2);
    assert!(v.iter().all(|v| v[2] == 0.0 || v[2] == 1.0));
}

/// Without `read_textures` nothing changes, and measures never see the parts.
#[test]
fn only_who_asks_gets_textures() {
    let model = Model::from_bytes(format!("{HEAD}{SQUARE}{PIXELS}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap();
    let mut kernel = Kernel::new(&model, Settings::default());
    assert!(kernel.shape(60).unwrap().unwrap().by_look().parts[0].textured.is_none());
    kernel.read_textures(|_| None);
    let shape = kernel.shape(60).unwrap().unwrap();
    assert!(shape.by_look().parts[0].textured.is_some() && shape.by_colour().parts[0].textured.is_none());
}

/// Pictures are read from the folder that is given and below it, never from outside.
#[test]
fn pictures_come_from_their_folder_only() {
    let dir = std::env::temp_dir().join(format!("ifcnext-pictures-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("model/maps")).unwrap();
    let jpeg = [0xff, 0xd8, 0xff, 0xe0, 7];
    std::fs::write(dir.join("model/maps/in.jpg"), jpeg).unwrap();
    std::fs::write(dir.join("model/flat.jpg"), jpeg).unwrap();
    std::fs::write(dir.join("model/text.jpg"), "a secret").unwrap();
    std::fs::write(dir.join("out.jpg"), jpeg).unwrap();
    let put_in = |name: &str| {
        let body = format!("{HEAD}{SQUARE}#75=IFCIMAGETEXTURE(.T.,.T.,$,$,$,'{name}');\nENDSEC;\nEND-ISO-10303-21;\n");
        let model = Model::from_bytes(body.into_bytes()).unwrap();
        let options = ifcnext_convert::Options { format: Some(ifcnext_convert::Format::Gltf), pictures: Some(dir.join("model")), ..Default::default() };
        let (bytes, report) = ifcnext_convert::convert_bytes(&model, &options).unwrap();
        let g: Json = serde_json::from_slice(&bytes).unwrap();
        let inside = g["images"][0]["bufferView"].is_number();
        assert_eq!(inside, report.warnings.is_empty(), "{:?}", report.warnings);
        inside
    };
    assert!(put_in("maps/in.jpg") && put_in("maps\\\\in.jpg"));
    // the folder of another computer: the file of that name beside the model
    assert!(put_in("C:\\\\Users\\\\me\\\\flat.jpg"));
    let outside = dir.join("out.jpg").display().to_string();
    for name in ["../out.jpg", &outside, "text.jpg", "missing.jpg", "http://example.com/flat.jpg"] {
        assert!(!put_in(name), "{name}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
