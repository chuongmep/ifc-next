"""ifcnext for Python: a ctypes wrapper over the frozen ifcnext C ABI.

`pip install ifcnext` ships the native library inside the wheel. Otherwise it is
looked up in IFCNEXT_LIB, then native/<os>-<arch>/ and this file's folder, then the
loader path.

    import ifcnext
    with ifcnext.open("model.ifc") as m:
        print(m.info()["schema"], m.count(types=["IfcWall"]))
        for rec in m.elements(types=["IfcWall"], select=["id", "name"]):
            print(rec)

Every feature is a JSON operation (see docs/ABI.md): `m.call("op", **args)` and
`m.stream("op", **args)` reach operations this file does not know about.
"""
from __future__ import annotations

import ctypes as C
import json
import os
import sys
from typing import Any, Iterator

ABI_VERSION = 1
OK, END, ERROR, PANIC = 0, 1, -1, -2


class Error(Exception):
    """An operation failed; `code` is the ABI error code (bad_request, io, ifc, ...)."""

    def __init__(self, code: str, message: str):
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


class _Bytes(C.Structure):
    _fields_ = [("ptr", C.POINTER(C.c_uint8)), ("len", C.c_size_t)]


def _lib_names() -> list[str]:
    if sys.platform == "win32":
        return ["ifcnext.dll"]
    if sys.platform == "darwin":
        return ["libifcnext.dylib"]
    return ["libifcnext.so"]


def _rid() -> str:
    """<os>-<arch> of this process, e.g. win-x64, linux-arm64, osx-arm64."""
    import platform

    osn = "win" if sys.platform == "win32" else "osx" if sys.platform == "darwin" else "linux"
    m = platform.machine().lower()
    arch = "arm64" if m in ("arm64", "aarch64") else "x64"
    return f"{osn}-{arch}"


def _load() -> C.CDLL:
    path = os.environ.get("IFCNEXT_LIB")
    candidates = [path] if path else []
    here = os.path.dirname(os.path.abspath(__file__))
    candidates += [os.path.join(here, "native", _rid(), n) for n in _lib_names()]
    candidates += [os.path.join(here, n) for n in _lib_names()] + _lib_names()
    err = None
    for c in candidates:
        try:
            lib = C.CDLL(c)
            break
        except OSError as e:
            err = e
    else:
        raise OSError(f"cannot load the ifcnext library (set IFCNEXT_LIB): {err}")
    H, S, B = C.c_void_p, C.c_void_p, C.POINTER(_Bytes)
    sig = {
        "ifcnext_abi_version": (C.c_uint32, []),
        "ifcnext_new": (C.c_int32, [C.c_char_p, C.POINTER(H), B]),
        "ifcnext_call": (C.c_int32, [H, C.c_char_p, C.c_void_p, C.c_size_t, B, B]),
        "ifcnext_stream": (C.c_int32, [H, C.c_char_p, C.c_void_p, C.c_size_t, C.POINTER(S), B]),
        "ifcnext_next": (C.c_int32, [S, B, B]),
        "ifcnext_stream_close": (None, [S]),
        "ifcnext_close": (None, [H]),
        "ifcnext_free": (None, [_Bytes]),
    }
    for name, (res, args) in sig.items():
        f = getattr(lib, name)
        f.restype, f.argtypes = res, args
    v = lib.ifcnext_abi_version()
    if v != ABI_VERSION:
        raise OSError(f"ifcnext ABI {v} loaded, binding expects {ABI_VERSION}")
    return lib


_lib = _load()


def _take(b: _Bytes) -> bytes:
    """Copy a returned buffer into Python and free it."""
    data = C.string_at(b.ptr, b.len) if b.ptr and b.len else b""
    _lib.ifcnext_free(b)
    return data


def _check(status: int, js: bytes) -> Any:
    doc = json.loads(js) if js else None
    if status < 0:
        e = (doc or {}).get("error", {}) if isinstance(doc, dict) else {}
        raise Error(e.get("code", "panic" if status == PANIC else "error"), e.get("message", f"status {status}"))
    return doc


def _req(op: str, args: dict) -> bytes:
    return json.dumps({"op": op, **{k: v for k, v in args.items() if v is not None}}).encode()


def _in(data: bytes | None):
    return (data, len(data)) if data else (None, 0)


class Handle:
    """Any ABI object (model, writer, ...). Generic `call` / `stream`."""

    def __init__(self, request: bytes):
        h, j = C.c_void_p(), _Bytes()
        st = _lib.ifcnext_new(request, C.byref(h), C.byref(j))
        self.description = _check(st, _take(j))
        self._h = h

    def call_raw(self, op: str, data: bytes | None = None, **args) -> tuple[Any, bytes]:
        """Run an operation; returns (json, binary side buffer)."""
        j, b = _Bytes(), _Bytes()
        p, n = _in(data)
        st = _lib.ifcnext_call(self._live(), _req(op, args), p, n, C.byref(j), C.byref(b))
        js, bin_ = _take(j), _take(b)
        return _check(st, js), bin_

    def call(self, op: str, data: bytes | None = None, **args) -> Any:
        return self.call_raw(op, data, **args)[0]

    def stream(self, op: str, data: bytes | None = None, **args) -> Iterator[Any]:
        """Run a streaming operation; yields one JSON record at a time."""
        return (doc for doc, _ in self.stream_raw(op, data, **args))

    def stream_raw(self, op: str, data: bytes | None = None, **args) -> Iterator[tuple[Any, bytes]]:
        s, j = C.c_void_p(), _Bytes()
        p, n = _in(data)
        st = _lib.ifcnext_stream(self._live(), _req(op, args), p, n, C.byref(s), C.byref(j))
        _check(st, _take(j))  # errors in the request are raised here, eagerly
        return _records(s)

    def close(self) -> None:
        if self._h:
            _lib.ifcnext_close(self._h)
            self._h = None

    def _live(self):
        if not self._h:
            raise Error("closed", "handle is closed")
        return self._h

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass


class _Records:
    """Iterator over a stream; closes it when exhausted, on error, or when dropped."""

    def __init__(self, s: C.c_void_p):
        self._s = s

    def __iter__(self):
        return self

    def __next__(self) -> tuple[Any, bytes]:
        if not self._s:
            raise StopIteration
        j, b = _Bytes(), _Bytes()
        st = _lib.ifcnext_next(self._s, C.byref(j), C.byref(b))
        js, bin_ = _take(j), _take(b)
        if st == END:
            self.close()
            raise StopIteration
        try:
            return _check(st, js), bin_
        except Error:
            self.close()
            raise

    def close(self) -> None:
        if self._s:
            _lib.ifcnext_stream_close(self._s)
            self._s = None

    def __del__(self):
        self.close()


def _records(s: C.c_void_p) -> "_Records":
    return _Records(s)


class Model(Handle):
    """A read-only IFC model (`{"op":"open"}`)."""

    def __init__(self, path: str):
        super().__init__(_req("open", {"path": os.fspath(path)}))

    def info(self) -> dict:
        return self.call("info")

    def count(self, types: list[str] | None = None, where: list[str] | None = None) -> int:
        return self.call("count", types=types, where=where)["count"]

    def get(self, ids: list[int]) -> list[dict | None]:
        return self.call("get", ids=list(ids))

    def elements(self, types=None, where=None, select=None, limit=None) -> Iterator[dict]:
        return self.stream("elements", types=types, where=where, select=select, limit=limit)

    def entities(self, type: str | None = None) -> Iterator[dict]:
        return self.stream("entities", type=type)


def open(path: str) -> Model:  # noqa: A001 - mirrors the op name
    return Model(path)


def call(op: str, data: bytes | None = None, **args) -> Any:
    """A stateless operation (no handle), e.g. call("version")."""
    j, b = _Bytes(), _Bytes()
    p, n = _in(data)
    st = _lib.ifcnext_call(None, _req(op, args), p, n, C.byref(j), C.byref(b))
    js = _take(j)
    _take(b)
    return _check(st, js)


def version() -> dict:
    return call("version")
