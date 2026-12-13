//! Stable C ABI (see `include/ifcnext.h` and `docs/ABI.md`).
//!
//! The boundary is deliberately tiny: objects (models, writers, ...) are
//! created with `ifcnext_new`, and everything else is a JSON operation run
//! with `ifcnext_call` / `ifcnext_stream`. New features are new operation
//! names in [`ops`], so no binding ever has to change.
//!
//! Logging: the shared logger of `ifcnext_ops::log` is installed on the first
//! call (configured by `IFCNEXT_LOG` / `IFCNEXT_LOG_FILE`, quiet without
//! them); the static operations `log` and `diagnostics` reach it.

#[cfg(test)]
mod write_tests;

#[cfg(test)]
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const OK: i32 = 0;
pub const END: i32 = 1;
pub const ERROR: i32 = -1;
pub const PANIC: i32 = -2;

pub use ifcnext_ops::{ops, parse_request, ErrorCode, Object, OpError, OpResult, Out, Records, ABI_VERSION};

/// What `ifcnext_new` hands out: an opaque token, never a pointer to memory.
///
/// Handles and streams live in a registry keyed by a number that is never
/// reused (see [`Registry`]); the host's pointer is that number. A call looks
/// the object up and holds a reference to it for as long as it runs, so
/// `ifcnext_close` from another thread while a call is in flight cannot free
/// it under that call (the last call out releases it), and a handle used after
/// `ifcnext_close` (or a stray value) is a `bad_handle` error, not undefined
/// behaviour. See docs/ABI.md, "Threads and closing".
pub enum Handle {}
/// An opaque stream token (see [`Handle`]).
pub enum Stream {}

/// One record source shared by every thread iterating the same stream:
/// `ifcnext_next` takes the lock, so concurrent calls get records one at a time.
type SharedRecords = Arc<Mutex<Records>>;

/// Objects by token. Tokens count up from one shared counter and are never
/// reused (a 64-bit host would need 2^64 opens to wrap), so a stale token
/// finds nothing.
struct Registry<T: ?Sized> {
    map: Mutex<BTreeMap<usize, Arc<T>>>,
}

static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

impl<T: ?Sized> Registry<T> {
    const fn new() -> Self {
        Registry { map: Mutex::new(BTreeMap::new()) }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<usize, Arc<T>>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn insert(&self, v: Arc<T>) -> usize {
        // step by 8 so a token never looks like a misaligned pointer to a host's debugger
        let t = NEXT_TOKEN.fetch_add(8, Ordering::Relaxed);
        self.lock().insert(t, v);
        t
    }

    fn get(&self, token: usize) -> Option<Arc<T>> {
        self.lock().get(&token).cloned()
    }

    fn remove(&self, token: usize) -> Option<Arc<T>> {
        self.lock().remove(&token)
    }
}

static HANDLES: Registry<dyn Object> = Registry::new();
static STREAMS: Registry<Mutex<Records>> = Registry::new();

pub(crate) fn register_handle(obj: Arc<dyn Object>) -> *mut Handle {
    HANDLES.insert(obj) as *mut Handle
}

pub(crate) fn register_stream(records: Records) -> *mut Stream {
    let shared: SharedRecords = Arc::new(Mutex::new(records));
    STREAMS.insert(shared) as *mut Stream
}

fn bad_handle(what: &str) -> OpError {
    OpError::new(ErrorCode::BadHandle, format!("the {what} is closed (or was never opened)"))
}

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

unsafe fn req_str<'a>(p: *const c_char) -> OpResult<&'a str> {
    if p.is_null() {
        return Err(OpError::new(ErrorCode::BadRequest, "request is NULL"));
    }
    CStr::from_ptr(p).to_str().map_err(|_| OpError::new(ErrorCode::BadRequest, "request is not UTF-8"))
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

/// Keep the library loaded until the process ends. The engine runs a worker
/// thread pool (rayon) whose idle threads wait inside this library; a host that
/// unloads it at exit (FreeLibrary from Node's koffi, .NET, ...) would leave them
/// running unmapped code and crash the process with an access violation.
#[cfg(windows)]
fn pin_library() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        extern "system" {
            fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut std::ffi::c_void) -> i32;
        }
        const PIN: u32 = 0x1; // GET_MODULE_HANDLE_EX_FLAG_PIN
        const FROM_ADDRESS: u32 = 0x4; // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
        let mut module = std::ptr::null_mut();
        // SAFETY: the address names a function of this module; `module` is a valid out pointer.
        unsafe { GetModuleHandleExW(PIN | FROM_ADDRESS, pin_library as *const u16, &mut module) };
    });
}
#[cfg(not(windows))]
fn pin_library() {}

/// Install the shared logger (once) on the first entry into the library.
fn init_logging() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        ifcnext_ops::log::set_host("c-abi");
        ifcnext_ops::log::init();
    });
}

/// Parse `request` and run `f` on it as operation `op`, logged (see `ifcnext_ops::log::traced`).
unsafe fn run<T>(request: *const c_char, f: impl FnOnce(&str, &serde_json::Value) -> OpResult<T>) -> OpResult<T> {
    let (op, req) = match req_str(request).and_then(parse_request) {
        Ok(x) => x,
        Err(e) => {
            ifcnext_ops::log::op_failed("request", &e);
            return Err(e);
        }
    };
    ifcnext_ops::log::traced(&op, || f(&op, &req))
}

/// Run `f` at the boundary: panics and errors become status codes + JSON.
unsafe fn guard(out_json: *mut Bytes, out_bin: *mut Bytes, f: impl FnOnce() -> OpResult<Out>) -> i32 {
    pin_library();
    init_logging();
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
            let msg = ifcnext_ops::panic_message(p.as_ref());
            if !ifcnext_ops::log::take_panic_logged() {
                ifcnext_ops::log::panicked("a call", &msg);
            }
            put(out_json, OpError::new(ErrorCode::Panic, msg).to_json().to_string().into_bytes());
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
        let obj = run(request, ops::new_object)?;
        let desc = obj.describe();
        if out.is_null() {
            return Err(OpError::new(ErrorCode::BadRequest, "out is NULL"));
        }
        *out = register_handle(obj);
        Ok(Out::json(desc))
    })
}

/// # Safety
/// `handle` must come from `ifcnext_new` (or be NULL); pointers valid or NULL.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_call(handle: *const Handle, request: *const c_char, inp: *const u8, in_len: usize, out_json: *mut Bytes, out_bin: *mut Bytes) -> i32 {
    guard(out_json, out_bin, || {
        run(request, |op, req| {
            let data = input(inp, in_len);
            if handle.is_null() {
                return ops::call_static(op, req, data);
            }
            // the reference keeps the object alive through a concurrent close
            let h = HANDLES.get(handle as usize).ok_or_else(|| bad_handle("handle"))?;
            h.call(op, req, data)
        })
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
        run(request, |op, req| {
            if handle.is_null() {
                return Err(OpError::new(ErrorCode::BadRequest, "streams need a handle"));
            }
            let h = HANDLES.get(handle as usize).ok_or_else(|| bad_handle("handle"))?;
            if out.is_null() {
                return Err(OpError::new(ErrorCode::BadRequest, "out is NULL"));
            }
            let records = h.stream(op, req, input(inp, in_len))?;
            *out = register_stream(ifcnext_ops::log::traced_records(op, records));
            Ok(Out::default())
        })
    })
}

/// # Safety
/// `stream` must come from `ifcnext_stream`; a closed stream is a
/// `bad_handle` error. Threads may share a stream: each call takes the next record.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_next(stream: *mut Stream, out_json: *mut Bytes, out_bin: *mut Bytes) -> i32 {
    if stream.is_null() {
        put(out_json, OpError::new(ErrorCode::BadRequest, "stream is NULL").to_json().to_string().into_bytes());
        put(out_bin, Vec::new());
        return ERROR;
    }
    let mut end = false;
    let r = guard(out_json, out_bin, || {
        // the reference keeps the records alive through a concurrent close;
        // the lock serialises threads that share the stream
        let s = STREAMS.get(stream as usize).ok_or_else(|| bad_handle("stream"))?;
        let mut records = s.lock().unwrap_or_else(|p| p.into_inner());
        match records.next() {
            Some(r) => r,
            None => {
                end = true;
                Ok(Out::default())
            }
        }
    });
    if r == OK && end {
        END
    } else {
        r
    }
}

/// # Safety
/// `stream` must come from `ifcnext_stream` (or be NULL). Closing twice, or
/// while another thread is in `ifcnext_next`, is safe: the records are freed
/// when the last call using them returns; later calls get `bad_handle`.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_stream_close(stream: *mut Stream) {
    if !stream.is_null() {
        // a panic while dropping must not unwind into the host
        let _ = catch_unwind(AssertUnwindSafe(|| drop(STREAMS.remove(stream as usize))));
    }
}

/// Release an object. Closing reports nothing: a writer's file is completed
/// only by the `finish` operation, whose reply carries any error; a writer
/// closed without a successful `finish` leaves no file (see docs/ABI.md).
///
/// # Safety
/// `handle` must come from `ifcnext_new` (or be NULL). Open streams keep the
/// object alive on their own, and so does a call in flight on another thread:
/// the object is freed when the last of them ends. Later calls with the
/// handle get `bad_handle`; closing twice does nothing.
#[no_mangle]
pub unsafe extern "C" fn ifcnext_close(handle: *mut Handle) {
    if !handle.is_null() {
        // a panic while dropping must not unwind into the host
        let _ = catch_unwind(AssertUnwindSafe(|| drop(HANDLES.remove(handle as usize))));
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
        // one file per call: tests run in parallel
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("ifcnext_ffi_{}_{n}.ifc", std::process::id()));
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
            // a list as one string is honoured (it used to be ignored: every element counted)
            let r = CString::new(r#"{"op":"count","types":"IfcWall"}"#).unwrap();
            assert_eq!(ifcnext_call(h, r.as_ptr(), std::ptr::null(), 0, &mut j, &mut b), OK);
            assert_eq!(take(&mut j), r#"{"count":2}"#);
            let r = CString::new(r#"{"op":"count","types":[1]}"#).unwrap();
            assert_eq!(ifcnext_call(h, r.as_ptr(), std::ptr::null(), 0, &mut j, &mut b), ERROR);
            assert!(take(&mut j).contains("bad_request"));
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

    unsafe fn call(h: *const Handle, req: &str, input: &[u8]) -> (i32, String) {
        let (mut j, mut b) = (Bytes::EMPTY, Bytes::EMPTY);
        let r = CString::new(req).unwrap();
        let st = ifcnext_call(h, r.as_ptr(), input.as_ptr(), input.len(), &mut j, &mut b);
        take(&mut b);
        (st, take(&mut j))
    }

    unsafe fn open_stream(req: &str) -> *mut Handle {
        let mut j = Bytes::EMPTY;
        let mut h: *mut Handle = std::ptr::null_mut();
        let r = CString::new(req).unwrap();
        assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), OK, "{}", take(&mut j));
        h
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn open_from_bytes_in_pieces() {
        let data = std::fs::read(fixture()).unwrap();
        for (bytes, piece) in [(data.clone(), 7), (data.clone(), 1 << 20), (gzip(&data), 1), (gzip(&data), 5)] {
            unsafe {
                let h = open_stream(&format!(r#"{{"op":"open.stream","size":{},"name":"s3://bucket/model.ifc"}}"#, bytes.len()));
                // not usable before finish
                let (st, js) = call(h, r#"{"op":"info"}"#, &[]);
                assert_eq!(st, ERROR);
                assert!(js.contains("still loading"), "{js}");
                for p in bytes.chunks(piece) {
                    let (st, js) = call(h, r#"{"op":"append"}"#, p);
                    assert_eq!(st, OK, "{js}");
                }
                let (st, js) = call(h, r#"{"op":"finish"}"#, &[]);
                assert_eq!(st, OK, "{js}");
                assert!(js.contains("s3://bucket/model.ifc") && js.contains("\"entities\":3"), "{js}");
                assert_eq!(call(h, r#"{"op":"count","types":["IfcWall"]}"#, &[]), (OK, r#"{"count":2}"#.to_string()));
                // the stream outlives the handle, as for a model opened from a file
                let r = CString::new(r#"{"op":"entities","type":"IfcSlab"}"#).unwrap();
                let (mut j, mut b) = (Bytes::EMPTY, Bytes::EMPTY);
                let mut s: *mut Stream = std::ptr::null_mut();
                assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut s, &mut j), OK);
                let (st, js) = call(h, r#"{"op":"append"}"#, b"x");
                assert_eq!(st, ERROR);
                assert!(js.contains("already loaded"), "{js}");
                ifcnext_close(h);
                assert_eq!(ifcnext_next(s, &mut j, &mut b), OK);
                assert!(take(&mut j).contains("IFCSLAB"));
                assert_eq!(ifcnext_next(s, &mut j, &mut b), END);
                ifcnext_stream_close(s);
            }
        }
    }

    #[test]
    fn open_from_bad_bytes_fails_cleanly() {
        unsafe {
            let data = gzip(std::fs::read(fixture()).unwrap().as_slice());
            // a gzip stream cut short
            let h = open_stream(r#"{"op":"open.stream"}"#);
            assert_eq!(call(h, r#"{"op":"append"}"#, &data[..data.len() / 2]).0, OK);
            let (st, js) = call(h, r#"{"op":"finish"}"#, &[]);
            assert_eq!(st, ERROR);
            assert!(js.contains("gzip"), "{js}");
            ifcnext_close(h);
            // a damaged gzip stream (inflated on the worker thread): the error
            // comes back from a later append or from finish, never a hang
            let mut bad = data.clone();
            for b in &mut bad[12..40] {
                *b ^= 0x5a;
            }
            let h = open_stream(r#"{"op":"open.stream"}"#);
            let mut st = OK;
            for piece in bad.chunks(3) {
                st = call(h, r#"{"op":"append"}"#, piece).0;
                if st != OK {
                    break;
                }
            }
            if st == OK {
                st = call(h, r#"{"op":"finish"}"#, &[]).0;
            }
            assert_eq!(st, ERROR);
            ifcnext_close(h);
            // closed while still loading: the worker is let go
            let h = open_stream(r#"{"op":"open.stream"}"#);
            assert_eq!(call(h, r#"{"op":"append"}"#, &data[..10]).0, OK);
            ifcnext_close(h);
            // not IFC at all
            let h = open_stream(r#"{"op":"open.stream"}"#);
            call(h, r#"{"op":"append"}"#, b"hello world");
            let (st, js) = call(h, r#"{"op":"finish"}"#, &[]);
            assert_eq!(st, ERROR);
            assert!(js.contains("\"code\":\"ifc\""), "{js}");
            ifcnext_close(h);
        }
    }

    #[test]
    fn logging_and_diagnostics_through_the_c_abi() {
        unsafe {
            // the two static operations are listed
            let (st, js) = call(std::ptr::null(), r#"{"op":"version"}"#, &[]);
            assert_eq!(st, OK);
            let v: Json = serde_json::from_str(&js).unwrap();
            for op in ["log", "diagnostics"] {
                assert!(v["static_ops"].as_array().unwrap().iter().any(|o| o == op), "{v}");
            }
            // keep debug records; a failed open is then in the report, with its operation
            let (st, js) = call(std::ptr::null(), r#"{"op":"log","level":"debug"}"#, &[]);
            assert_eq!(st, OK, "{js}");
            let seq = serde_json::from_str::<Json>(&js).unwrap()["seq"].as_u64().unwrap();
            let mut j = Bytes::EMPTY;
            let mut h: *mut Handle = std::ptr::null_mut();
            let r = CString::new(r#"{"op":"open","path":"does/not/exist-ffi.ifc"}"#).unwrap();
            assert_eq!(ifcnext_new(r.as_ptr(), &mut h, &mut j), ERROR);
            take(&mut j);
            let (st, js) = call(std::ptr::null(), &format!(r#"{{"op":"log","since":{seq}}}"#), &[]);
            assert_eq!(st, OK);
            let recs = serde_json::from_str::<Json>(&js).unwrap()["records"].clone();
            // (other tests run meanwhile: their records are in too)
            let failed = recs.as_array().unwrap().iter().find(|r| r["target"] == "ifcnext::op" && r["op"] == "open" && r["message"].as_str().unwrap().contains("exist-ffi.ifc")).unwrap_or_else(|| panic!("{recs}"));
            assert_eq!(failed["level"], "error", "{failed}");
            assert!(recs.as_array().unwrap().iter().any(|r| r["op"] == "open" && r["message"] == "open started"), "{recs}");
            let (st, js) = call(std::ptr::null(), r#"{"op":"diagnostics","recent":50}"#, &[]);
            assert_eq!(st, OK, "{js}");
            let d: Json = serde_json::from_str(&js).unwrap();
            assert_eq!(d["host"], "c-abi");
            assert_eq!(d["abi"], ABI_VERSION);
            assert!(d["recent"].as_array().unwrap().len() <= 50 && d["last_error"]["level"] == "error", "{d}");
            // bad values are bad requests
            let (st, js) = call(std::ptr::null(), r#"{"op":"log","level":"loud"}"#, &[]);
            assert_eq!(st, ERROR);
            assert!(js.contains("bad_request"), "{js}");
            assert_eq!(call(std::ptr::null(), r#"{"op":"log","level":"warn"}"#, &[]).0, OK);
        }
    }

    #[test]
    fn closed_and_stray_handles_are_errors() {
        unsafe {
            let path = fixture();
            let h = open_stream(&format!(r#"{{"op":"open","path":"{path}"}}"#));
            let r = CString::new(r#"{"op":"entities"}"#).unwrap();
            let (mut j, mut b) = (Bytes::EMPTY, Bytes::EMPTY);
            let mut s: *mut Stream = std::ptr::null_mut();
            assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut s, &mut j), OK);
            ifcnext_close(h);
            ifcnext_close(h); // twice: nothing happens
            let (st, js) = call(h, r#"{"op":"info"}"#, &[]);
            assert_eq!(st, ERROR);
            assert!(js.contains("bad_handle"), "{js}");
            assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut std::ptr::null_mut(), &mut j), ERROR);
            assert!(take(&mut j).contains("bad_handle"));
            let (st, js) = call(0xdead_0000 as *const Handle, r#"{"op":"info"}"#, &[]);
            assert_eq!(st, ERROR);
            assert!(js.contains("bad_handle"), "{js}");
            assert_eq!(ifcnext_next(s, &mut j, &mut b), OK);
            take(&mut j);
            ifcnext_stream_close(s);
            ifcnext_stream_close(s);
            assert_eq!(ifcnext_next(s, &mut j, &mut b), ERROR);
            assert!(take(&mut j).contains("bad_handle"));
        }
    }

    #[test]
    fn threads_share_a_stream_and_close_while_calls_run() {
        // many records, so the threads overlap
        let mut data = String::from("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n");
        for i in 1..=4000 {
            data.push_str(&format!("#{i}=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'W{i}',$,$,$,$,$,$);\n"));
        }
        data.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        let p = std::env::temp_dir().join(format!("ifcnext_ffi_threads_{}.ifc", std::process::id()));
        std::fs::write(&p, data).unwrap();
        let path = p.to_string_lossy().replace('\\', "/");
        for _ in 0..5 {
            unsafe {
                let h = open_stream(&format!(r#"{{"op":"open","path":"{path}"}}"#)) as usize;
                let r = CString::new(r#"{"op":"entities"}"#).unwrap();
                let mut j = Bytes::EMPTY;
                let mut s: *mut Stream = std::ptr::null_mut();
                assert_eq!(ifcnext_stream(h as *const Handle, r.as_ptr(), std::ptr::null(), 0, &mut s, &mut j), OK);
                let s = s as usize;
                // two readers of one stream: every record exactly once
                let readers: Vec<_> = (0..2)
                    .map(|_| {
                        std::thread::spawn(move || {
                            let mut n = 0usize;
                            let (mut j, mut b) = (Bytes::EMPTY, Bytes::EMPTY);
                            while ifcnext_next(s as *mut Stream, &mut j, &mut b) == OK {
                                take(&mut j);
                                n += 1;
                            }
                            take(&mut j);
                            n
                        })
                    })
                    .collect();
                // a caller racing the close: OK until closed, then bad_handle
                let caller = std::thread::spawn(move || loop {
                    let (st, js) = call(h as *const Handle, r#"{"op":"count"}"#, &[]);
                    if st != OK {
                        assert!(js.contains("bad_handle"), "{js}");
                        break;
                    }
                });
                std::thread::sleep(std::time::Duration::from_millis(5));
                ifcnext_close(h as *mut Handle);
                caller.join().unwrap();
                let total: usize = readers.into_iter().map(|t| t.join().unwrap()).sum();
                assert_eq!(total, 4000);
                // closing a stream while another thread reads it
                let mut s2: *mut Stream = std::ptr::null_mut();
                let h = open_stream(&format!(r#"{{"op":"open","path":"{path}"}}"#));
                assert_eq!(ifcnext_stream(h, r.as_ptr(), std::ptr::null(), 0, &mut s2, &mut j), OK);
                ifcnext_close(h);
                let s2 = s2 as usize;
                let reader = std::thread::spawn(move || {
                    let (mut j, mut b) = (Bytes::EMPTY, Bytes::EMPTY);
                    while ifcnext_next(s2 as *mut Stream, &mut j, &mut b) == OK {
                        take(&mut j);
                    }
                    take(&mut j);
                });
                ifcnext_stream_close(s2 as *mut Stream);
                reader.join().unwrap();
                ifcnext_stream_close(s as *mut Stream);
            }
        }
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_failed_finish_says_so_afterwards() {
        unsafe {
            let h = open_stream(r#"{"op":"open.stream"}"#);
            call(h, r#"{"op":"append"}"#, b"hello world");
            assert_eq!(call(h, r#"{"op":"finish"}"#, &[]).0, ERROR);
            for op in [r#"{"op":"info"}"#, r#"{"op":"finish"}"#, r#"{"op":"append"}"#] {
                let (st, js) = call(h, op, &[]);
                assert_eq!(st, ERROR);
                assert!(js.contains("loading the model failed"), "{js}");
            }
            ifcnext_close(h);
        }
    }

    #[test]
    fn open_a_gzip_file_by_path() {
        unsafe {
            let p = std::env::temp_dir().join(format!("ifcnext_ffi_{}.ifc.gz", std::process::id()));
            std::fs::write(&p, gzip(&std::fs::read(fixture()).unwrap())).unwrap();
            let path = p.to_string_lossy().replace('\\', "/");
            let h = open_stream(&format!(r#"{{"op":"open","path":"{path}"}}"#));
            assert_eq!(call(h, r#"{"op":"count"}"#, &[]), (OK, r#"{"count":3}"#.to_string()));
            ifcnext_close(h);
            let _ = std::fs::remove_file(p);
        }
    }
}
