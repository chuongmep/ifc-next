//! Writer operations through the C ABI.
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

        // closing without finish leaves no file (only `finish` completes it)
        let path2 = path.replace(".ifc", "_unfinished.ifc");
        let _ = std::fs::remove_file(&path2);
        let r = CString::new(format!(r#"{{"op":"writer.new","path":"{path2}","schema":"IFC2X3"}}"#)).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK);
        take(&mut j);
        let (st, v) = call(h, r#"{"op":"element","class":"IfcWall","extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}]}"#, &[]);
        assert_eq!(st, OK, "{v}");
        ifcnext_close(h);
        assert!(!std::path::Path::new(&path2).exists(), "an unfinished writer must not leave a file that looks complete");
        // a bad argument is refused before anything is written: the writer goes on
        let r = CString::new(format!(r#"{{"op":"writer.new","path":"{path2}"}}"#)).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK);
        take(&mut j);
        let (st, _) = call(h, r#"{"op":"element","class":"IfcWall","extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}],"openings":[{"placement":"bad"}]}"#, &[]);
        assert_eq!(st, ERROR);
        let (st, v) = call(h, r#"{"op":"status"}"#, &[]);
        assert_eq!(st, OK);
        assert!(v["failed"].is_null(), "{v}");
        // a failed operation that wrote part of its entities (a fill's opening reusing the outer key): finish reports it, no file
        let (st, _) = call(h, r#"{"op":"element","class":"IfcWall","extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}],"openings":[{"extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}],"key":"K","fill":{"class":"IfcDoor","extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}],"openings":[{"extrusions":[{"profile":{"type":"rectangle","x":4,"y":0.2},"depth":3}],"key":"K"}]}}]}"#, &[]);
        assert_eq!(st, ERROR);
        let (st, v) = call(h, r#"{"op":"finish"}"#, &[]);
        assert_eq!(st, ERROR, "{v}");
        assert!(v["error"]["message"].as_str().unwrap().contains("incomplete"), "{v}");
        let (st, v) = call(h, r#"{"op":"status"}"#, &[]);
        assert_eq!(st, OK);
        assert!(v["failed"].is_string(), "{v}");
        ifcnext_close(h);
        assert!(!std::path::Path::new(&path2).exists());
        // bad options
        let r = CString::new(r#"{"op":"writer.new","path":"x.ifc","schema":"IFC9"}"#).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), ERROR);
        assert!(take(&mut j).contains("unsupported schema"));
    }
}

/// Building operations through a writer handle, and the handle-less `create`.
#[test]
fn building_ops_and_create_through_the_c_abi() {
    let dir = std::env::temp_dir();
    let p1 = dir.join(format!("ifcnext_ffi_ops_{}.ifc", std::process::id())).to_string_lossy().replace('\\', "/");
    let p2 = dir.join(format!("ifcnext_ffi_create_{}.ifc", std::process::id())).to_string_lossy().replace('\\', "/");
    unsafe {
        let mut h: *mut Handle = std::ptr::null_mut();
        let mut j = Bytes { ptr: std::ptr::null_mut(), len: 0 };
        let r = CString::new(format!(r#"{{"op":"writer.new","path":"{p1}"}}"#)).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
        take(&mut j);
        assert_eq!(call(h, r#"{"op":"storey","name":"L1","elevation":3}"#, &[]).0, OK);
        let (st, v) = call(h, r#"{"op":"wall","start":[0,0],"end":[5,0],"thickness":0.2,"height":3,"openings":[{"offset":1,"width":0.9,"height":2.1}]}"#, &[]);
        assert_eq!(st, OK, "{v}");
        assert_eq!(v["openings"][0]["fill"]["guid"].as_str().unwrap().len(), 22, "{v}");
        let wall = v["id"].as_u64().unwrap();
        // a window added later through the generic `opening` op
        let req = format!(r#"{{"op":"opening","host":{wall},"extrusion":{{"profile":{{"type":"rectangle","x":1,"y":0.3}},"depth":1,"position":{{"origin":[3.5,0,4]}}}},"fill":{{"class":"IfcWindow","name":"W2"}}}}"#);
        let (st, v) = call(h, &req, &[]);
        assert_eq!(st, OK, "{v}");
        let (st, v) = call(h, r#"{"op":"finish"}"#, &[]);
        assert_eq!((st, v["openings"].as_u64()), (OK, Some(2)), "{v}");
        ifcnext_close(h);

        // create: no handle, the whole file from one request
        let _ = std::fs::remove_file(&p2);
        let (st, v) = call(std::ptr::null(), &format!(r#"{{"op":"create","path":"{p2}","units":"mm","ops":[{{"op":"storey","name":"L1"}},{{"op":"slab","rect":[0,0,4000,3000],"thickness":200}}]}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        assert_eq!(v["summary"]["elements"], 1, "{v}");
        let (st, v) = call(std::ptr::null(), r#"{"op":"version"}"#, &[]);
        assert_eq!(st, OK);
        assert!(v["static_ops"].to_string().contains("create") && v["writer_ops"].to_string().contains("wall"), "{v}");
        let (st, v) = call(std::ptr::null(), &format!(r#"{{"op":"create","path":"{p2}","overwrite":true,"ops":[{{"op":"wall"}}]}}"#), &[]);
        assert!(st < 0 && v.to_string().contains("ops[0] (wall)"), "{v}");
        // an existing file is kept unless "overwrite": true (the default is false)
        std::fs::write(&p2, "precious").unwrap();
        for ow in ["", r#","overwrite":false"#] {
            let (st, v) = call(std::ptr::null(), &format!(r#"{{"op":"create","path":"{p2}"{ow},"ops":[{{"op":"storey","name":"L1"}}]}}"#), &[]);
            assert_eq!((st, v["error"]["code"].as_str()), (ERROR, Some("exists")), "{v}");
            assert_eq!(std::fs::read_to_string(&p2).unwrap(), "precious");
        }
    }
    let m = ifcnext::Model::open(&p1).unwrap();
    assert_eq!((m.count_of("IFCOPENINGELEMENT"), m.count_of("IFCRELFILLSELEMENT"), m.count_of("IFCWINDOW")), (2, 2, 1));
    assert!(std::path::Path::new(&p2).exists(), "a failed create keeps the previous file");
    let _ = std::fs::remove_file(&p1);
    let _ = std::fs::remove_file(&p2);
}

/// A panic while an object is released must not unwind into the host.
#[test]
fn close_catches_panics() {
    struct Boom;
    impl Object for Boom {
        fn describe(&self) -> Json {
            Json::Null
        }
        fn call(&self, op: &str, _: &Json, _: &[u8]) -> OpResult<Out> {
            Err(ops::unknown(op))
        }
        fn stream(self: std::sync::Arc<Self>, op: &str, _: &Json, _: &[u8]) -> OpResult<Records> {
            Err(ops::unknown(op))
        }
    }
    impl Drop for Boom {
        fn drop(&mut self) {
            panic!("boom while closing");
        }
    }
    let h = crate::register_handle(std::sync::Arc::new(Boom));
    unsafe { ifcnext_close(h) }; // returns instead of unwinding
    let b = Boom;
    let s = crate::register_stream(Box::new(std::iter::from_fn(move || -> Option<OpResult<Out>> {
        let _ = &b;
        None
    })));
    unsafe { ifcnext_stream_close(s) };
}

/// Edit an existing file through the C ABI (`editor.open` + ops + `save`),
/// then the one-call `edit`.
#[test]
fn edit_through_the_c_abi() {
    let dir = std::env::temp_dir();
    let src = dir.join(format!("ifcnext_ffi_edit_{}.ifc", std::process::id())).to_string_lossy().replace('\\', "/");
    let out = dir.join(format!("ifcnext_ffi_edit_{}_out.ifc", std::process::id())).to_string_lossy().replace('\\', "/");
    let _ = std::fs::remove_file(&out);
    unsafe {
        let (st, v) = call(std::ptr::null(), &format!(r#"{{"op":"create","path":"{src}","overwrite":true,"ops":[
            {{"op":"storey","name":"L1"}},
            {{"op":"wall","name":"W1","start":[0,0],"end":[5,0],"thickness":0.2,"height":3,"openings":[{{"offset":1,"width":0.9,"height":2.1}}]}},
            {{"op":"slab","name":"S1","rect":[0,0,5,4],"thickness":0.2}}]}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        let wall = v["results"][1]["id"].as_u64().unwrap();
        let slab = v["results"][2]["id"].as_u64().unwrap();
        let mut h: *mut Handle = std::ptr::null_mut();
        let mut j = Bytes { ptr: std::ptr::null_mut(), len: 0 };
        let r = CString::new(format!(r#"{{"op":"editor.open","path":"{src}"}}"#)).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
        assert!(take(&mut j).contains(r#""kind":"editor""#));
        let (st, v) = call(h, &format!(r#"{{"op":"set_attribute","id":{slab},"attribute":"Name","value":"Floor"}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        let (st, v) = call(h, &format!(r#"{{"op":"set_property","element":{slab},"pset":"Pset_SlabCommon","name":"IsExternal","value":false}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        let (st, v) = call(h, &format!(r#"{{"op":"set_quantity","element":{slab},"qto":"Qto_SlabBaseQuantities","name":"Width","value":0.25}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        let (st, v) = call(h, &format!(r#"{{"op":"delete_element","id":{wall}}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        assert_eq!(v["deleted"].as_array().unwrap().len(), 3, "wall, opening, door: {v}");
        let (st, v) = call(h, r#"{"op":"column","storey":"L1","name":"C1","at":[1,1],"width":0.3,"height":3}"#, &[]);
        assert_eq!(st, OK, "{v}");
        let col = v["id"].as_u64().unwrap();
        let (st, v) = call(h, &format!(r#"{{"op":"get","ids":[{slab},{wall}]}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        assert_eq!(v[0]["args"][2], "Floor");
        assert!(v[1].is_null());
        let (st, v) = call(h, &format!(r#"{{"op":"delete_element","id":{wall}}}"#), &[]);
        assert_eq!((st, v["error"]["code"].as_str()), (ERROR, Some("not_found")));
        let (st, v) = call(h, r#"{"op":"fly"}"#, &[]);
        assert_eq!((st, v["error"]["code"].as_str()), (ERROR, Some("unknown_op")));
        let (st, v) = call(h, &format!(r#"{{"op":"save","path":"{out}"}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        let (st, v) = call(h, &format!(r#"{{"op":"save","path":"{out}"}}"#), &[]);
        assert_eq!((st, v["error"]["code"].as_str()), (ERROR, Some("exists")));
        ifcnext_close(h);
        // read the result back through the ABI
        let r = CString::new(format!(r#"{{"op":"open","path":"{out}"}}"#)).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
        take(&mut j);
        let (st, v) = call(h, r#"{"op":"count","types":["IfcWall","IfcDoor","IfcOpeningElement"]}"#, &[]);
        assert_eq!((st, v["count"].as_u64()), (OK, Some(0)), "{v}");
        let (st, v) = call(h, &format!(r#"{{"op":"get","ids":[{col}]}}"#), &[]);
        assert_eq!((st, v[0]["type"].as_str()), (OK, Some("IFCCOLUMN")));
        ifcnext_close(h);
        // one call, in place
        let (st, v) = call(std::ptr::null(), &format!(r#"{{"op":"edit","path":"{out}","ops":[{{"op":"set_attribute","id":{slab},"attribute":"Description","value":"one call"}}]}}"#), &[]);
        assert_eq!(st, OK, "{v}");
        assert_eq!(v["saved"]["changed"], 1);
        assert!(std::fs::read_to_string(&out).unwrap().contains("'one call'"));
    }
}
