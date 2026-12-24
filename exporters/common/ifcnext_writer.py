"""Minimal ctypes client for the ifcnext IFC writer (C ABI, docs/ABI.md "Writer").

Pure standard library (ctypes, json, struct), so it runs inside the Python of
Blender, Rhino 8, ArchiCAD's Python palette, FreeCAD, QGIS, ... Copy this file
next to your exporter script.

    from ifcnext_writer import IfcWriter
    with IfcWriter("out.ifc", schema="IFC4", units="m", project="House") as w:
        l0 = w.storey("Ground", 0.0)
        item = w.mesh(positions, indices, color=(0.8, 0.3, 0.2))   # flat lists
        w.element("IfcWall", name="W1", storey=l0, items=[item],
                  psets={"Pset_WallCommon": {"IsExternal": True}})

The library is found through, in order: the `lib` argument, the IFCNEXT_LIB
environment variable, this file's folder, then the system search path.
"""

import ctypes
import json
import os
import struct
import sys
from array import array

ABI_VERSION = 1


class Bytes(ctypes.Structure):
    _fields_ = [("ptr", ctypes.POINTER(ctypes.c_uint8)), ("len", ctypes.c_size_t)]


class IfcnextError(Exception):
    def __init__(self, code, message):
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


def _lib_names():
    if sys.platform == "win32":
        return ["ifcnext.dll"]
    if sys.platform == "darwin":
        return ["libifcnext.dylib"]
    return ["libifcnext.so"]


_LIB = None


def load(path=None):
    """Load (once) and return the native library."""
    global _LIB
    if _LIB is not None and path is None:
        return _LIB
    candidates = []
    if path:
        candidates.append(path)
    if os.environ.get("IFCNEXT_LIB"):
        candidates.append(os.environ["IFCNEXT_LIB"])
    here = os.path.dirname(os.path.abspath(__file__))
    candidates += [os.path.join(here, n) for n in _lib_names()] + _lib_names()
    errors = []
    for c in candidates:
        try:
            lib = ctypes.CDLL(c)
            break
        except OSError as e:
            errors.append(f"{c}: {e}")
    else:
        raise OSError("ifcnext library not found; set IFCNEXT_LIB. Tried:\n  " + "\n  ".join(errors))
    lib.ifcnext_abi_version.restype = ctypes.c_uint32
    lib.ifcnext_new.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(Bytes)]
    lib.ifcnext_new.restype = ctypes.c_int32
    lib.ifcnext_call.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(Bytes), ctypes.POINTER(Bytes)]
    lib.ifcnext_call.restype = ctypes.c_int32
    lib.ifcnext_close.argtypes = [ctypes.c_void_p]
    lib.ifcnext_close.restype = None
    lib.ifcnext_free.argtypes = [Bytes]
    lib.ifcnext_free.restype = None
    if lib.ifcnext_abi_version() != ABI_VERSION:
        raise OSError(f"ifcnext ABI {lib.ifcnext_abi_version()} != {ABI_VERSION}")
    _LIB = lib
    return lib


def _take(lib, b):
    if not b.ptr or b.len == 0:
        return b""
    data = ctypes.string_at(b.ptr, b.len)
    lib.ifcnext_free(b)
    return data


def _reply(lib, status, out_json, out_bin=None):
    text = _take(lib, out_json)
    if out_bin is not None:
        _take(lib, out_bin)
    value = json.loads(text) if text else {}
    if status < 0:
        err = value.get("error", {}) if isinstance(value, dict) else {}
        raise IfcnextError(err.get("code", "error"), err.get("message", text.decode("utf-8", "replace")))
    return value


def pack_mesh(positions, indices, float_type="f64"):
    """Binary mesh layout for the `mesh` op: floats then u32 indices, little endian."""
    pos = array("d" if float_type == "f64" else "f", positions)
    idx = array("I", indices)
    if sys.byteorder != "little":
        pos.byteswap()
        idx.byteswap()
    if idx.itemsize != 4:  # "I" is 4 bytes everywhere that matters; be safe
        return pos.tobytes() + struct.pack("<%dI" % len(indices), *indices)
    return pos.tobytes() + idx.tobytes()


class IfcWriter:
    """Streaming IFC writer. Every method writes immediately; call finish()
    (or use `with`) to complete the file. Until then `path` is not touched: when the
    `with` block raises, or after abort(), a file already there stays as it was."""

    def __init__(self, path, schema="IFC4", units="m", lib=None, **options):
        self._lib = load(lib)
        req = dict(op="writer.new", path=os.fspath(path), schema=schema, units=units, **options)
        h = ctypes.c_void_p()
        out = Bytes()
        status = self._lib.ifcnext_new(json.dumps(req).encode("utf-8"), ctypes.byref(h), ctypes.byref(out))
        self.info = _reply(self._lib, status, out)
        self._h = h
        self.summary = None

    def call(self, op, data=b"", **args):
        """Run one writer operation; returns the JSON reply."""
        if not self._h:
            raise IfcnextError("closed", "the writer is closed")
        req = dict(op=op, **{k: v for k, v in args.items() if v is not None})
        j, b = Bytes(), Bytes()
        buf = ctypes.create_string_buffer(bytes(data), len(data)) if data else None
        status = self._lib.ifcnext_call(self._h, json.dumps(req).encode("utf-8"), buf, len(data), ctypes.byref(j), ctypes.byref(b))
        return _reply(self._lib, status, j, b)

    def storey(self, name, elevation=0.0, **kw):
        return self.call("storey", name=name, elevation=elevation, **kw)["id"]

    def material(self, name, color=None, **kw):
        return self.call("material", name=name, color=list(color) if color else None, **kw)["id"]

    def type(self, ifc_class, name=None, **kw):
        return self.call("type", **{"class": ifc_class, "name": name}, **kw)["id"]

    def mesh(self, positions, indices, color=None, float_type="f64"):
        """positions: flat x,y,z list; indices: flat 0-based triangle list."""
        data = pack_mesh(positions, indices, float_type)
        return self.call("mesh", data, vertices=len(positions) // 3, triangles=len(indices) // 3,
                         float=float_type, color=list(color) if color else None)["item"]

    def extrusion(self, profile, depth, position=None, direction=None, color=None):
        return self.call("extrusion", profile=profile, depth=depth, position=position, direction=direction,
                         color=list(color) if color else None)["item"]

    def element(self, ifc_class, **kw):
        """Fields as in docs/ABI.md: name, storey, placement, items, type, material, color, psets, quantities, key, ..."""
        return self.call("element", **{"class": ifc_class}, **kw)

    def pset(self, element, name, properties=None, quantities=None):
        return self.call("pset", element=element, name=name, properties=properties, quantities=quantities)["id"]

    def finish(self):
        if self.summary is None and self._h:
            self.summary = self.call("finish")
        return self.summary

    def close(self):
        """Complete the file (see finish) and release the writer."""
        try:
            self.finish()
        finally:
            self.abort()

    def abort(self):
        """Release the writer without completing the file: nothing is written to `path`
        (unless finish() already did)."""
        h, self._h = getattr(self, "_h", None), None
        if h:
            self._lib.ifcnext_close(h)

    def __enter__(self):
        return self

    def __exit__(self, exc_type, *exc):
        if exc_type is None:
            self.close()
        else:
            self.abort()  # never publish a partial file; the exception propagates

    def __del__(self):
        # only release: a garbage-collected writer must never publish a partial file
        try:
            self.abort()
        except Exception:
            pass
