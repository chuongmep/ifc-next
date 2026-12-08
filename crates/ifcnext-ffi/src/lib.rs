//! Stable C ABI (see `include/ifcnext.h` and `docs/ABI.md`).
//!
//! The boundary is deliberately tiny: objects (models, writers, ...) are
//! created with `ifcnext_new`, and everything else is a JSON operation run
//! with `ifcnext_call` / `ifcnext_stream`. New features are new operation
//! names in [`ops`], so no binding ever has to change.

pub mod ops;

use serde_json::Value as Json;
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

pub const ABI_VERSION: u32 = 1;
pub const OK: i32 = 0;
pub const END: i32 = 1;
pub const ERROR: i32 = -1;
pub const PANIC: i32 = -2;

/// JSON text plus an optional binary side buffer.
#[derive(Default)]
pub struct Out {
    pub json: Vec<u8>,
    pub bin: Vec<u8>,
}

impl Out {
    pub fn json(v: Json) -> Out {
        Out { json: v.to_string().into_bytes(), bin: Vec::new() }
    }
    /// Pre-serialised JSON (hot paths avoid building a `Json` tree).
    pub fn raw(json: String) -> Out {
        Out { json: json.into_bytes(), bin: Vec::new() }
    }
}

#[derive(Debug)]
pub struct OpError {
    pub code: &'static str,
    pub message: String,
}

impl OpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> OpError {
        OpError { code, message: message.into() }
    }
    pub fn to_json(&self) -> Json {
        serde_json::json!({"error": {"code": self.code, "message": self.message}})
    }
}

impl From<ifcnext::Error> for OpError {
    fn from(e: ifcnext::Error) -> Self {
        OpError::new("ifc", e.to_string())
    }
}

pub type OpResult<T> = Result<T, OpError>;
pub type Records = Box<dyn Iterator<Item = OpResult<Out>> + Send>;

/// Anything a handle can point to.
pub trait Object: Send + Sync {
    fn describe(&self) -> Json;
    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<Out>;
    fn stream(self: Arc<Self>, op: &str, req: &Json, input: &[u8]) -> OpResult<Records>;
}

pub struct Handle(pub Arc<dyn Object>);
pub struct Stream(Records);

#[repr(C)]
pub struct Bytes {
    pub ptr: *mut u8,
    pub len: usize,
}

impl Bytes {
    const EMPTY: Bytes = Bytes { ptr: std::ptr::null_mut(), len: 0 };
    fn from_vec(v: Vec<u8>) -> Bytes {
        if v.is_empty() {
            return Bytes::EMPTY;
        }
        let b = Box::<[u8]>::from(v);
        let len = b.len();
        Bytes { ptr: Box::into_raw(b) as *mut u8, len }
    }
}

/// Parse the request and return (op, request).
pub fn parse_request(s: &str) -> OpResult<(String, Json)> {
    let v: Json = serde_json::from_str(s).map_err(|e| OpError::new("bad_request", format!("request is not JSON: {e}")))?;
    let op = v.get("op").and_then(Json::as_str).ok_or_else(|| OpError::new("bad_request", "missing \"op\""))?.to_string();
    Ok((op, v))
}

unsafe fn req_str<'a>(p: *const c_char) -> OpResult<&'a str> {
    if p.is_null() {
        return Err(OpError::new("bad_request", "request is NULL"));
    }
    CStr::from_ptr(p).to_str().map_err(|_| OpError::new("bad_request", "request is not UTF-8"))
}

unsafe fn input<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if p.is_null() || n == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(p, n)
    }
}

unsafe fn put(slot: *mut Bytes, v: Vec<u8>) {
    if !slot.is_null() {
        *slot = Bytes::from_vec(v);
    }
}

/// Run `f` at the boundary: panics and errors become status codes + JSON.
unsafe fn guard(out_json: *mut Bytes, out_bin: *mut Bytes, f: impl FnOnce() -> OpResult<Out>) -> i32 {
    put(out_json, Vec::new());
    put(out_bin, Vec::new());
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(o)) => {
            put(out_json, o.json);
            put(out_bin, o.bin);
            OK
        }
        Ok(Err(e)) => {
            put(out_json, e.to_json().to_string().into_bytes());
            ERROR
        }
        Err(p) => {
            let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            put(out_json, OpError::new("panic", msg).to_json().to_string().into_bytes());
            PANIC
        }
    }
}

#[no_mangle]
pub extern "C" fn ifcnext_abi_version() -> u32 {
    ABI_VERSION
}

/// # Safety
/// `request` must be a NUL-terminated string; `out` and `out_json` valid or NULL.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_new(request: *const c_char, out: *mut *mut Handle, out_json: *mut Bytes) -> i32 {
    if !out.is_null() {
        *out = std::ptr::null_mut();
    }
    guard(out_json, std::ptr::null_mut(), || {
        let (op, req) = parse_request(req_str(request)?)?;
        let obj = ops::new_object(&op, &req)?;
        let desc = obj.describe();
        if out.is_null() {
            return Err(OpError::new("bad_request", "out is NULL"));
        }
        *out = Box::into_raw(Box::new(Handle(obj)));
        Ok(Out::json(desc))
    })
}

/// # Safety
/// `handle` must come from `ifcnext_new` (or be NULL); pointers valid or NULL.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_call(handle: *const Handle, request: *const c_char, inp: *const u8, in_len: usize, out_json: *mut Bytes, out_bin: *mut Bytes) -> i32 {
    guard(out_json, out_bin, || {
        let (op, req) = parse_request(req_str(request)?)?;
        let data = input(inp, in_len);
        match handle.as_ref() {
            Some(h) => h.0.call(&op, &req, data),
            None => ops::call_static(&op, &req, data),
        }
    })
}

/// # Safety
/// As [`ifcnext_call`]; `out` receives a stream to close with `ifcnext_stream_close`.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_stream(handle: *const Handle, request: *const c_char, inp: *const u8, in_len: usize, out: *mut *mut Stream, out_json: *mut Bytes) -> i32 {
    if !out.is_null() {
        *out = std::ptr::null_mut();
    }
    guard(out_json, std::ptr::null_mut(), || {
        let (op, req) = parse_request(req_str(request)?)?;
        let h = handle.as_ref().ok_or_else(|| OpError::new("bad_request", "streams need a handle"))?;
        if out.is_null() {
            return Err(OpError::new("bad_request", "out is NULL"));
        }
        let records = h.0.clone().stream(&op, &req, input(inp, in_len))?;
        *out = Box::into_raw(Box::new(Stream(records)));
        Ok(Out::default())
    })
}

/// # Safety
/// `stream` must come from `ifcnext_stream`.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_next(stream: *mut Stream, out_json: *mut Bytes, out_bin: *mut Bytes) -> i32 {
    let Some(s) = stream.as_mut() else {
        put(out_json, OpError::new("bad_request", "stream is NULL").to_json().to_string().into_bytes());
        return ERROR;
    };
    let mut end = false;
    let r = guard(out_json, out_bin, || match s.0.next() {
        Some(r) => r,
        None => {
            end = true;
            Ok(Out::default())
        }
    });
    if r == OK && end {
        END
    } else {
        r
    }
}

/// # Safety
/// `stream` must come from `ifcnext_stream` (or be NULL) and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_stream_close(stream: *mut Stream) {
    if !stream.is_null() {
        drop(Box::from_raw(stream));
    }
}

/// # Safety
/// `handle` must come from `ifcnext_new` (or be NULL) and not be used
/// afterwards. Open streams keep the object alive on their own.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_close(handle: *mut Handle) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

/// # Safety
/// `b` must have been returned by this library and not freed before.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_free(b: Bytes) {
    if !b.ptr.is_null() && b.len > 0 {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(b.ptr, b.len)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    unsafe fn take(b: &mut Bytes) -> String {
        let s = if b.ptr.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(b.ptr, b.len)).into_owned() };
        ifcnext_free(std::mem::replace(b, Bytes::EMPTY));
        s
    }

    fn fixture() -> String {
        let p = std::env::temp_dir().join(format!("ifcnext_ffi_{}.ifc", std::process::id()));
        std::fs::write(&p, "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);\n#2=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'W2',$,$,$,$,$,$);\n#3=IFCSLAB('2aS3BCk291UvhgP2a6eflL',$,'S',$,$,$,$,$,$);\nENDSEC;\nEND-ISO-10303-21;\n").unwrap();
        p.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn roundtrip_through_the_c_abi() {
        unsafe {
            assert_eq!(ifcnext_abi_version(), ABI_VERSION);
            let (mut j, mut b) = (Bytes::EMPTY, Bytes::EMPTY);
            // stateless op
            let r = CString::new(r#"{"op":"version"}"#).unwrap();
            assert_eq!(ifcnext_call(std::ptr::null(), r.as_ptr(), std::ptr::null(), 0, &mut j, &mut b), OK);
            assert!(take(&mut j).contains("\"abi\":1"));
            // errors are JSON, not crashes
            let r = CString::new("not json").unwrap();
            assert_eq!(ifcnext_call(std::ptr::null(), r.as_ptr(), std::ptr::null(), 0, &mut j, &mut b), ERROR);
            assert!(take(&mut j).contains("bad_request"));
            let r = CString::new(r#"{"op":"open","path":"does/not/exist.ifc"}"#).unwrap();
            let mut h: *mut Handle = std::ptr::null_mut();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), ERROR);
            assert!(h.is_null());
            take(&mut j);
            // open + call + stream
            let path = fixture();
            let r = CString::new(format!(r#"{{"op":"open","path":"{path}"}}"#)).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
            let r = CString::new(r#"{"op":"info"}"#).unwrap();
            assert_eq!(ifcnext_call(h, r.as_ptr(), std::ptr::null(), 0, &mut j, &mut b), OK);
            let info: Json = serde_json::from_str(&take(&mut j)).unwrap();
            assert_eq!(info["entities"], 3);
            assert_eq!(info["schema"], "IFC4");
            let r = CString::new(r#"{"op":"entities","type":"IfcWall"}"#).unwrap();
            let mut s: *mut Stream = std::ptr::null_mut();
            assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut s, &mut j), OK);
            ifcnext_close(h); // the stream keeps the model alive
            let mut names = vec![];
            while ifcnext_next(s, &mut j, &mut b) == OK {
                let v: Json = serde_json::from_str(&take(&mut j)).unwrap();
                names.push(v["args"][2].as_str().unwrap().to_string());
            }
            assert_eq!(names, ["W1", "W2"]);
            ifcnext_stream_close(s);
            // element queries through the generic ops
            let path = fixture();
            let r = CString::new(format!(r#"{{"op":"open","path":"{path}"}}"#)).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK);
            take(&mut j);
            let r = CString::new(r#"{"op":"count","types":["IfcW*"]}"#).unwrap();
            assert_eq!(ifcnext_call(h, r.as_ptr(), std::ptr::null(), 0, &mut j, &mut b), OK);
            assert_eq!(take(&mut j), r#"{"count":2}"#);
            let r = CString::new(r#"{"op":"elements","where":["name=W2"],"select":["id","name"]}"#).unwrap();
            assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut s, &mut j), OK);
            assert_eq!(ifcnext_next(s, &mut j, &mut b), OK);
            assert_eq!(take(&mut j), r#"{"id":2,"name":"W2"}"#);
            assert_eq!(ifcnext_next(s, &mut j, &mut b), END);
            ifcnext_stream_close(s);
            let r = CString::new(r#"{"op":"elements","where":["bad"]}"#).unwrap();
            assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut s, &mut j), ERROR);
            assert!(take(&mut j).contains("bad_request"));
            ifcnext_close(h);
        }
    }
}
