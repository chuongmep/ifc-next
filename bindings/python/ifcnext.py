"""ifcnext for Python: a ctypes wrapper over the frozen ifcnext C ABI.

`pip install ifcnext` ships the native library inside the wheel. It is loaded from
IFCNEXT_LIB, else native/<rid>/ (win-x64, linux-arm64, linux-musl-x64, osx-arm64, ...)
or this file's folder; never from the current directory or the loader path.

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

Typing: every reply is a plain `dict` (or list of dicts) decoded from JSON. The
`TypedDict` classes below (`ModelInfo`, `ElementRecord`, `ElementResult`, ...) only
describe their keys for IDE completion and type checkers; the keyword options of the
building operations are described by `WallOptions`, `SlabOptions`, ... (`Unpack[...]`).
Extra keyword arguments not listed there are still sent as request fields at runtime.
"""
from __future__ import annotations

import collections
import ctypes as C
import json
import os
import sys
import threading
from typing import TYPE_CHECKING, Any, Dict, Iterable, Iterator, List, Literal, Mapping, Optional, Sequence, TypedDict, Union

if TYPE_CHECKING:  # for type checkers only: no runtime dependency on typing_extensions
    if sys.version_info >= (3, 11):
        from typing import NotRequired, Unpack
    else:
        from typing_extensions import NotRequired, Unpack

ABI_VERSION = 1
OK, END, ERROR, PANIC = 0, 1, -1, -2


class Error(Exception):
    """An error from the library.

    Attributes:
        code: Machine-readable error code: bad_request, unknown_op, not_implemented,
            not_found, exists, ifc, io, panic, closed.
        message: The message without the code prefix.
    """

    def __init__(self, code: str, message: str):
        """Creates the exception (``str(e)`` is ``"<code>: <message>"``)."""
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


# ------------------------------------------------------------------ typed replies
#
# Every reply is a plain dict; these TypedDicts only describe its keys. The class bodies
# use typing.List / Dict / Optional / Union (not `X | Y`) so that typing.get_type_hints()
# also works on Python 3.9. Keys that a reply may leave out are declared in a
# `total=False` class.


class ObjectInfo(TypedDict, total=False):
    """Reply of the open operation (`Handle.description`): kind, path, schema, operations."""

    kind: str
    """"model", "writer" or "editor"."""
    path: str
    """The file opened or written."""
    schema: str
    """"IFC2X3", "IFC4", "IFC4X3", ..."""
    entities: int
    """Number of entities (models and editors)."""
    ops: List[str]
    """Operations the object offers."""
    writer_ops: List[str]
    """Building operations an editor offers (storey, wall, ...)."""


class MapPosition(TypedDict):
    """The place of a model's origin on the map, in `ModelInfo`."""

    crs: Optional[str]
    """Name of the coordinate reference system, e.g. "EPSG:25832"."""
    east: Optional[float]
    """Metres; None (as north and height) when the file gives latitude and longitude."""
    north: Optional[float]
    height: Optional[float]
    rotation: Optional[float]
    """Angle from east to the model's x axis, counter-clockwise, in degrees."""
    scale: NotRequired[float]
    """Map metres per model metre, when not 1."""
    source: str
    """What gives it: "IFCMAPCONVERSION", "IFCRIGIDOPERATION" or "ePSet_MapConversion"."""
    id: int
    """Id of that entity."""


class ModelInfo(TypedDict):
    """Reply of `Model.info()`."""

    schema: str
    """"IFC2X3", "IFC4", "IFC4X3", ..."""
    entities: int
    """Number of entities (STEP instances)."""
    bytes: int
    """File size in bytes."""
    duplicates: int
    """Duplicate entity ids found in the file (0 for a valid file)."""
    types: Dict[str, int]
    """Entity count per IFC type, upper-case (e.g. "IFCWALL")."""
    map_position: NotRequired[MapPosition]
    """Where the model is on the map, when the file says so."""
    warnings: NotRequired[List[str]]
    """What to know before using the model, e.g. a unit with an unknown prefix."""


class EntityRecord(TypedDict):
    """A raw STEP entity: id, type and attribute values (references are strings like "#12")."""

    id: int
    """STEP id (``#12`` is 12)."""
    type: str
    """IFC type, upper-case (e.g. "IFCWALL")."""
    args: List[Any]
    """Attribute values in schema order; references are strings like "#12"."""


class ElementRecord(TypedDict, total=False):
    """One element from `Model.elements()`. Fields that were not selected are absent; selected
    fields without a value are None.

    A field selected as a property (``select=["Pset_WallCommon.IsExternal"]``) is a key of
    its own, ``rec["Pset_WallCommon.IsExternal"]``; read it with `get_value(rec, field)` or
    `get_property(rec, pset, name)` to keep type checkers happy.
    """

    id: int
    """STEP id."""
    guid: str
    """IFC GlobalId (22 characters)."""
    type: str
    """IFC type, upper-case (e.g. "IFCWALL")."""
    name: Optional[str]
    """The element's Name (None when it has none)."""
    storey: Optional[str]
    """The storey the element is on."""
    container: Optional[str]
    """The spatial element that directly contains it (storey, space, ...)."""
    props: Dict[str, Dict[str, Any]]
    """Property sets and quantity sets: set name -> property name -> value."""


class GroupRow(TypedDict):
    """One group of a `GroupResult`."""

    keys: List[str]
    """The group's values of the `GroupResult` "by" fields ("" when an element has none)."""
    count: int
    """Number of elements in the group."""
    sums: List[float]
    """Sums of the `GroupResult` "sum" properties, in that order (empty without "sum")."""


class GroupResult(TypedDict):
    """Reply of `Model.group()`."""

    by: List[str]
    """The grouping fields."""
    sum: List[str]
    """The summed properties, in the order of `GroupRow` "sums" (empty when none)."""
    rows: List[GroupRow]
    """One row per group."""


class UnitsResult(TypedDict):
    """Reply of `Model.units()`."""

    project: Dict[str, str]
    """The project's unit of each unit type, e.g. {"LENGTHUNIT": "mm", "AREAUNIT": "m²"}."""
    fields: Dict[str, str]
    """The unit of each asked "Pset.Property" field that has one, e.g.
    {"Qto_WallBaseQuantities.Length": "mm"}; text, booleans and counts are left out."""


class MaterialTotal(TypedDict):
    """One material in `Model.materials()`."""

    material: Optional[str]
    """Name of the material; None for elements or layers (an air gap) without one."""
    category: Optional[str]
    """Its category (IFC4), e.g. "concrete"."""
    density: Optional[float]
    """kg/m³, when the file has the MassDensity of the material."""
    elements: int
    """Number of elements that have it."""
    volume: float
    """m³."""
    weight: Optional[float]
    """kg: volume times density."""
    unknown: int
    """Elements that have the material but do not say how much of it (`volume` leaves them out)."""


class MaterialsResult(TypedDict, total=False):
    """Reply of `Model.materials()`."""

    units: Dict[str, str]
    """Units of the numbers: thickness m, volume m³, density kg/m³, weight kg."""
    materials: List[MaterialTotal]
    """The totals, largest volume first."""
    elements: List[Dict[str, Any]]
    """Each element: id, guid, type, name, storey, type_name, volume, source ("stated" in its quantities or
    measured on its "shape") and parts, each with material, category, kind ("layer", "profile", "constituent",
    "material"), name, thickness, share and volume. `counted_in_parts` marks an element made of others that have volumes."""
    warnings: List[str]
    """What to know about the file, e.g. that it is cut off."""


class TreeNode(TypedDict):
    """One node of `Model.tree()`: a project, site, building, storey, space or element."""

    id: int
    """STEP id (`#12` is 12)."""
    type: str
    """IFC type, upper-case (e.g. "IFCBUILDINGSTOREY")."""
    name: str
    """The Name attribute ("" when unset)."""
    guid: str
    """IFC GlobalId ("" when absent)."""
    children: List["TreeNode"]
    """What the node aggregates, nests or contains, sorted by id (empty for a leaf)."""
    unplaced: "NotRequired[List[UnplacedElement]]"
    """Only on the first root: the elements that are in no storey or other place."""


class UnplacedElement(TypedDict):
    """An element that is in no node of `Model.tree()`."""

    id: int
    type: str
    name: str
    guid: str


class ClashItem(TypedDict):
    """One element of a `Clash`."""

    model: str
    """Name of the model the element is in."""
    id: int
    """STEP id."""
    guid: str
    """IFC GlobalId (22 characters)."""
    type: str
    """IFC type, upper-case (e.g. "IFCWALL")."""
    name: Optional[str]
    """The element's Name (None when it has none)."""
    storey: Optional[str]
    """The storey the element is on (None when it has none)."""


class Clash(TypedDict):
    """One clash of a `ClashTestResult`: two elements that overlap, are too close, or duplicate."""

    key: str
    """Stable key of the pair, "guidA|guidB"."""
    a: ClashItem
    """The first element."""
    b: ClashItem
    """The second element."""
    distance: float
    """Metres: negative = overlap depth, positive = gap (clearance), 0 = touching or duplicate."""
    point: List[float]
    """A point of the clash [x, y, z] (metres)."""
    box: List[List[float]]
    """Bounding box of the clash [[x, y, z], [x, y, z]] (metres)."""


class ClashTestResult(TypedDict):
    """The result of one test of a `ClashReport`."""

    test: Dict[str, Any]
    """The test as it was run (normalized echo of the request's test)."""
    count: int
    """Number of clashes found."""
    listed: int
    """Number of clashes in `clashes` (capped by the test's "limit")."""
    candidates: int
    """Element pairs whose boxes touch."""
    checked: int
    """Element pairs whose geometry was checked."""
    ms: float
    """Time the test took, in milliseconds."""
    clashes: List[Clash]
    """The clashes listed."""


class ClashError(TypedDict):
    """An element whose geometry could not be meshed (it is left out of the tests)."""

    model: str
    """Name of the model."""
    id: int
    """STEP id."""
    error: str
    """What went wrong."""


class ClashReport(TypedDict):
    """Reply of `Model.clash()` and `clash()`."""

    units: str
    """Length unit of distances, points and boxes: "m"."""
    models: List[str]
    """The model names, in order."""
    elements: int
    """Number of elements meshed."""
    triangles: int
    """Number of triangles meshed."""
    mesh_ms: float
    """Time spent meshing, in milliseconds."""
    errors: List[ClashError]
    """Elements that could not be meshed."""
    tests: List[ClashTestResult]
    """One result per test, in order."""
    warnings: NotRequired[List[str]]
    """What to know about the result, e.g. that a model was moved to its place on the map."""


class ValidationFailure(TypedDict, total=False):
    """An element that did not pass a rule."""

    id: int
    """STEP id."""
    guid: str
    type: str
    """Entity type, upper case (IFCDOOR)."""
    name: str
    result: str
    """"fail" (the check is false), "missing" (it read no value) or "error"."""
    message: str
    values: Dict[str, Any]
    """The fields the check read, and their values on this element."""


class RuleResult(TypedDict, total=False):
    """The outcome of one rule of `Model.validate()`."""

    id: str
    name: str
    severity: str
    """"error", "warning" or "info"."""
    status: str
    """"passed", "failed", "error", "empty" (no element in scope) or "not_applicable"."""
    scope: int
    """Elements of the rule's types and where."""
    applicable: int
    """Elements where its "if" holds."""
    passed: int
    failed: int
    missing: int
    errors: int
    failures: List[ValidationFailure]
    """The first failures (all are counted)."""
    truncated: bool
    fields_without_value: List[str]
    """Fields no element in scope has: often a misspelt property."""


class ValidationReport(TypedDict, total=False):
    """Reply of `Model.validate()` and `validate()`."""

    name: str
    schema: str
    ok: bool
    """No rule of severity "error" failed."""
    elements: int
    ms: float
    summary: Dict[str, Any]
    rules: List[RuleResult]
    warnings: List[str]
    """What no rule says: a file that is cut off, options that are not known, ..."""


class ValidateOptions(TypedDict, total=False):
    """Options of `Model.validate()`."""

    max_failures: int
    """Failures listed per rule (all are counted)."""
    values: bool
    """False: leave out the values each failing check read."""
    ids: List[int]
    """Only these STEP ids."""
    only: List[str]
    """Only these rule ids."""
    severity: str
    """The least severe rules to run: "error", "warning" or "info"."""
    format: str
    """"json" (default), or "csv" / "text": then the reply is {"ok", "text"}."""
    rules_file: str
    """Read the rules from this file instead (pass None as `rules`): JSON, IDS, a CSV
    or Excel (.xlsx) check table, or formulas, in any encoding Excel saves."""


class ConvertTable(TypedDict):
    """A table written by `convert` (a sheet in Excel, a record type in XER)."""

    name: str
    """Its name: elements, properties, tree, model (Excel continuation sheets: "elements 2")."""
    rows: int
    """Rows written (header not counted)."""
    columns: int
    """Columns."""


class ConvertGeometryError(TypedDict):
    """A product whose geometry failed (left out of the 3D file)."""

    id: int
    """STEP id."""
    error: str
    """What went wrong."""


class ConvertGeometry(TypedDict):
    """What a 3D conversion wrote."""

    products: int
    """Products written."""
    triangles: int
    """Triangles written."""
    failed: int
    """Products whose geometry failed."""
    errors: List[ConvertGeometryError]
    """Those products, with the reason."""
    warnings: int
    """Geometry warnings (parts skipped, fallbacks used)."""


class _ConvertReportBase(TypedDict):
    format: str
    """The format written (csv, xlsx, sqlite, parquet, glb, ...)."""
    files: List[str]
    """Files written, main file first (empty for `Model.convert_bytes`)."""
    bytes: int
    """Bytes written, all files together."""
    tables: List[ConvertTable]
    """Data and schedule formats: each table written."""
    warnings: List[str]
    """Things worth knowing that did not stop the conversion (a cell cut to Excel's limit, ...)."""
    seconds: float
    """Wall-clock seconds."""


class ConvertReport(_ConvertReportBase, total=False):
    """Reply of `Model.convert()` and `convert()`."""

    geometry: ConvertGeometry
    """3D formats only."""


class ConvertFormat(TypedDict):
    """A format of `convert_formats()`."""

    name: str
    """Its name, as `format` takes it."""
    extensions: List[str]
    """File extensions, without the dot."""
    kind: Literal["data", "schedule", "geometry"]
    """Tables, a schedule (XER) or 3D."""
    multi_table: bool
    """Whether one file holds several tables."""
    bytes: bool
    """Whether `Model.convert_bytes` can make it."""
    description: str
    """For people."""


class ConvertOptions(TypedDict, total=False):
    """Options of `Model.convert`, `Model.convert_bytes` and `convert` (see docs/ABI.md, "convert")."""

    format: str
    """csv, tsv, json, ndjson, xlsx, sqlite, parquet, duckdb, xer, obj, stl, glb, gltf, usd;
    default: from the output's extension."""
    overwrite: bool
    """Replace an existing output (default False: an existing file is an "exists" error)."""
    types: Sequence[str]
    """Only these IFC classes (globs allowed, e.g. "IfcWall*")."""
    where: Sequence[str]
    """Filters, all must match, as for `Model.elements` (e.g. "storey=Level 1")."""
    tables: Sequence[Literal["elements", "properties", "tree", "model"]]
    """Data formats: the tables (default elements; all four for xlsx, sqlite, duckdb)."""
    wide: bool
    """Data formats: one column per property in elements (default True for csv, tsv, xlsx, parquet)."""
    select: Sequence[str]
    """Data formats: the columns of elements, in order."""
    properties: bool
    """Data formats: include property and quantity values (default True)."""
    source: str
    """Data formats: the source file named in the model table (default: the model's file name)."""
    activities: Literal["tasks", "elements"]
    """XER: from the model's IfcTasks (default) or one activity per element, grouped by storey."""
    duckdb: str
    """DuckDB: the duckdb program (default IFCNEXT_DUCKDB, else duckdb on the PATH)."""
    exclude: Sequence[str]
    """Geometry: IFC classes to skip (default IfcOpeningElement, IfcSpace, IfcSpatialZone)."""
    openings: bool
    """Geometry: subtract openings (default True)."""
    segments: int
    """Geometry: fewest segments per full circle, 3 to 1024 (default 24). Large radii get more, to stay within 1 mm."""
    y_up: bool
    """Geometry: Y-up coordinates (default True for glb and gltf, False for the others)."""
    center: bool
    """Geometry: move the model's centre to the origin."""
    split_mb: int
    """GLB: a new file (out.part1.glb, ...) past this many MB of binary buffer (default 1536)."""
    embed: bool
    """glTF: the buffer inside the .gltf (base64) instead of a .bin next to it."""
    for_excel: bool
    """CSV / TSV: for a file to open in Excel. Adds a byte order mark, and a ' before text that would run as a formula."""


class ElementRef(TypedDict):
    """An element (or door, window) that was written: its id and GlobalId."""

    id: int
    """STEP id."""
    guid: str
    """IFC GlobalId (22 characters)."""


class _OpeningId(TypedDict):
    id: int
    """STEP id of the IfcOpeningElement."""


class OpeningRef(_OpeningId, total=False):
    """An opening that was written (`opening()`, `ElementResult` "openings"): its id and filling."""

    fill: ElementRef
    """The door or window placed in the opening, if any."""


class ElementResult(ElementRef, total=False):
    """Reply of the element operations (element, wall, slab, space, column, beam, box)."""

    openings: List[OpeningRef]
    """The wall's openings, in request order, each with its door or window in "fill"."""


class WriteSummary(TypedDict):
    """Counts of what a writer wrote, and its warnings (`Writer.finish()`)."""

    entities: int
    """All entities written."""
    elements: int
    """Building elements (walls, doors, slabs, ...)."""
    spaces: int
    """Spaces."""
    storeys: int
    """Storeys."""
    types: int
    """Element types."""
    materials: int
    """Materials."""
    items: int
    """Geometry items (meshes, extrusions)."""
    triangles: int
    """Triangles in meshes."""
    psets: int
    """Property and quantity sets."""
    openings: int
    """Openings."""
    warnings: List[str]
    """Things that were written differently from the request (e.g. an unknown class)."""


class CreateResult(TypedDict):
    """Reply of `create()`."""

    path: str
    """The file written."""
    summary: WriteSummary
    """What was written."""
    results: List[Any]
    """The reply of each operation, in order."""


class AttributeResult(TypedDict):
    """Reply of `Editor.set_attribute()` / `Editor.set_attributes()`."""

    id: int
    """The entity changed."""
    set: Dict[str, int]
    """Attribute name -> its 0-based index in the entity."""


class PsetResult(TypedDict):
    """Reply of `Editor.set_property()` / `Editor.set_properties()`."""

    element: int
    """The element."""
    pset: int
    """The property set that holds the value."""
    created: bool
    """True when the set was created by this call."""


class QtoResult(TypedDict):
    """Reply of `Editor.set_quantity()` / `Editor.set_quantities()`."""

    element: int
    """The element."""
    qto: int
    """The element quantity set that holds the value."""
    created: bool
    """True when the set was created by this call."""


class MergedModel(TypedDict):
    """One file of a `MergeResult`."""

    path: str
    entities: int
    """How many entities of the output come from it."""
    joined: List[Dict[str, str]]
    """Its sites, buildings and storeys that an earlier file has: type, name."""
    new_guids: int
    """Objects with a new GlobalId, because an earlier file uses theirs."""
    converted: bool
    """Whether its lengths were converted."""
    moved: bool
    """Whether it was moved to its place on the map."""


class MergeResult(TypedDict):
    """Reply of `merge()`."""

    path: str
    bytes: int
    entities: int
    models: List[MergedModel]
    warnings: List[str]


class MapPositionResult(TypedDict):
    """Reply of `Editor.set_map_position()`."""

    ids: List[int]
    """What holds the place: the ``IfcMapConversion``, or in IFC2X3 the property set of the site."""
    crs: str
    """The coordinate reference system."""


class UnusedResult(TypedDict):
    """Reply of `Editor.remove_unused()`."""

    removed: int
    """The number of entities."""
    types: Dict[str, int]
    """How many of each type."""


class MaterialResult(TypedDict):
    """Reply of `Editor.set_material()`."""

    elements: List[int]
    """The elements."""
    material: Optional[int]
    """The material they have now (None when it was taken off)."""
    created: bool
    """True when the material was added to the file by this call."""


class DeleteResult(TypedDict):
    """Reply of `Editor.delete()`."""

    deleted: List[int]
    """Elements deleted, including openings, fillings and parts."""
    relationships: int
    """Relationships removed because they became empty."""
    property_sets: int
    """Property sets removed with the elements."""
    updated: int
    """Relationships updated to drop the deleted elements."""


class EditorStatus(TypedDict):
    """Reply of `Editor.status()`."""

    path: str
    """The opened file."""
    schema: str
    """"IFC2X3", "IFC4", ..."""
    entities: int
    """Entities in the edited model."""
    added: int
    """Entities added."""
    changed: int
    """Entities changed."""
    deleted: int
    """Entities deleted."""
    next_id: int
    """The id the next new entity gets."""
    warnings: List[str]
    """Warnings so far."""


class _SaveCounts(TypedDict):
    bytes: int
    """Size of the file written."""
    entities: int
    """Entities in the file."""
    added: int
    """Entities added."""
    changed: int
    """Entities changed."""
    deleted: int
    """Entities deleted."""


class SaveResult(_SaveCounts, total=False):
    """Reply of `Editor.save()` (and "saved" of `EditResult`)."""

    path: str
    """The file written (not repeated in `EditResult` "saved")."""
    warnings: List[str]
    """Warnings (only in `EditResult` "saved"; treat as empty when absent)."""


class EditResult(TypedDict):
    """Reply of `edit()`."""

    path: str
    """The file written."""
    results: List[Any]
    """The reply of each operation, in order."""
    saved: SaveResult
    """What was saved."""


class VersionInfo(TypedDict):
    """Reply of `version()`."""

    abi: int
    """C ABI version (1)."""
    version: str
    """Library version, e.g. "0.1.0"."""
    objects: List[str]
    """Objects that can be opened: open, open.stream, writer.new, editor.open."""
    model_ops: List[str]
    """Operations on a `Model`."""
    writer_ops: List[str]
    """Operations on a `Writer`."""
    editor_ops: List[str]
    """Operations on an `Editor`."""
    static_ops: List[str]
    """Stateless operations (`version`, `create`, `edit`, `log`, `diagnostics`)."""


LogLevel = Literal["off", "error", "warn", "info", "debug", "trace"]
"""A log level: records of this level and above are kept ("off": none)."""


class _LogRecordBase(TypedDict):
    seq: int
    """Sequence number: 1 for the first record of the process, then +1."""
    time: Optional[str]
    """UTC time, e.g. "2026-12-11T09:30:00.123Z" (None: no clock)."""
    level: str
    """"error", "warn", "info", "debug" or "trace"."""
    target: str
    """The module that logged it ("ifcnext::op", "ifcnext::model", ...)."""
    message: str
    """The message (never file contents, credentials or URL query strings)."""


class LogRecord(_LogRecordBase, total=False):
    """One record of the library's log (`log_records()`, `diagnostics()`)."""

    op: str
    """The operation running when it was logged, e.g. "open"."""


class _LogSettings(TypedDict):
    level: str
    """The level: "off", "error", "warn", "info", "debug" or "trace"."""
    file: Optional[str]
    """The file records are appended to (None: no file)."""
    stderr: bool
    """Whether records are printed on stderr."""


class LogConfig(_LogSettings):
    """Reply of `set_log()`: where log records go."""

    capacity: int
    """Records kept in memory (the last 500)."""
    seq: int
    """Sequence number of the last record (0: none yet); pass it to `log_records()` to follow the log."""


class LogSettings(_LogSettings):
    """The `log` part of `DiagnosticsReport`."""

    installed: bool
    """Whether the library's own logger is installed (False: the host application's logger was first)."""


class TargetInfo(TypedDict):
    """The platform the library was built for."""

    os: str
    """"windows", "linux", "macos", ..."""
    arch: str
    """"x86_64", "aarch64", ..."""
    family: str
    """"windows" or "unix"."""
    pointer_width: int
    """64 or 32."""


class DiagnosticsReport(TypedDict):
    """Reply of `diagnostics()`: the report to attach to a bug report."""

    version: str
    """Library version, e.g. "0.1.0"."""
    abi: int
    """C ABI version (1)."""
    host: str
    """The front end the library runs in ("c-abi" for this binding)."""
    target: TargetInfo
    """The platform the library was built for."""
    build: str
    """"debug" or "release"."""
    threads: int
    """Worker threads."""
    log: LogSettings
    """The log configuration."""
    env: List[str]
    """Names (never values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables."""
    recent: List[LogRecord]
    """The last log records, oldest first."""
    last_error: Optional[LogRecord]
    """The last error logged, or None."""


# ------------------------------------------------------------------ typed requests
#
# Keyword options of the building operations, sent as request fields of the same name.
# Python keyword `ifc_class` is sent as "class". Arguments left as None are not sent.

Ref = Union[int, str]
"""An entity id, or a name / GlobalId where the operation accepts one."""


class WriterOptions(TypedDict, total=False):
    """Options of `Writer(...)` (and of `create()`)."""

    project: str
    """IfcProject name."""
    site: str
    """IfcSite name."""
    building: str
    """IfcBuilding name."""
    author: str
    """Author in the file header and owner history."""
    organization: str
    """Organization in the file header and owner history."""
    application: str
    """Application name in the owner history."""
    application_version: str
    """Application version."""
    timestamp: int
    """File timestamp (Unix seconds); now when absent."""
    seed: Union[int, str]
    """Seed for reproducible GlobalIds."""
    project_key: str
    """Stable key that gives the project the same GlobalId on every export."""


class CreateOptions(WriterOptions, total=False):
    """Options of `create()`: the writer options plus schema, units and overwrite."""

    schema: str
    """"IFC4" (default), "IFC2X3" or "IFC4X3"."""
    units: str
    """Length unit of every coordinate: m (default), cm, mm, ft, in."""
    overwrite: bool
    """Allow replacing an existing file."""


class StoreyOptions(TypedDict, total=False):
    """Extra fields of `storey()`."""

    long_name: str
    """LongName."""
    guid: str
    """GlobalId to use (22-char IFC form or a UUID)."""
    key: str
    """Stable host id that gives the same GlobalId on every export."""
    psets: Dict[str, Dict[str, Any]]
    """Property sets: set name -> property name -> value."""


class MaterialOptions(TypedDict, total=False):
    """Extra fields of `material()`."""

    category: str
    """Material category."""


class TypeOptions(TypedDict, total=False):
    """Extra fields of `type()`."""

    predefined_type: str
    """PredefinedType, e.g. "SOLIDWALL"."""
    element_type: str
    """ElementType."""
    tag: str
    """Tag."""
    material: Ref
    """Material name or id."""
    psets: Dict[str, Dict[str, Any]]
    """Property sets: set name -> property name -> value."""
    guid: str
    """GlobalId to use (22-char IFC form or a UUID)."""
    key: str
    """Stable host id that gives the same GlobalId on every export."""


class ElementFields(TypedDict, total=False):
    """Fields every element accepts (`element()` and the building operations)."""

    name: str
    """Name (for a space: its number)."""
    description: str
    """Description."""
    object_type: str
    """ObjectType."""
    tag: str
    """Tag (e.g. a host id or mark)."""
    predefined_type: str
    """PredefinedType, e.g. "FLOOR", "SOLIDWALL"."""
    long_name: str
    """LongName (spaces)."""
    guid: str
    """GlobalId to use (22-char IFC form or a UUID)."""
    key: str
    """Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export."""
    storey: Ref
    """Storey name or id; the last storey added when absent."""
    material: Ref
    """Material name or id."""
    type: Ref
    """Element type name or id (from `type()`)."""
    color: Union[str, List[float]]
    """Colour: "#RRGGBB" or "#RRGGBBAA"."""
    placement: Union[Dict[str, Any], List[float]]
    """Placement: {"origin": [x, y, z], "x_axis": ..., "z_axis": ...} or a 16-number matrix."""
    items: List[int]
    """Geometry items from `mesh()` / `extrusion()`."""
    mesh: Dict[str, Any]
    """An inline mesh: {"positions", "indices", "color"?}."""
    meshes: List[Dict[str, Any]]
    """Inline meshes."""
    extrusion: Dict[str, Any]
    """An inline extrusion: {"profile", "depth", "position"?, "direction"?, "color"?}."""
    extrusions: List[Dict[str, Any]]
    """Inline extrusions: [{"profile", "depth", "position"?, "direction"?, "color"?}]."""
    overall_height: float
    """OverallHeight (doors, windows)."""
    overall_width: float
    """OverallWidth (doors, windows)."""
    attributes: Dict[str, Any]
    """Attributes only this class has, by name, e.g. {"NominalDiameter": 0.016, "SteelGrade": "B500B"}."""
    psets: Dict[str, Dict[str, Any]]
    """Property sets: set name -> property name -> value, e.g. {"Pset_WallCommon": {"FireRating": "REI60"}}."""
    quantities: Dict[str, Dict[str, Any]]
    """Quantity sets: set name -> quantity name -> value (type from the name, or {"type": "volume", "value": 2.4})."""


class OpeningOptions(ElementFields, total=False):
    """Fields of `opening()`: geometry as for `element()`, plus the filling."""

    fill: Union[int, ElementFields]
    """The door or window: an element id, or element fields (with "class")."""


class _WallOpeningSize(TypedDict):
    offset: float
    """Distance along the wall from its start to the near edge of the opening."""
    width: float
    """Opening width."""
    height: float
    """Opening height."""


class WallOpening(_WallOpeningSize, total=False):
    """A door, window or bare opening in a wall (`WallOptions` "openings")."""

    sill: float
    """Sill height above the wall base: 0 (default) makes a door, more makes a window."""
    kind: Literal["door", "window", "opening"]
    """"door", "window" or "opening" (a bare hole); overrides the choice from "sill"."""
    name: str
    """Name of the opening's door or window."""
    fill: Union[bool, ElementFields]
    """False for a bare hole, or element fields for the door / window (name, type, psets)."""


class WallOptions(ElementFields, total=False):
    """Options of `wall()`."""

    base: float
    """Base height above the storey."""
    external: bool
    """Pset_WallCommon.IsExternal."""
    load_bearing: bool
    """Pset_WallCommon.LoadBearing."""
    extend_start: float
    """Extend the wall beyond its start point (e.g. half a thickness to close a corner)."""
    extend_end: float
    """Extend the wall beyond its end point."""
    openings: List[WallOpening]
    """Doors and windows: [{"offset": 1000, "width": 900, "height": 2100}]."""


class SlabOptions(ElementFields, total=False):
    """Options of `slab()` (besides its `rect` / `outline` parameters)."""

    elevation: float
    """Height of the top face above the storey (default 0)."""
    holes: List[List[List[float]]]
    """Holes, each an outline [[x, y], ...]."""
    ifc_class: str
    """IFC class (sent as "class"): "IfcSlab" (default), "IfcRoof", "IfcCovering", ..."""


class SpaceOptions(ElementFields, total=False):
    """Options of `space()` (besides its `rect` / `outline` parameters). "name" is the room number,
    "long_name" the room name."""

    base: float
    """Base height above the storey."""


class ColumnOptions(ElementFields, total=False):
    """Options of `column()`: width and depth, or diameter."""

    width: float
    """Section width (rectangular column)."""
    depth: float
    """Section depth (rectangular column)."""
    diameter: float
    """Diameter (round column)."""
    rotation: float
    """Rotation in degrees."""
    base: float
    """Base height above the storey."""


class BeamOptions(ElementFields, total=False):
    """Options of `beam()`."""

    justify: Literal["center", "top", "bottom"]
    """Where the axis runs in the section: "center" (default), "top" or "bottom"."""


def get_value(record: Mapping[str, Any], field: str, default: Any = None) -> Any:
    """Any returned field of a record by name, e.g. a selected "Pset_WallCommon.IsExternal".

    Args:
        record: An `ElementRecord` (or any reply dict).
        field: The field name as selected.
        default: Returned when the field is absent.

    Returns:
        The value, or `default` when absent.
    """
    return record.get(field, default)


def get_property(record: Mapping[str, Any], pset: str, name: str, default: Any = None) -> Any:
    """One property of an `ElementRecord`, e.g. ``get_property(rec, "Pset_WallCommon", "IsExternal")``.

    Looks in "props" (when it was selected), then in a field selected as "Pset.Name".

    Args:
        record: An `ElementRecord`.
        pset: Property or quantity set name.
        name: Property name.
        default: Returned when the property is absent.

    Returns:
        The value, or `default` when absent.
    """
    props = record.get("props")
    if isinstance(props, dict):
        s = props.get(pset)
        if isinstance(s, dict) and name in s:
            return s[name]
    return record.get(f"{pset}.{name}", default)


# ------------------------------------------------------------------ native library


class _Bytes(C.Structure):
    _fields_ = [("ptr", C.POINTER(C.c_uint8)), ("len", C.c_size_t)]


def _lib_names() -> list[str]:
    if sys.platform == "win32":
        return ["ifcnext.dll"]
    if sys.platform == "darwin":
        return ["libifcnext.dylib"]
    return ["libifcnext.so"]


def _is_musl() -> bool:
    """True on a musl-based Linux (Alpine, ...), where a glibc build cannot be loaded."""
    if not sys.platform.startswith("linux"):
        return False
    import glob
    import platform

    if platform.libc_ver()[0] == "glibc":  # this interpreter runs on glibc (musl may be installed too)
        return False
    return bool(glob.glob("/lib/ld-musl-*"))


def _rid() -> str:
    """<os>-<arch> of this process, e.g. win-x64, linux-arm64, linux-musl-x64, osx-arm64."""
    import platform

    osn = "win" if sys.platform == "win32" else "osx" if sys.platform == "darwin" else "linux-musl" if _is_musl() else "linux"
    m = platform.machine().lower()
    arch = "arm64" if m in ("arm64", "aarch64") else "x64"
    return f"{osn}-{arch}"


def _load() -> C.CDLL:
    # IFCNEXT_LIB, else the packaged native/<rid>/ or a library next to this file. Never a
    # bare name: the loader could search the current directory and PATH (DLL planting).
    path = os.environ.get("IFCNEXT_LIB")
    here = os.path.dirname(os.path.abspath(__file__))
    rid = _rid()
    if path:
        candidates = [path]
    else:
        candidates = [p for p in (os.path.join(here, "native", rid, n) for n in _lib_names()) if os.path.isfile(p)]
        if not candidates and rid.startswith("linux-musl-"):
            # never fall back to a glibc build on musl: it fails with obscure symbol errors
            raise OSError(
                f"ifcnext: no native library for {rid} (musl Linux, e.g. Alpine) is packaged; "
                "build libifcnext.so for musl and set IFCNEXT_LIB to its path"
            )
        candidates += [p for p in (os.path.join(here, n) for n in _lib_names()) if os.path.isfile(p)]
        if not candidates:
            raise OSError(
                f"ifcnext: native library not found (looked in {os.path.join(here, 'native', rid)} and {here}); "
                "set IFCNEXT_LIB to its path"
            )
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


def _plain(v: Any) -> Any:
    """The JSON value of an object `json` does not know: numbers and arrays of numpy and pandas, paths."""
    if isinstance(v, os.PathLike):
        return os.fsdecode(v)
    tolist = getattr(v, "tolist", None)  # numpy: scalars and arrays
    if callable(tolist):
        return tolist()
    raise TypeError(f"a value of type {type(v).__name__} cannot be sent ({v!r}): use text, a number, True, False, None, a list or a dict")


def _not_finite(v: Any, place: str = "") -> str:
    """Where in a request the first NaN or infinite number is, e.g. "ops[2].properties.Pset_A.Width"."""
    if isinstance(v, float):
        return place if v != v or v in (float("inf"), float("-inf")) else ""
    items: Iterable[Any] = v.items() if isinstance(v, dict) else enumerate(v) if isinstance(v, (list, tuple)) else ()
    for k, x in items:
        found = _not_finite(x, f"{place}[{k}]" if isinstance(k, int) else f"{place}.{k}" if place else str(k))
        if found:
            return found
    return ""


def _dumps(req: dict) -> bytes:
    """A request as JSON; numbers of numpy are numbers, NaN is an error that says where."""
    try:
        return json.dumps(req, allow_nan=False, default=_plain).encode()
    except ValueError as e:
        place = _not_finite(json.loads(json.dumps(req, default=_plain)))
        if not place:
            raise  # e.g. a list that holds itself
        raise Error("bad_request", f"{place} is NaN or infinite, which IFC cannot hold: leave the value out") from e


def _req(op: str, args: dict) -> bytes:
    return _dumps({"op": op, **{k: v for k, v in args.items() if v is not None}})


def _in(data: bytes | None):
    return (data, len(data)) if data else (None, 0)


def _path(p: str | bytes | os.PathLike) -> str:
    """A path as text for the JSON request: str, bytes (decoded as the OS does) or PathLike."""
    return os.fsdecode(p)


class _Native:
    """A native pointer shared by threads (the model of .NET's SafeHandle).

    Every call holds it with `use()`; `close()` only marks it closed, and the native
    release runs when the last call in flight returns, so closing from another thread
    never frees an object under a running call. After `close()`, `use()` raises
    Error("closed").
    """

    __slots__ = ("_ptr", "_free", "_lock", "_busy", "_closed", "_what")

    def __init__(self, ptr: C.c_void_p, free: Any, what: str):
        self._ptr, self._free, self._what = ptr, free, what
        self._lock = threading.Lock()
        self._busy = 0
        self._closed = False

    def __bool__(self) -> bool:
        return not self._closed

    def acquire(self) -> C.c_void_p:
        with self._lock:
            if self._closed:
                raise Error("closed", f"{self._what} is closed")
            self._busy += 1
            return self._ptr

    def release(self) -> None:
        with self._lock:
            self._busy -= 1
            if not self._closed or self._busy or self._ptr is None:
                return
            p, self._ptr = self._ptr, None
        self._free(p)

    def close(self) -> None:
        with self._lock:
            if self._closed:
                return
            self._closed = True
            if self._busy or self._ptr is None:
                return  # the last call in flight frees it
            p, self._ptr = self._ptr, None
        self._free(p)


class Handle:
    """Any ABI object (model, writer, editor) with generic `call` and `stream`, for every
    operation by name. Closes on `close()` or when leaving a ``with`` block.

    Attributes:
        description: The reply of the open operation (kind, path, schema, operations).
    """

    description: ObjectInfo

    def __init__(self, request: bytes):
        """Opens an ABI object from a JSON request ({"op": "open" | "writer.new" | "editor.open", ...}).

        Raises:
            Error: When the object cannot be opened (e.g. code "io" or "ifc").
        """
        h, j = C.c_void_p(), _Bytes()
        st = _lib.ifcnext_new(request, C.byref(h), C.byref(j))
        self.description = _check(st, _take(j))
        self._h = _Native(h, _lib.ifcnext_close, "handle")

    def call_raw(self, op: str, data: bytes | None = None, **args: Any) -> tuple[Any, bytes]:
        """Runs an operation by name and returns the JSON reply with its binary payload.

        Args:
            op: Operation name (see docs/ABI.md).
            data: Optional binary input.
            **args: Request fields; None values are left out.

        Returns:
            (decoded JSON reply, binary side buffer, empty when there is none).

        Raises:
            Error: When the operation fails.
        """
        j, b = _Bytes(), _Bytes()
        p, n = _in(data)
        req = _req(op, args)
        h = self._live()
        ptr = h.acquire()
        try:
            st = _lib.ifcnext_call(ptr, req, p, n, C.byref(j), C.byref(b))
        finally:
            h.release()
        js, bin_ = _take(j), _take(b)
        return _check(st, js), bin_

    def call(self, op: str, data: bytes | None = None, **args: Any) -> Any:
        """Runs an operation by name, e.g. ``call("group", by=["storey"])``.

        Args:
            op: Operation name (see docs/ABI.md).
            data: Optional binary input.
            **args: Request fields; None values are left out.

        Returns:
            The decoded JSON reply.

        Raises:
            Error: When the operation fails.
        """
        return self.call_raw(op, data, **args)[0]

    def stream(self, op: str, data: bytes | None = None, **args: Any) -> Iterator[Any]:
        """Runs a streaming operation by name, one JSON record at a time.

        The request is validated at once, so a bad request raises here, not on the first record.

        Args:
            op: Operation name, e.g. "elements".
            data: Optional binary input.
            **args: Request fields; None values are left out.

        Returns:
            A lazy iterator of decoded records.

        Raises:
            Error: When the request is invalid (or later, while iterating).
        """
        return (doc for doc, _ in self.stream_raw(op, data, **args))

    def stream_raw(self, op: str, data: bytes | None = None, **args: Any) -> Iterator[tuple[Any, bytes]]:
        """Like `stream`, but yields (record, binary payload) pairs."""
        s, j = C.c_void_p(), _Bytes()
        p, n = _in(data)
        req = _req(op, {"batch": _BATCH, **args})
        h = self._live()
        ptr = h.acquire()
        try:
            st = _lib.ifcnext_stream(ptr, req, p, n, C.byref(s), C.byref(j))
        finally:
            h.release()
        _check(st, _take(j))  # errors in the request are raised here, eagerly
        return _records(s)

    def close(self) -> None:
        """Closes the object (a writer completes its file; an editor discards unsaved edits).
        Closing twice is fine."""
        self._release()

    def _release(self) -> None:
        """Releases the native object only (ifcnext_close): never finishes a writer.
        Safe while other threads are in a call: the last of them frees it."""
        h = getattr(self, "_h", None)
        if h is not None:
            self._h = None  # calls in flight hold their own reference
            h.close()

    def _live(self) -> _Native:
        h = getattr(self, "_h", None)
        if not h:
            raise Error("closed", "handle is closed")
        return h

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def __del__(self):
        # only release: a garbage-collected writer must never publish a (partial) file
        try:
            self._release()
        except Exception:
            pass


# records the library hands over in one call: a call costs more than a record
_BATCH = 512


class _Records:
    """Iterator over a stream; closes it when exhausted, on error, or when dropped.

    Threads may share one: each record goes to one of them. Closing it from another
    thread ends the iteration (StopIteration) once the record being read is done."""

    def __init__(self, s: C.c_void_p):
        self._s = _Native(s, _lib.ifcnext_stream_close, "stream")
        self._closed = False
        self._ready: collections.deque[Any] = collections.deque()  # read, not handed out yet

    def __iter__(self):
        return self

    def __next__(self) -> tuple[Any, bytes]:
        while not self._closed:
            try:
                return self._ready.popleft(), b""
            except IndexError:
                pass
            try:
                ptr = self._s.acquire()
            except Error:
                raise StopIteration from None  # closed: the iteration is over
            j, b = _Bytes(), _Bytes()
            try:
                st = _lib.ifcnext_next(ptr, C.byref(j), C.byref(b))
            finally:
                self._s.release()
            js, bin_ = _take(j), _take(b)
            # the end and an error close the stream only: another thread may still
            # be adding the records it has read
            if st == END:
                self._s.close()
                raise StopIteration
            try:
                doc = _check(st, js)
            except Error:
                self._s.close()
                raise
            if not isinstance(doc, list):
                return doc, bin_
            self._ready.extend(doc)
        raise StopIteration

    def close(self) -> None:
        self._closed = True
        s = getattr(self, "_s", None)
        if s is not None:
            s.close()
            self._ready.clear()

    def __del__(self):
        # also runs at interpreter exit, when the library may be gone
        try:
            self.close()
        except Exception:
            pass


def _records(s: C.c_void_p) -> "_Records":
    return _Records(s)


class Model(Handle):
    """A read-only IFC model (IFC2X3, IFC4, IFC4X3). The file is memory-mapped, not loaded,
    so opening is instant and files larger than RAM work. A model can also be read from
    memory or from any stream (S3, Azure Blob, HTTP, ...): see `open_bytes` and `open_stream`.

        with ifcnext.open("model.ifc") as m:
            print(m.info()["schema"], m.count(types=["IfcWall"]), "walls")
            for door in m.elements(types=["IfcDoor"], select=["guid", "name", "storey"]):
                print(door["guid"], door["name"], "on", door["storey"])
    """

    def __init__(self, path: str | bytes | os.PathLike[str]):
        """Opens an IFC file (STEP, .ifc).

        Args:
            path: Path of the .ifc file.

        Raises:
            Error: When it cannot be read (code "io" or "ifc").
        """
        super().__init__(_req("open", {"path": _path(path)}))

    @classmethod
    def _from_pieces(cls, pieces: Iterable[Any], size: int | None, name: str | None) -> "Model":
        m = cls.__new__(cls)
        Handle.__init__(m, _req("open.stream", {"size": size, "name": name}))
        try:
            for piece in pieces:
                if piece:
                    m.call("append", piece if isinstance(piece, bytes) else bytes(piece))
            m.description = m.call("finish")
        except BaseException:
            m._release()
            raise
        return m

    def info(self) -> ModelInfo:
        """Schema, entity count, file size and the number of entities of each IFC type.

        Returns:
            A `ModelInfo` dict: schema, entities, bytes, duplicates, types.
        """
        return self.call("info")

    def to_map(self, points: Sequence[Sequence[float]]) -> list[list[float]]:
        """Where points of the model are on the map.

        Args:
            points: ``[x, y, z]`` of each, in metres, as in the meshes and 3D files.

        Returns:
            ``[east, north, height]`` of each, in metres, in the coordinate reference system
            that ``info()["map_position"]["crs"]`` names.

        Raises:
            Error: Code "bad_request" when the file does not say where it is on the map.
        """
        return self.call("info", top=1, points=[list(p) for p in points])["map_position"]["points"]

    def count(self, types: list[str] | None = None, where: list[str] | None = None) -> int:
        """Counts elements; answered from the index when there are no filters.

        Args:
            types: IFC classes, e.g. ["IfcWall", "IfcDoor"] (case-insensitive, subtypes not included).
            where: Filters, all must match: "Pset_WallCommon.IsExternal=true",
                "Qto_WallBaseQuantities.NetVolume>2.5", "storey=Level 1",
                "Pset_DoorCommon.FireRating?" (exists).

        Returns:
            The number of matching elements.
        """
        return self.call("count", types=types, where=where)["count"]

    def get(self, ids: list[int]) -> list[EntityRecord | None]:
        """Raw entity records by STEP id (``#12`` is 12); a missing id gives None.

        See `get_entity` for a single id.

        Args:
            ids: STEP ids.

        Returns:
            One `EntityRecord` dict (id, type, args) or None per id, in order.
        """
        return self.call("get", ids=list(ids))

    def get_entity(self, id: int) -> EntityRecord | None:  # noqa: A002 - mirrors the record key
        """One entity by STEP id (``#12`` is 12), or None when there is none.

        Args:
            id: STEP id.

        Returns:
            An `EntityRecord` dict (id, type, args), or None.
        """
        return self.get([id])[0]

    def elements(
        self,
        types: list[str] | None = None,
        where: list[str] | None = None,
        select: list[str] | None = None,
        limit: int | None = None,
    ) -> Iterator[ElementRecord]:
        """Elements (products with a GlobalId) as a lazy stream; nothing is held in memory.

        Args:
            types: IFC classes, e.g. ["IfcWall"]; all elements when None.
            where: Filters, as for `count`.
            select: Fields to return: id, guid, type, name, storey, container, props, or one
                property as "Pset.Name" (read it with `get_value` or `get_property`).
            limit: Stop after this many records.

        Returns:
            An iterator of `ElementRecord` dicts.

        Raises:
            Error: At once when the request is invalid (e.g. code "bad_request" for a bad filter).
        """
        return self.stream("elements", types=types, where=where, select=select, limit=limit)

    def entities(self, type: str | None = None) -> Iterator[EntityRecord]:  # noqa: A002
        """Every entity of one IFC type (or all), as a lazy stream of raw records.

        Args:
            type: An IFC type such as "IfcCartesianPoint"; every entity when None.

        Returns:
            An iterator of `EntityRecord` dicts (id, type, args).
        """
        return self.stream("entities", type=type)

    def group(
        self,
        by: list[str] | str,
        types: list[str] | None = None,
        where: list[str] | None = None,
        sum: list[str] | None = None,  # noqa: A002 - request field name
    ) -> GroupResult:
        """Counts (and sums) elements grouped by fields, like SQL GROUP BY.

        Args:
            by: Grouping fields: storey, type, name, or a property "Pset.Name" (a single
                string is one field).
            types: IFC classes to include.
            where: Filters, as for `count`.
            sum: Numeric properties to add up per group, e.g. "Qto_WallBaseQuantities.NetVolume".

        Returns:
            A `GroupResult` dict: by, sum, rows (each with keys, count, sums).
        """
        if isinstance(by, str):
            by = [by]
        return self.call("group", by=list(by), types=types, where=where, sum=sum)

    def units(self, fields: list[str] | None = None) -> UnitsResult:
        """The project's units, and the unit of each property field that has one.

        Property values are returned as plain numbers; this says what they measure in, so a
        value can be shown with its unit::

            fields = ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"]
            unit = m.units(fields)["fields"]           # {"Qto_WallBaseQuantities.Length": "mm"}
            for w in m.elements(types=["IfcWall"], select=["name", *fields]):
                print(w["name"], *(f"{w[f]} {unit.get(f, '')}".strip() for f in fields))

        Args:
            fields: "Pset.Property" names, as for `elements(select=...)`. The unit is the
                project's for the value's kind (a length in the project's length unit, ...):
                `elements` converts values with a unit of their own to it.

        Returns:
            A `UnitsResult` dict: project (unit type to symbol), fields (field to symbol).
        """
        return self.call("units", fields=list(fields or []))

    def materials(
        self, types: list[str] | None = None, where: list[str] | None = None, shapes: bool = True, list: bool = True  # noqa: A002
    ) -> MaterialsResult:
        """Material takeoff: what the elements are made of, and how much of each material there is.

        The volume of an element is split over the layers of its material by thickness, and over its
        constituents by their fraction or by the quantities the element gives for them::

            for row in m.materials(types=["IfcWall"])["materials"]:
                print(row["material"], round(row["volume"], 2), "m³")

        Args:
            types: IFC classes or globs (default: every physical element).
            where: Filters, as for `elements`.
            shapes: Measure the shape of an element that states no `NetVolume`.
            list: Return the elements with their parts too, not only the totals.

        Returns:
            A `MaterialsResult` dict: units, materials (the totals, largest volume first), elements. Volumes are in
            m³, thicknesses in m and weights in kg, whatever the units of the project.
        """
        return self.call("materials", types=types, where=where, shapes=shapes, list=list)

    def tree(self) -> list[TreeNode]:
        """The spatial structure: project, site, building, storeys, spaces and the elements in them.

        One root per IfcProject. Each node has id, type, name, guid and children (what it
        aggregates, nests or contains, each object once)::

            def show(node, depth=0):
                print("  " * depth + f"{node['type']} {node['name']}")
                for child in node["children"]:
                    show(child, depth + 1)

            for root in m.tree():
                show(root)

        Returns:
            A list of `TreeNode` dicts, one per project.
        """
        return self.call("tree")

    def clash(self, tests: Sequence[Mapping[str, Any]], name: str | None = None) -> ClashReport:
        """Clash detection inside this model: hard clashes, clearance, duplicates.

        Args:
            tests: The tests, e.g. ``[{"kind": "hard"}]`` or ``{"kind": "clearance",
                "tolerance": 0.05, "a": {"types": ["IfcPipeSegment"]}, "b": {"types": ["IfcBeam"]}}``
                (kind "hard", "clearance" or "duplicate"; see docs/ABI.md).
            name: The model's name in the report; None uses the file name without .ifc.

        Returns:
            A `ClashReport` dict: units, models, elements, triangles, mesh_ms, errors, tests.
        """
        return self.call("clash", tests=list(tests), name=name)

    def validate(self, rules: Any, **options: Unpack[ValidateOptions]) -> ValidationReport:
        """Checks this model's data against rules.

        A rule is a formula over an element's attributes, properties and relations,
        with regular expressions; a missing value is null, and a check that reads
        null counts as "missing", not as passed::

            r = m.validate([
                "IfcDoor, IfcWindow: exists([Identity Data].[Mark])",
                {"id": "F1", "types": "IfcDoor", "if": "exists([Host])",
                 "check": "[Host].[Pset_WallCommon.FireRating] is null or exists([Pset_DoorCommon.FireRating])",
                 "message": "{[Name]} in {[Host].[Name]} has no fire rating"},
                {"types": "IfcDoor", "check": "is_unique([Tag])", "severity": "warning"},
            ])
            if not r["ok"]: ...

        Args:
            rules: A list of rules (strings "TYPES: FORMULA" or dicts with types, where,
                if, check, message, severity, id, name), a rule set {"name", "rules"},
                or text: JSON, an IDS file, a CSV check table, or one formula per line.
                "schema" checks the file against its IFC schema, "quality" finds what is
                valid and may be wrong all the same (volumes, units, types, ...).
            **options: See `ValidateOptions`.

        Returns:
            A `ValidationReport` dict: ok, summary, and per rule its counts and failures.

        Raises:
            Error: "bad_request" for a rule that does not compile (the message shows
                where, with a caret under the mistake).
        """
        return self.call("validate", rules=rules, **options)

    def evaluate(self, formula: str, types: Sequence[str] | str | None = None, where: Sequence[str] | str | None = None, limit: int | None = None) -> List[Dict[str, Any]]:
        """The value of a formula on each element (or once, for a model formula).

        Try a formula before writing a rule::

            m.evaluate("[Host].[Name]", types=["IfcDoor"], limit=5)
            m.evaluate("count(elements('IfcWall'))")[0]["value"]

        Returns:
            One dict per element: id, type, name, and "value" or "error".
        """
        return self.call("evaluate", formula=formula, types=types, where=where, limit=limit)["values"]

    def convert(self, output: str | bytes | os.PathLike[str], **options: Unpack[ConvertOptions]) -> ConvertReport:
        """Converts this model to another format: tables, a schedule or 3D.

        The format comes from the extension of `output` (or `format`): .csv .tsv .json
        .ndjson .xlsx .sqlite .parquet .duckdb hold the tables elements, properties, tree
        and model; .xer is a Primavera P6 schedule; .obj .stl .glb .gltf .usda hold the
        geometry. The file is written next to its target and renamed into place when
        complete, so a failure leaves nothing behind::

            m.convert("house.xlsx")
            m.convert("walls.parquet", types=["IfcWall*"], select=["id", "name", "storey"])
            m.convert("house.glb", center=True)

        Args:
            output: The file to write.
            **options: See `ConvertOptions`.

        Returns:
            A `ConvertReport` dict: format, files, bytes, tables, warnings, seconds (and geometry).

        Raises:
            Error: "exists" when the file exists and overwrite is off; "bad_request" for a
                bad option or a model the format cannot hold (XER without tasks, ...).
        """
        return self.call("convert", output=_path(output), **options)

    def convert_bytes(self, format: str, **options: Unpack[ConvertOptions]) -> tuple[bytes, ConvertReport]:  # noqa: A002
        """Converts this model to bytes in memory (every format but obj and duckdb).

        A GLB is never split and a glTF embeds its buffer::

            data, report = m.convert_bytes("csv", types=["IfcDoor"])

        Args:
            format: The format (csv, xlsx, sqlite, parquet, glb, ...).
            **options: See `ConvertOptions`.

        Returns:
            (the file's bytes, a `ConvertReport` dict).
        """
        options.pop("output", None)  # type: ignore[typeddict-item]  # bytes, never a file
        report, data = self.call_raw("convert", **{**options, "format": format})
        return data, report


def open(path: str | bytes | os.PathLike[str]) -> Model:  # noqa: A001 - mirrors the op name
    """Opens an IFC file (STEP, .ifc) read-only; use it in a ``with`` block.

    Args:
        path: Path of the .ifc file.

    Returns:
        The `Model`.

    Raises:
        Error: When it cannot be read (code "io" or "ifc").
    """
    return Model(path)


def open_bytes(data: bytes | bytearray | memoryview, name: str | None = None) -> Model:
    """Opens an IFC model held in memory (plain or gzip), with no file on disk.

        body = s3.get_object(Bucket="models", Key="tower.ifc")["Body"].read()
        with ifcnext.open_bytes(body, name="s3://models/tower.ifc") as m:
            print(m.info()["entities"])

    Args:
        data: The whole IFC file, or the file compressed with gzip.
        name: What `description["path"]` shows (e.g. the object's URL).

    Returns:
        The `Model`.

    Raises:
        Error: When the bytes are not an IFC file (code "ifc").
    """
    return Model._from_pieces([data], len(data), name)


def open_stream(
    source: Any,
    size: int | None = None,
    name: str | None = None,
    chunk_size: int = 1 << 20,
) -> Model:
    """Opens an IFC model from a stream, read piece by piece (plain or gzip): only one piece
    is in Python's memory at a time, the model itself lives in the engine.

    Works with anything that has ``read(n)`` or yields bytes: an open file, an HTTP response
    (``urllib``, ``requests`` with ``stream=True``: pass ``r.raw`` or ``r.iter_content(1 << 20)``),
    an S3 object body (boto3), an Azure blob download (``blob.download_blob().chunks()``), a
    Google Cloud Storage blob (``blob.open("rb")``), a socket, a pipe, ...

        r = urllib.request.urlopen("https://example.com/tower.ifc.gz")
        with ifcnext.open_stream(r, size=r.length, name=r.url) as m:
            print(m.count(types=["IfcWall"]))

    Args:
        source: A binary stream (``read(n)``) or an iterable of bytes-like pieces.
        size: Bytes expected, when known (e.g. Content-Length): memory is reserved once.
        name: What `description["path"]` shows (e.g. the object's URL).
        chunk_size: Bytes read at a time from a ``read(n)`` stream.

    Returns:
        The `Model`.

    Raises:
        Error: When the data is not an IFC file (code "ifc") or the gzip data is cut short.
    """
    if hasattr(source, "read"):
        def pieces() -> Iterator[bytes]:
            while True:
                piece = source.read(chunk_size)
                if not piece:
                    return
                yield piece

        return Model._from_pieces(pieces(), size, name)
    return Model._from_pieces(source, size, name)


def _kw(ifc_class: str | None = None, **kw) -> dict:
    """Keyword arguments to request fields (`ifc_class` is sent as "class")."""
    if ifc_class is not None:
        kw["class"] = ifc_class
    return kw


class _Building:
    """Building operations shared by `Writer` and `Editor` (storey, wall, slab, ...).

    Lengths are in the file's units; heights (base, elevation, sill, the z of beam/box) are
    relative to the storey; an operation goes to the last storey added unless `storey=`
    names another.
    """

    call: Any

    def storey(self, name: str, elevation: float = 0.0, **kw: Unpack[StoreyOptions]) -> int:
        """A storey (IfcBuildingStorey); the same name returns the existing one.

        Args:
            name: Storey name, e.g. "Level 1".
            elevation: Elevation of its floor.
            **kw: Extra fields: long_name, guid, key, psets (`StoreyOptions`).

        Returns:
            The storey id.
        """
        return self.call("storey", name=name, elevation=elevation, **kw)["id"]

    def material(self, name: str, color: str | list[float] | None = None, **kw: Unpack[MaterialOptions]) -> int:
        """A material; the same name returns the existing one.

        Args:
            name: Material name, e.g. "Concrete".
            color: "#RRGGBB" or "#RRGGBBAA".
            **kw: Extra fields: category (`MaterialOptions`).

        Returns:
            The material id.
        """
        return self.call("material", name=name, color=color, **kw)["id"]

    def type(self, ifc_class: str, name: str | None = None, **kw: Unpack[TypeOptions]) -> int:  # noqa: A003
        """An element type (IfcWallType, IfcDoorType, ...) that elements can reference by id or name.

        Args:
            ifc_class: "IfcWall" or "IfcWallType".
            name: Type name.
            **kw: Extra fields: predefined_type, element_type, tag, material, psets, guid, key
                (`TypeOptions`).

        Returns:
            The type id.
        """
        return self.call("type", **_kw(ifc_class, name=name, **kw))["id"]

    def mesh(self, positions: Sequence[float], indices: Sequence[int], color: str | None = None) -> int:
        """A triangle mesh that elements can use as geometry (`ElementFields` "items").

        Args:
            positions: Flat x,y,z coordinates.
            indices: 0-based triangle indices, three per triangle.
            color: "#RRGGBB".

        Returns:
            The geometry item id.
        """
        return self.call("mesh", positions=list(positions), indices=list(indices), color=color)["item"]

    def extrusion(
        self,
        profile: dict[str, Any],
        depth: float,
        position: dict[str, Any] | None = None,
        direction: Sequence[float] | None = None,
        color: str | None = None,
    ) -> int:
        """An extruded profile that elements can use as geometry.

        Args:
            profile: {"type": "rectangle", "x": 1, "y": 2}, {"type": "circle", "radius": 0.2}
                or {"type": "polygon", "points": [[0, 0], ...], "holes"?: [...]}.
            depth: Extrusion length.
            position: {"origin": [x, y, z], ...} of the profile.
            direction: Extrusion direction [x, y, z].
            color: "#RRGGBB".

        Returns:
            The geometry item id.
        """
        return self.call("extrusion", profile=profile, depth=depth, position=position, direction=direction, color=color)["item"]

    def element(self, ifc_class: str, **kw: Unpack[ElementFields]) -> ElementResult:
        """Any element in world coordinates (items, extrusions, meshes, placement, openings, ...).

        Args:
            ifc_class: IFC class, e.g. "IfcWall", "IfcFurniture"; unknown classes become
                IfcBuildingElementProxy with a warning.
            **kw: Element fields (`ElementFields`).

        Returns:
            An `ElementResult` dict: id, guid.
        """
        return self.call("element", **_kw(ifc_class, **kw))

    def opening(self, host: int, **kw: Unpack[OpeningOptions]) -> OpeningRef:
        """Cuts an opening into `host`; geometry as for `element`, `fill=` an element id or request.

        Args:
            host: The element to cut.
            **kw: Opening geometry and fill (`OpeningOptions`).

        Returns:
            An `OpeningRef` dict: id (and "fill" {id, guid} when filled).
        """
        return self.call("opening", host=host, **kw)

    def pset(
        self,
        element: Ref,
        name: str,
        properties: dict[str, Any] | None = None,
        quantities: dict[str, Any] | None = None,
    ) -> int | None:
        """A property set or element quantity on an element, storey name, "project", "site" or "building".

        Args:
            element: Element id, or a name as above.
            name: Set name, e.g. "Pset_WallCommon".
            properties: Name -> value (string, bool, number, or {"type": "IfcLengthMeasure", "value": 2.5}).
            quantities: Name -> value for an element quantity (Qto_*).

        Returns:
            The set id, or None when it was empty.
        """
        return self.call("pset", element=element, name=name, properties=properties, quantities=quantities)["id"]

    def wall(self, start: Sequence[float], end: Sequence[float], thickness: float, height: float, **kw: Unpack[WallOptions]) -> ElementResult:
        """A straight wall from `start` to `end`, with doors and windows, base quantities and Pset_WallCommon.

        ``openings=[{offset, width, height, sill?, kind?, name?, fill?}]`` adds doors and windows.

        Args:
            start: Plan point [x, y].
            end: Plan point [x, y].
            thickness: Wall thickness.
            height: Wall height.
            **kw: Wall options and element fields (`WallOptions`).

        Returns:
            An `ElementResult` dict: id, guid, openings (each {id, fill?: {id, guid}}).
        """
        return self.call("wall", start=list(start), end=list(end), thickness=thickness, height=height, **kw)

    def slab(
        self,
        thickness: float,
        rect: Sequence[float] | None = None,
        outline: Sequence[Sequence[float]] | None = None,
        **kw: Unpack[SlabOptions],
    ) -> ElementResult:
        """A slab (or ``ifc_class="IfcRoof"``, "IfcCovering", ...) from a rectangle or outline; its top is at `elevation`.

        Args:
            thickness: Slab thickness.
            rect: Rectangle [x0, y0, x1, y1].
            outline: Outline [[x, y], ...] (instead of `rect`).
            **kw: elevation, holes, ifc_class and element fields (`SlabOptions`).

        Returns:
            An `ElementResult` dict: id, guid.
        """
        return self.call("slab", **_kw(kw.pop("ifc_class", None), thickness=thickness, rect=rect, outline=outline, **kw))

    def space(
        self,
        height: float,
        rect: Sequence[float] | None = None,
        outline: Sequence[Sequence[float]] | None = None,
        **kw: Unpack[SpaceOptions],
    ) -> ElementResult:
        """A space (room, IfcSpace) from a rectangle or outline.

        Args:
            height: Space height.
            rect: Rectangle [x0, y0, x1, y1].
            outline: Outline [[x, y], ...] (instead of `rect`).
            **kw: name (room number), long_name (room name), base and element fields (`SpaceOptions`).

        Returns:
            An `ElementResult` dict: id, guid.
        """
        return self.call("space", height=height, rect=rect, outline=outline, **kw)

    def column(self, at: Sequence[float], height: float, **kw: Unpack[ColumnOptions]) -> ElementResult:
        """A column at a plan point: rectangular (`width=`, `depth=`) or round (`diameter=`); `rotation=` in degrees.

        Args:
            at: Plan point [x, y].
            height: Column height.
            **kw: width / depth, or diameter; rotation; base; element fields (`ColumnOptions`).

        Returns:
            An `ElementResult` dict: id, guid.
        """
        return self.call("column", at=list(at), height=height, **kw)

    def beam(self, start: Sequence[float], end: Sequence[float], width: float, height: float, **kw: Unpack[BeamOptions]) -> ElementResult:
        """A beam between two 3D points (z relative to the storey).

        Args:
            start: [x, y, z].
            end: [x, y, z].
            width: Section width.
            height: Section height.
            **kw: justify ("center", "top", "bottom") and element fields (`BeamOptions`).

        Returns:
            An `ElementResult` dict: id, guid.
        """
        return self.call("beam", start=list(start), end=list(end), width=width, height=height, **kw)

    def box(self, ifc_class: str, min: Sequence[float], max: Sequence[float], **kw: Unpack[ElementFields]) -> ElementResult:  # noqa: A002 - field names
        """A box-shaped element (furniture, equipment, ...) from its min and max corners.

        Args:
            ifc_class: IFC class, e.g. "IfcFurniture", "IfcSanitaryTerminal".
            min: [x, y, z].
            max: [x, y, z].
            **kw: Element fields (`ElementFields`).

        Returns:
            An `ElementResult` dict: id, guid.
        """
        return self.call("box", **_kw(ifc_class, min=list(min), max=list(max), **kw))


class Writer(_Building, Handle):
    """Create an IFC file (`{"op":"writer.new"}`). Every method writes at once;
    `finish()` (or leaving the `with` block normally) completes the file. When the
    ``with`` block raises, or the writer is garbage-collected without `close()`, it
    is released without finishing: no file appears at `path` (see `abort()`).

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

    Attributes:
        summary: The `WriteSummary` once the file is finished, else None.
    """

    def __init__(self, path: str | bytes | os.PathLike[str], schema: str = "IFC4", units: str = "m", **options: Unpack[WriterOptions]):
        """Starts a new IFC file.

        Args:
            path: Output .ifc path.
            schema: "IFC4" (default), "IFC2X3" or "IFC4X3".
            units: Length unit of every coordinate: m, cm, mm, ft, in.
            **options: project, site, building, author, seed, ... (`WriterOptions`).

        Raises:
            Error: When the file cannot be started.
        """
        super().__init__(_req("writer.new", {"path": _path(path), "schema": schema, "units": units, **options}))
        self.summary: WriteSummary | None = None

    def finish(self) -> WriteSummary:
        """Completes the file; returns the summary (counts and warnings). Later operations fail.

        Returns:
            A `WriteSummary` dict (the same one on every call).
        """
        if self.summary is None:
            r = self.call("finish")
            if isinstance(r, dict) and isinstance(r.get("error"), dict):
                e = r["error"]
                raise Error(e.get("code", "error"), e.get("message", "finish failed"))
            self.summary = r
        return self.summary

    def close(self) -> None:
        """Finishes the file (if not done yet) and releases the writer.

        Raises:
            Error: When the file cannot be completed (the writer is released either way).
        """
        if self._h and self.summary is None:
            try:
                self.finish()
            finally:
                super().close()
        else:
            super().close()

    def abort(self) -> None:
        """Releases the writer without finishing it: no file appears at `path` (unless
        `finish()` already succeeded). Later operations raise Error("closed")."""
        self._release()

    def __exit__(self, exc_type, *exc):
        if exc_type is None:
            self.close()  # a failure to finish the file raises
        else:
            self.abort()  # never publish a partial file; the exception propagates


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

    def __init__(self, path: str | bytes | os.PathLike[str]):
        """Opens an IFC file for editing (nothing is loaded into memory).

        Args:
            path: The .ifc file.

        Raises:
            Error: When it cannot be read (code "io" or "ifc").
        """
        super().__init__(_req("editor.open", {"path": _path(path)}))

    def set_attribute(self, id: Ref, attribute: str | int, value: Any) -> AttributeResult:  # noqa: A002
        """Sets one attribute of an entity.

        Args:
            id: Entity id or GlobalId.
            attribute: Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or a 0-based index.
            value: New value; None clears it.

        Returns:
            An `AttributeResult` dict: id, set (attribute name -> index).
        """
        # the map form: a None value must reach the library as null (clear), not be dropped
        return self.call("set_attribute", id=id, attributes={str(attribute): value})

    def set_attributes(self, id: Ref, attributes: dict[str, Any]) -> AttributeResult:  # noqa: A002
        """Sets several attributes of an entity at once.

        Args:
            id: Entity id or GlobalId.
            attributes: Attribute name (or index as a string) -> value; None clears it.

        Returns:
            An `AttributeResult` dict: id, set (attribute name -> index).
        """
        return self.call("set_attribute", id=id, attributes=attributes)

    def set_property(self, element: Ref, pset: str, name: str, value: Any) -> PsetResult:
        """Changes or adds a property (the set is created when missing); None removes it.

        Args:
            element: Element id or GlobalId.
            pset: Property set name, e.g. "Pset_WallCommon".
            name: Property name, e.g. "FireRating".
            value: String, bool, number, or {"type": "IfcLabel", "value": "x"}.

        Returns:
            A `PsetResult` dict: element, pset (the set id), created.
        """
        # the map form: a None value must reach the library as null (remove), not be dropped
        return self.call("set_property", element=element, pset=pset, properties={name: value})

    def set_properties(self, element: Ref, pset: str, properties: dict[str, Any]) -> PsetResult:
        """Changes or adds several properties of one set.

        Args:
            element: Element id or GlobalId.
            pset: Property set name.
            properties: Name -> value (None removes it).

        Returns:
            A `PsetResult` dict: element, pset (the set id), created.
        """
        return self.call("set_property", element=element, pset=pset, properties=properties)

    def set_quantity(self, element: Ref, qto: str, name: str, value: float | None, kind: str | None = None) -> QtoResult:
        """Changes or adds a quantity (the element quantity set is created when missing).

        Args:
            element: Element id or GlobalId.
            qto: Quantity set name, e.g. "Qto_WallBaseQuantities".
            name: Quantity name, e.g. "NetVolume".
            value: The value; None removes it.
            kind: length, area, volume, count, weight, time (default: from the existing quantity or the name).

        Returns:
            A `QtoResult` dict: element, qto (the set id), created.
        """
        # the map form: a None value must reach the library as null (remove), not be dropped
        v = value if kind is None or value is None else {"type": kind, "value": value}
        return self.call("set_quantity", element=element, qto=qto, quantities={name: v})

    def set_quantities(self, element: Ref, qto: str, quantities: dict[str, Any]) -> QtoResult:
        """Changes or adds several quantities of one set.

        Args:
            element: Element id or GlobalId.
            qto: Quantity set name.
            quantities: Name -> value, or {"type": "volume", "value": 2.4}; None removes it.

        Returns:
            A `QtoResult` dict: element, qto (the set id), created.
        """
        return self.call("set_quantity", element=element, qto=qto, quantities=quantities)

    def set_material(
        self, elements: Ref | Sequence[Ref], material: str | int | None, category: str | None = None
    ) -> MaterialResult:
        """Gives elements or types a material, in place of the one they had.

        Args:
            elements: One id / GlobalId or a list of them.
            material: Name of a material (added when the file has none of that name), the id of a
                material or layer set of the file, or None to take the material off: an element then has the one
                of its type again.
            category: Category of a new material, e.g. "concrete" (IFC4).

        Returns:
            A `MaterialResult` dict: elements, material, created.
        """
        ids = [elements] if isinstance(elements, (int, str)) else list(elements)
        # `call` leaves None out: say it with `remove`
        remove = True if material is None else None
        return self.call("set_material", elements=ids, material=material, category=category, remove=remove)

    def set_map_position(
        self, crs: str, east: float, north: float, height: float = 0.0, rotation: float = 0.0
    ) -> MapPositionResult:
        """Says where the model is on the map, in place of what the file said. No coordinate of the
        model changes.

        Args:
            crs: Name of the coordinate reference system, e.g. "EPSG:25832".
            east: East coordinate of the model's origin, in metres.
            north: North coordinate, in metres.
            height: Height, in metres.
            rotation: Angle from east to the model's x axis, counter-clockwise, in degrees.

        Returns:
            A `MapPositionResult` dict: ids, crs.
        """
        return self.call("set_map_position", crs=crs, east=east, north=north, height=height, rotation=rotation)

    def remove_unused(self) -> UnusedResult:
        """Removes shapes, profiles, placements and styles that nothing in the file uses, such as those of
        deleted elements. Objects, types, materials and properties stay.

        Returns:
            An `UnusedResult` dict: removed, types.
        """
        return self.call("remove_unused")

    def delete(self, ids: Ref | Sequence[Ref]) -> DeleteResult:
        """Deletes elements (ids or GlobalIds) with their openings, fillings and parts, and cleans
        up the relationships and property sets that pointed at them.

        Args:
            ids: One id / GlobalId or a list of them.

        Returns:
            A `DeleteResult` dict: deleted, relationships, property_sets, updated.

        Raises:
            Error: Code "not_found" when an element does not exist.
        """
        if isinstance(ids, (int, str)):
            ids = [ids]
        return self.call("delete_element", ids=list(ids))

    def get(self, ids: list[int]) -> list[EntityRecord | None]:
        """Raw entity records as edited (a deleted or missing id gives None).

        Args:
            ids: STEP ids.

        Returns:
            One `EntityRecord` dict (id, type, args) or None per id, in order.
        """
        return self.call("get", ids=list(ids))

    def get_entity(self, id: int) -> EntityRecord | None:  # noqa: A002
        """One entity as edited, or None when it does not exist or was deleted.

        Args:
            id: STEP id.

        Returns:
            An `EntityRecord` dict (id, type, args), or None.
        """
        return self.get([id])[0]

    def status(self) -> EditorStatus:
        """What has changed so far (added, changed, deleted entities).

        Returns:
            An `EditorStatus` dict.
        """
        return self.call("status")

    def save(self, path: str | bytes | os.PathLike[str] | None = None, overwrite: bool = False) -> SaveResult:
        """Writes the edited file to `path`, or atomically over the opened file when None.

        Args:
            path: Output path; None replaces the opened file.
            overwrite: Allow replacing an existing `path`.

        Returns:
            A `SaveResult` dict: path, bytes, entities, added, changed, deleted.

        Raises:
            Error: Code "exists" when `path` exists and `overwrite` is False.
        """
        if path is None:
            return self.call("save")
        return self.call("save", path=_path(path), overwrite=overwrite)


def merge(
    paths: Sequence[str | os.PathLike[str]],
    output: str | os.PathLike[str],
    join: bool = True,
    coordinates: str = "map",
    overwrite: bool = False,
) -> MergeResult:
    """Puts several IFC files into one: the first with all objects of the others, in its units.

    Args:
        paths: The files, the main one first. All of one schema.
        output: File to write.
        join: Sites, buildings and storeys of the same name in the same place are one. False: each
            file keeps its own.
        coordinates: "map": models that all say where they are on the map, in one coordinate reference
            system, are moved to their places. "model": every file in its own coordinates.
        overwrite: Replace an existing output file.

    Returns:
        A `MergeResult` dict: path, bytes, entities, models, warnings.
    """
    return call("merge", models=[_path(p) for p in paths], output=_path(output), join=join, coordinates=coordinates, overwrite=overwrite)


def edit(
    path: str | bytes | os.PathLike[str],
    ops: Sequence[Mapping[str, Any]],
    output: str | bytes | os.PathLike[str] | None = None,
    overwrite: bool = False,
) -> EditResult:
    """Edit a file in one call: open, run `ops` (``{"op": "set_property", ...}``), save
    to `output` (default: in place, atomically). Nothing is written when an op fails.

    Args:
        path: The .ifc file to edit.
        ops: The operations, in order (editor operations, see docs/ABI.md).
        output: Output path; None replaces `path`.
        overwrite: Allow replacing an existing `output`.

    Returns:
        An `EditResult` dict: path, results, saved.

    Raises:
        Error: When an operation fails (the message names it, e.g. "ops[0] (delete_element)").
    """
    args: dict = {"path": _path(path), "ops": list(ops), "overwrite": overwrite}
    if output is not None:
        args["output"] = _path(output)
    return call("edit", **args)


def create(path: str | bytes | os.PathLike[str], ops: Sequence[Mapping[str, Any]], **options: Unpack[CreateOptions]) -> CreateResult:
    """Write a whole IFC file in one call: writer options plus a list of
    operations (``{"op": "wall", ...}``). The file appears only when every operation succeeded.

    Args:
        path: Output .ifc path.
        ops: The operations, in order (see docs/ABI.md, Writer).
        **options: Writer options plus schema, units, overwrite (`CreateOptions`).

    Returns:
        A `CreateResult` dict: path, summary, results.

    Raises:
        Error: When an operation fails (the message names it, e.g. "ops[0] (wall)").
    """
    return call("create", path=_path(path), ops=list(ops), **options)


def clash(
    models: Sequence[str | bytes | os.PathLike[str] | Mapping[str, Any]], tests: Sequence[Mapping[str, Any]], coordinates: str | None = None
) -> ClashReport:
    """Clash detection across several IFC files: opens them and checks them together.

    Args:
        models: The files: paths, or ``{"path": ..., "name": ...}`` dicts (names must differ,
            so name them when the same file is passed twice; a path's name is its file name
            without .ifc).
        tests: The tests, as for `Model.clash`; a test's "a"/"b" may pick "models" by name.
        coordinates: "map" (default) compares files by their places on the map when all have
            one in the same coordinate reference system, "model" in their own coordinates.
            "warnings" in the report tells what was done.

    Returns:
        A `ClashReport` dict: units, models, elements, triangles, mesh_ms, errors, tests, warnings.

    Raises:
        Error: When a file cannot be opened or a test is invalid (bad_request for duplicate names).
    """
    ms: List[Any] = []
    for m in models:
        if isinstance(m, Mapping):
            d = dict(m)
            if "path" in d:
                d["path"] = _path(d["path"])
            ms.append(d)
        else:
            ms.append(_path(m))
    return call("clash", models=ms, tests=list(tests), coordinates=coordinates)


def convert(path: str | bytes | os.PathLike[str], output: str | bytes | os.PathLike[str], **options: Unpack[ConvertOptions]) -> ConvertReport:
    """Converts the IFC file `path` to `output` without keeping it open (see `Model.convert`).

    Args:
        path: The IFC file (.ifc or .ifc.gz).
        output: The file to write; its extension gives the format unless `format` does.
        **options: See `ConvertOptions`.

    Returns:
        A `ConvertReport` dict.
    """
    return call("convert", path=_path(path), output=_path(output), **options)


def validate(path: str | bytes | os.PathLike[str], rules: Any, **options: Unpack[ValidateOptions]) -> ValidationReport:
    """Checks the IFC file `path` against rules without keeping it open (see `Model.validate`)."""
    return call("validate", path=_path(path), rules=rules, **options)


def check_formula(formula: str | None = None) -> Dict[str, Any]:
    """Compiles a validation formula without a model.

    Returns:
        {"ok": True, "fields": [...]} with the fields it reads, or {"ok": False,
        "problem": {"message", "line", "column", "snippet"}}; with no formula,
        {"functions": [...]}, every function name.
    """
    return call("validate_check", formula=formula)


def convert_formats() -> List[ConvertFormat]:
    """The formats `convert` writes, with their extensions and what they hold."""
    return call("convert", formats=True)["formats"]


def call(op: str, data: bytes | None = None, **args: Any) -> Any:
    """A stateless operation (no handle) by name, e.g. ``call("version")``.

    Args:
        op: Operation name (see docs/ABI.md).
        data: Optional binary input.
        **args: Request fields; None values are left out.

    Returns:
        The decoded JSON reply.

    Raises:
        Error: When the operation fails.
    """
    return _call_static(_req(op, args), data)


def _call_static(req: bytes, data: bytes | None = None) -> Any:
    j, b = _Bytes(), _Bytes()
    p, n = _in(data)
    st = _lib.ifcnext_call(None, req, p, n, C.byref(j), C.byref(b))
    js = _take(j)
    _take(b)
    return _check(st, js)


def version() -> VersionInfo:
    """ABI and library version, and every operation this library offers.

    Returns:
        A `VersionInfo` dict.
    """
    return call("version")


def __getattr__(name: str) -> Any:
    # `ifcnext.__version__`, read from the loaded library (so it always names the
    # build in use) and only when asked: importing the module stays free of I/O
    if name == "__version__":
        return version()["version"]
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


class _Keep:
    """Type of `KEEP`."""

    def __repr__(self) -> str:
        return "ifcnext.KEEP"


KEEP: Any = _Keep()
"""Default of `set_log(file=...)`: leave the log file as it is (None stops writing to a file)."""


def set_log(level: LogLevel | None = None, file: str | bytes | os.PathLike[str] | None = KEEP, stderr: bool | None = None) -> LogConfig:
    """Changes where the library's log records go, for the whole process; with no
    argument it only reports. The environment variables IFCNEXT_LOG and
    IFCNEXT_LOG_FILE set the same at start-up.

    Args:
        level: "off", "error", "warn", "info", "debug" or "trace"; None keeps the level.
        file: A file to append the records to; None stops writing to a file;
            left out (`KEEP`), the file is unchanged.
        stderr: Print the records on stderr; None keeps the setting.

    Returns:
        A `LogConfig` dict: level, file, stderr, capacity, seq.

    Raises:
        Error: bad_request for a bad level; io when the file cannot be opened (nothing changes).
    """
    req: Dict[str, Any] = {"op": "log"}
    if level is not None:
        req["level"] = level
    if file is not KEEP:
        req["file"] = None if file is None else _path(file)
    if stderr is not None:
        req["stderr"] = stderr
    return _call_static(_dumps(req))


def log_records(since: int = 0) -> List[LogRecord]:
    """The log records after sequence number `since`, oldest first (the last 500 are
    kept). To follow the log, pass the `seq` of the last record seen (or of `set_log()`).

    Args:
        since: A record's `seq`; 0 returns every record kept.

    Returns:
        A list of `LogRecord` dicts.
    """
    return call("log", since=since)["records"]


def diagnostics(recent: int | None = None) -> DiagnosticsReport:
    """The diagnostics report: library version, platform, build, log configuration,
    names of the environment variables set, the last log records and the last error.
    Attach it to bug reports: it contains no model contents or secrets.

    Args:
        recent: How many of the last log records to include (default 200, at most 500).

    Returns:
        A `DiagnosticsReport` dict.
    """
    return call("diagnostics", recent=recent)
