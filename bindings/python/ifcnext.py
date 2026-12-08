"""ifcnext for Python: a ctypes wrapper over the frozen ifcnext C ABI.

`pip install ifcnext` ships the native library inside the wheel. Otherwise it is
looked up in IFCNEXT_LIB, then native/<os>-<arch>/ and this file's folder, then the
loader path.

    import ifcnext
    with ifcnext.open("model.ifc") as m:
        print(m.info()["schema"], m.count(types=["IfcWall"]))
        for rec in m.elements(types=["IfcWall"], select=["id", "name"]):
            print(rec)

    with ifcnext.Writer("new.ifc", units="mm") as w:     # create IFC files
        w.storey("Level 1", 0)
        w.wall([0, 0], [5000, 0], thickness=200, height=3000)

    with ifcnext.Editor("model.ifc") as e:               # edit existing files
        e.set_property(12, "Pset_WallCommon", "FireRating", "REI60")
        e.save("edited.ifc")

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


def _kw(ifc_class: str | None = None, **kw) -> dict:
    """Keyword arguments to request fields (`ifc_class` is sent as "class")."""
    if ifc_class is not None:
        kw["class"] = ifc_class
    return kw


class _Building:
    """Operations shared by writers and editors (`storey`, `wall`, `slab`, ...)."""

    call: Any

    def storey(self, name: str, elevation: float = 0.0, **kw) -> int:
        return self.call("storey", name=name, elevation=elevation, **kw)["id"]

    def material(self, name: str, color=None, **kw) -> int:
        return self.call("material", name=name, color=color, **kw)["id"]

    def type(self, ifc_class: str, name: str | None = None, **kw) -> int:  # noqa: A003
        return self.call("type", **_kw(ifc_class, name=name, **kw))["id"]

    def mesh(self, positions, indices, color=None) -> int:
        """A triangle mesh (flat x,y,z list and 0-based triangle indices); returns the geometry item."""
        return self.call("mesh", positions=list(positions), indices=list(indices), color=color)["item"]

    def extrusion(self, profile: dict, depth: float, position: dict | None = None, direction=None, color=None) -> int:
        return self.call("extrusion", profile=profile, depth=depth, position=position, direction=direction, color=color)["item"]

    def element(self, ifc_class: str, **kw) -> dict:
        """Any element in world coordinates: items, extrusions, meshes, placement, openings, ... -> {id, guid}."""
        return self.call("element", **_kw(ifc_class, **kw))

    def opening(self, host: int, **kw) -> dict:
        """Cut an opening into `host` (geometry as for element); `fill=` an element id or request."""
        return self.call("opening", host=host, **kw)

    def pset(self, element, name: str, properties: dict | None = None, quantities: dict | None = None):
        return self.call("pset", element=element, name=name, properties=properties, quantities=quantities)["id"]

    def wall(self, start, end, thickness: float, height: float, **kw) -> dict:
        """A straight wall; `openings=[{offset, width, height, sill?, kind?, name?, fill?}]` adds doors and windows."""
        return self.call("wall", start=list(start), end=list(end), thickness=thickness, height=height, **kw)

    def slab(self, thickness: float, rect=None, outline=None, **kw) -> dict:
        """A slab (or `ifc_class="IfcRoof"`, ...) from `rect=[x0,y0,x1,y1]` or `outline=[[x,y],...]`; top at `elevation`."""
        return self.call("slab", **_kw(kw.pop("ifc_class", None), thickness=thickness, rect=rect, outline=outline, **kw))

    def space(self, height: float, rect=None, outline=None, **kw) -> dict:
        return self.call("space", height=height, rect=rect, outline=outline, **kw)

    def column(self, at, height: float, **kw) -> dict:
        """`width=`/`depth=` (rectangle) or `diameter=`; `rotation=` in degrees."""
        return self.call("column", at=list(at), height=height, **kw)

    def beam(self, start, end, width: float, height: float, **kw) -> dict:
        return self.call("beam", start=list(start), end=list(end), width=width, height=height, **kw)

    def box(self, ifc_class: str, min, max, **kw) -> dict:  # noqa: A002 - field names
        """A box-shaped element (furniture, equipment, ...) from its min and max corners."""
        return self.call("box", **_kw(ifc_class, min=list(min), max=list(max), **kw))


class Writer(_Building, Handle):
    """Create an IFC file (`{"op":"writer.new"}`). Every method writes at once;
    `finish()` (or leaving the `with` block) completes the file.

        with ifcnext.Writer("flat.ifc", units="mm", project="Flat") as w:
            w.storey("Level 1", 0)
            w.wall([0, 0], [6000, 0], thickness=200, height=3000, external=True,
                   openings=[{"offset": 1000, "width": 900, "height": 2100},
                             {"offset": 3000, "width": 1500, "height": 1200, "sill": 900}])
            w.slab(rect=[0, 0, 6000, 4000], thickness=200)

    Lengths are in `units`; heights (base, elevation, sill, z of beam/box) are
    relative to the storey; building operations use the last storey unless
    `storey=` names another. Extra keyword arguments are request fields (name,
    material, type, color, psets, quantities, key, ...), see docs/ABI.md.
    """

    def __init__(self, path: str, schema: str = "IFC4", units: str = "m", **options):
        super().__init__(_req("writer.new", {"path": os.fspath(path), "schema": schema, "units": units, **options}))
        self.summary: dict | None = None

    def finish(self) -> dict:
        """Complete the file; returns the summary (counts and warnings)."""
        if self.summary is None:
            self.summary = self.call("finish")
        return self.summary

    def close(self) -> None:
        if self._h and self.summary is None:
            try:
                self.finish()
            except Error:
                pass
        super().close()


class Editor(_Building, Handle):
    """Edit an existing IFC file (`{"op":"editor.open"}`). Edits live in an
    overlay on the memory-mapped original until `save()`; untouched entities
    are copied byte for byte.

        with ifcnext.Editor("model.ifc") as e:
            e.set_attribute(wall_id, "Name", "W-01")
            e.set_property(wall_id, "Pset_WallCommon", "FireRating", "REI60")
            e.delete([door_id])
            e.wall([0, 0], [5000, 0], thickness=200, height=3000, storey="Level 1")
            e.save("edited.ifc")          # or e.save() to replace model.ifc atomically

    Elements are ids or GlobalIds. Building operations (wall, slab, ...) add to
    the file's storeys; coordinates are local to the storey. Closing without
    `save()` discards the edits.
    """

    def __init__(self, path: str):
        super().__init__(_req("editor.open", {"path": os.fspath(path)}))

    def set_attribute(self, id, attribute, value) -> dict:  # noqa: A002
        """`attribute` is a name (Name, Description, ObjectType, Tag, LongName, PredefinedType, ...) or an index."""
        return self.call("set_attribute", id=id, attribute=attribute, value=value)

    def set_attributes(self, id, attributes: dict) -> dict:  # noqa: A002
        return self.call("set_attribute", id=id, attributes=attributes)

    def set_property(self, element, pset: str, name: str, value) -> dict:
        """Change or add a property (the set is created when missing); `None` removes it."""
        return self.call("set_property", element=element, pset=pset, name=name, value=value)

    def set_properties(self, element, pset: str, properties: dict) -> dict:
        return self.call("set_property", element=element, pset=pset, properties=properties)

    def set_quantity(self, element, qto: str, name: str, value, kind: str | None = None) -> dict:
        args = {"element": element, "qto": qto, "name": name, "value": value}
        if kind is not None:
            args["kind"] = kind
        return self.call("set_quantity", **args)

    def set_quantities(self, element, qto: str, quantities: dict) -> dict:
        return self.call("set_quantity", element=element, qto=qto, quantities=quantities)

    def delete(self, ids) -> dict:
        """Delete elements (ids or GlobalIds) with their openings, fillings and parts."""
        if isinstance(ids, (int, str)):
            ids = [ids]
        return self.call("delete_element", ids=list(ids))

    def get(self, ids: list[int]) -> list[dict | None]:
        return self.call("get", ids=list(ids))

    def status(self) -> dict:
        return self.call("status")

    def save(self, path: str | None = None, overwrite: bool = False) -> dict:
        """Write the edited file to `path`, or atomically over the opened file."""
        if path is None:
            return self.call("save")
        return self.call("save", path=os.fspath(path), overwrite=overwrite)


def edit(path: str, ops: list[dict], output: str | None = None, overwrite: bool = False) -> dict:
    """Edit a file in one call: open, run `ops` (`{"op": "set_property", ...}`), save
    to `output` (default: in place, atomically). Nothing is written when an op fails."""
    args: dict = {"path": os.fspath(path), "ops": list(ops), "overwrite": overwrite}
    if output is not None:
        args["output"] = os.fspath(output)
    return call("edit", **args)


def create(path: str, ops: list[dict], **options) -> dict:
    """Write a whole IFC file in one call: writer options plus a list of
    operations (`{"op": "wall", ...}`). Returns {"summary", "results", "path"}.
    The file appears only when every operation succeeded."""
    return call("create", path=os.fspath(path), ops=list(ops), **options)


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
