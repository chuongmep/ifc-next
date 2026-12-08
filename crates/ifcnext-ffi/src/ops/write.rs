//! IFC writer objects (`writer.new`): a streaming IFC4 / IFC2X3 writer that
//! host exporters (Revit, ArchiCAD, Blender, ...) feed with storeys,
//! elements, meshes (binary input buffer), extrusions and property sets.
//! See docs/ABI.md, "Writer".

use super::{arg_str, unknown};
use crate::{Object, OpError, OpResult, Out, Records};
use ifcnext_write::json::{self, Session};
use serde_json::{json, Value as Json};
use std::fs::File;
use std::sync::{Arc, Mutex};

pub const OPS: &[&str] = &["storey", "material", "type", "mesh", "extrusion", "element", "pset", "status", "finish"];

pub struct WriterObj {
    path: String,
    schema: &'static str,
    session: Mutex<Session<File>>,
}

fn op_err(e: ifcnext_write::Error) -> OpError {
    let code = if e.0.starts_with("io:") || e.0.starts_with("cannot create") { "io" } else { "bad_request" };
    OpError::new(code, e.0)
}

/// `{"op":"writer.new","path":"out.ifc","schema":"IFC4","units":"mm",...}`
pub fn new(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let mut opts = json::options(req).map_err(op_err)?;
    if opts.file_name.is_empty() {
        opts.file_name = std::path::Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    let schema = opts.schema.name();
    let f = File::create(&path).map_err(|e| OpError::new("io", format!("cannot create {path}: {e}")))?;
    let session = Session::new(f, opts).map_err(op_err)?;
    Ok(Arc::new(WriterObj { path, schema, session: Mutex::new(session) }))
}

impl Object for WriterObj {
    fn describe(&self) -> Json {
        json!({"kind": "writer", "path": self.path, "schema": self.schema, "ops": OPS})
    }

    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<Out> {
        if !OPS.contains(&op) {
            return Err(unknown(op));
        }
        // a panic inside the writer poisons the lock; the file is unusable then
        let mut s = self.session.lock().map_err(|_| OpError::new("panic", "the writer failed earlier; start a new one"))?;
        s.call(op, req, input).map(Out::json).map_err(op_err)
    }

    fn stream(self: Arc<Self>, op: &str, _req: &Json, _input: &[u8]) -> OpResult<Records> {
        Err(unknown(op))
    }
}

impl Drop for WriterObj {
    /// Closing a writer that was not finished still produces a complete file.
    fn drop(&mut self) {
        if let Ok(s) = self.session.get_mut() {
            let _ = s.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::*;
    use std::ffi::CString;

    unsafe fn take(b: &mut Bytes) -> String {
        let s = if b.ptr.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(b.ptr, b.len)).into_owned() };
        ifcnext_free(std::mem::replace(b, Bytes { ptr: std::ptr::null_mut(), len: 0 }));
        s
    }

    unsafe fn call(h: *const Handle, req: &str, bin: &[u8]) -> (i32, Json) {
        let r = CString::new(req).unwrap();
        let (mut j, mut b) = (Bytes { ptr: std::ptr::null_mut(), len: 0 }, Bytes { ptr: std::ptr::null_mut(), len: 0 });
        let st = ifcnext_call(h, r.as_ptr(), if bin.is_empty() { std::ptr::null() } else { bin.as_ptr() }, bin.len(), &mut j, &mut b);
        take(&mut b);
        (st, serde_json::from_str(&take(&mut j)).unwrap())
    }

    /// Write through the C ABI exactly like a host exporter, then read the
    /// file back through the same ABI.
    #[test]
    fn write_through_the_c_abi() {
        let path = std::env::temp_dir().join(format!("ifcnext_ffi_write_{}.ifc", std::process::id())).to_string_lossy().replace('\\', "/");
        unsafe {
            let mut h: *mut Handle = std::ptr::null_mut();
            let mut j = Bytes { ptr: std::ptr::null_mut(), len: 0 };
            let r = CString::new(format!(r#"{{"op":"writer.new","path":"{path}","schema":"IFC4","units":"mm","project":"ABI"}}"#)).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
            assert!(take(&mut j).contains(r#""kind":"writer""#));
            let (st, v) = call(h, r#"{"op":"storey","name":"L1","elevation":0}"#, &[]);
            assert_eq!(st, OK, "{v}");
            // a 1000 mm cube as f64 positions + u32 indices in the binary input
            let p: [f64; 24] = [0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 1., 1., 0., 1., 1., 1., 1., 0., 1., 1.];
            let i: [u32; 36] = [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
            let mut bin = vec![];
            p.iter().for_each(|x| bin.extend_from_slice(&(x * 1000.0).to_le_bytes()));
            i.iter().for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
            let (st, v) = call(h, r#"{"op":"mesh","vertices":8,"triangles":12,"color":[1,0,0]}"#, &bin);
            assert_eq!(st, OK, "{v}");
            let item = v["item"].as_u64().unwrap();
            let (st, v) = call(h, &format!(r#"{{"op":"element","class":"IfcColumn","name":"C1","storey":"L1","items":[{item}],"placement":{{"origin":[5000,0,0]}},"psets":{{"P":{{"A":1}}}}}}"#), &[]);
            assert_eq!(st, OK, "{v}");
            let el = v["id"].as_u64().unwrap();
            assert_eq!(v["guid"].as_str().unwrap().len(), 22);
            let (st, v) = call(h, r#"{"op":"element","class":"IfcSlab","mesh":{"vertices":8,"triangles":12},"key":"slab"}"#, &bin);
            assert_eq!(st, OK, "{v}");
            let (st, v) = call(h, &format!(r#"{{"op":"pset","element":{el},"name":"Q","quantities":{{"Height":1000}}}}"#), &[]);
            assert_eq!(st, OK, "{v}");
            // errors are JSON with codes
            let (st, v) = call(h, r#"{"op":"mesh","vertices":8,"triangles":12}"#, &bin[..10]);
            assert_eq!(st, ERROR);
            assert_eq!(v["error"]["code"], "bad_request");
            let (st, v) = call(h, r#"{"op":"fly"}"#, &[]);
            assert_eq!((st, v["error"]["code"].as_str()), (ERROR, Some("unknown_op")));
            let (st, v) = call(h, r#"{"op":"finish"}"#, &[]);
            assert_eq!(st, OK, "{v}");
            assert_eq!(v["elements"], 2);
            assert_eq!(v["triangles"], 24);
            ifcnext_close(h);

            // read it back
            let r = CString::new(format!(r#"{{"op":"open","path":"{path}"}}"#)).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
            let (_, v) = call(h, r#"{"op":"count","types":["IfcColumn","IfcSlab"]}"#, &[]);
            assert_eq!(v["count"], 2);
            ifcnext_close(h);
            let m = ifcnext::Model::open(&path).unwrap();
            let k = ifcnext::geom::Kernel::new(&m, ifcnext::geom::Settings::default());
            let (shapes, errors) = k.shapes();
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(shapes.len(), 2);
            for s in &shapes {
                assert!((s.world_mesh(k.length_unit).volume() - 1.0).abs() < 1e-9);
            }

            // closing without finish still writes a complete file
            let path2 = path.replace(".ifc", "_unfinished.ifc");
            let r = CString::new(format!(r#"{{"op":"writer.new","path":"{path2}","schema":"IFC2X3"}}"#)).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK);
            take(&mut j);
            call(h, r#"{"op":"element","class":"IfcWall","extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}]}"#, &[]);
            ifcnext_close(h);
            let text = std::fs::read_to_string(&path2).unwrap();
            assert!(text.ends_with("END-ISO-10303-21;\n"));
            assert_eq!(ifcnext::Model::open(&path2).unwrap().count_of("IFCWALL"), 1);
            // bad options
            let r = CString::new(r#"{"op":"writer.new","path":"x.ifc","schema":"IFC9"}"#).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), ERROR);
            assert!(take(&mut j).contains("unsupported schema"));
        }
    }
}
