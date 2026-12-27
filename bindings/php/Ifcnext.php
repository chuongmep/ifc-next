<?php
// ifcnext for PHP 8.1+ via the FFI extension (ffi.enable=1 for CLI, or preload).
//
//   require "Ifcnext.php";
//   $m = Ifcnext\Model::open("model.ifc");
//   echo $m->info()["schema"], $m->count(types: ["IfcWall"]);
//   foreach ($m->elements(types: ["IfcWall"], select: ["id", "name"]) as $rec) print_r($rec);
//   $m->close();
//
//   $w = new Ifcnext\Writer("new.ifc", units: "mm");       // create IFC files
//   $w->storey("Level 1", 0);
//   $w->wall([0, 0], [5000, 0], 200, 3000);
//   $w->close();                                          // finishes the file; throws if that fails
//
//   $e = new Ifcnext\Editor("new.ifc");                  // edit IFC files
//   $e->setProperty($id, "Pset_WallCommon", "IsExternal", true);
//   $e->save("edited.ifc");                               // no path: in place
//
// Library: IFCNEXT_LIB (a path), else the one packed next to this file (native/<rid>/; musl
// Linux uses linux-musl-<arch> and fails clearly without it). Never searched by name. Every feature is a JSON op: $h->call($op, $args) / $h->stream($op, $args).
//
// Replies are plain PHP arrays (decoded JSON); their shapes are documented as PHPDoc array
// shapes (see Ifcnext\Types), which PhpStorm, Intelephense, PHPStan and Psalm use for
// completion and checking.
declare(strict_types=1);

namespace Ifcnext;

use FFI;

/**
 * An error from the library. $errorCode is machine-readable: bad_request, unknown_op,
 * not_implemented, not_found, exists, ifc, io, panic (or "closed" for a closed handle).
 */
final class IfcException extends \RuntimeException
{
    /**
     * Creates the exception.
     *
     * @param string $errorCode Machine-readable error code, e.g. "not_found", "bad_request", "io".
     * @param string $detail The message without the code prefix.
     */
    public function __construct(public readonly string $errorCode, public readonly string $detail)
    {
        parent::__construct("$errorCode: $detail");
    }
}

/**
 * The shapes of replies and options (PHPDoc only: at runtime they are plain arrays).
 * Declared once here; the other classes import them with `@psalm-import-type`
 * (PHPStan reads the `@psalm-` tags too).
 *
 * Replies
 * - ModelInfo (Model::info): schema ("IFC2X3", "IFC4", "IFC4X3", ...); entities (number of STEP
 *   instances); bytes (file size); duplicates (duplicate entity ids, 0 for a valid file);
 *   types (entity count per IFC type, upper-case, e.g. "IFCWALL").
 * - EntityRecord (Model::getEntity, Model::entities): id (STEP id, #12 is 12); type (IFC type,
 *   upper-case); args (attribute values in schema order; references are strings like "#12").
 * - ElementRecord (Model::elements): only the selected fields are present (null when an
 *   element has no value). id (STEP id);
 *   guid (IFC GlobalId, 22 characters); type (IFC type, upper-case); name (the element's Name);
 *   storey (the storey it is on); container (the spatial element that directly contains it);
 *   props (set name => property name => value); any other selected field such as
 *   "Pset_WallCommon.IsExternal" under its own key.
 * - GroupResult (Model::group): by (the grouping fields); sum (the summed properties, in the
 *   order of each row's sums); rows (one GroupRow per group).
 * - TreeNode (Model::tree): id (STEP id); type (IFC type, upper-case); name ("" when unset);
 *   guid ("" when absent); children (what it aggregates, nests or contains, sorted by id).
 * - GroupRow: keys (the group's values of the "by" fields, "" when an element has none);
 *   count (number of elements in the group); sums (sums of the "sum" properties; empty
 *   when no sum was asked).
 * - ElementRef: id (STEP id); guid (IFC GlobalId).
 * - OpeningRef (opening, and each entry of a wall's openings): id (the IfcOpeningElement; it
 *   has no guid in the reply); fill (the door or window placed in the opening, if any).
 * - ElementResult (element, wall, slab, space, column, beam, box): id; guid; openings (a wall's
 *   openings, in request order, each with its door or window in "fill").
 * - WriteSummary (Writer::finish): entities (all entities written); elements (building elements);
 *   spaces; storeys; types (element types); materials; items (geometry items: meshes,
 *   extrusions); triangles (in meshes); psets (property and quantity sets); openings;
 *   warnings (things written differently from the request, e.g. an unknown class).
 * - AttributeResult (Editor::setAttribute): id (the entity changed); set (attribute name =>
 *   its 0-based index in the entity).
 * - PropertySetResult (Editor::setProperty): element; pset (the property set that holds the
 *   value, null when it was removed); created (true when the set was created by this call).
 * - QuantitySetResult (Editor::setQuantity): element; qto (the element quantity that holds the
 *   value); created.
 * - DeleteResult (Editor::delete): deleted (elements deleted, including openings, fillings and
 *   parts); relationships (removed because they became empty); property_sets (removed with the
 *   elements); updated (relationships updated to drop the deleted elements).
 * - EditorStatus (Editor::status): path (the opened file); schema; entities (in the edited
 *   model); added; changed; deleted; next_id (the id the next new entity gets); warnings.
 * - SaveResult (Editor::save, and "saved" of edit): path (the file written; absent in edit's
 *   "saved"); bytes (its size); entities; added; changed; deleted; warnings (only in edit's
 *   "saved").
 * - CreateResult (create): path (the file written); summary (a WriteSummary); results (the
 *   reply of each operation, in order).
 * - EditResult (edit): path (the file written); saved (a SaveResult without path); results.
 * - ConvertReport (Model::convert, Model::convertBytes, convert): format; files (written, main file
 *   first; empty for convertBytes); bytes; tables (ConvertTable: name, rows, columns); geometry
 *   (3D formats only, else absent: products, triangles, failed, warnings, errors); warnings; seconds.
 * - ConvertFormat (convertFormats): name; extensions; kind ("data", "schedule", "geometry");
 *   multi_table; bytes (Model::convertBytes can make it); description.
 * - ClashReport (Model::clash, clash): units (length unit of distances, points and boxes: "m");
 *   models (the model names, in order); elements (elements meshed); triangles (triangles
 *   meshed); mesh_ms (time spent meshing, ms); errors (ClashError: elements that could not be
 *   meshed); tests (one ClashTestResult per test, in order).
 * - ClashTestResult: test (the test as it was run, normalized); count (clashes found); listed
 *   (clashes in "clashes", capped by the test's "limit"); candidates (element pairs whose boxes
 *   touch); checked (pairs whose geometry was checked); ms (time the test took); clashes (Clash).
 * - Clash: key (stable key of the pair, "guidA|guidB"); a, b (ClashItem); distance (metres:
 *   negative = overlap depth, positive = gap); point ([x, y, z]); box ([[x, y, z], [x, y, z]]).
 * - ClashItem: model (name of the model); id (STEP id); guid; type (IFC type, upper-case); name
 *   (the element's Name, or null); storey (or null).
 * - ClashError: model; id; error (what went wrong).
 * - VersionInfo (call('version')): abi (C ABI version, 1); version (library version);
 *   objects (open, open.stream, writer.new, editor.open); model_ops; writer_ops; editor_ops; static_ops.
 *
 * Options (all keys optional; other request fields from docs/ABI.md are allowed too)
 * - ElementFields (every element): name (for a space: its number); description; object_type;
 *   tag (e.g. a host id or mark); predefined_type (e.g. "FLOOR", "SOLIDWALL"); long_name
 *   (spaces); guid (GlobalId to use: 22-char IFC form or a UUID); key (stable host id, e.g. a
 *   Revit UniqueId, that gives the same GlobalId on every export); storey (name or id; the last
 *   storey added when absent); material (name or id); type (element type name or id, from
 *   type()); color ("#RRGGBB", "#RRGGBBAA" or [r, g, b]); placement (['origin' => [x, y, z],
 *   'x_axis' => .., 'z_axis' => ..] or a 16-number matrix); items (geometry items from mesh() /
 *   extrusion()); extrusions (inline: ['profile', 'depth', 'position'?, 'direction'?,
 *   'color'?]); overall_height / overall_width (doors, windows); attributes
 *   (those only this class has, by name: ['NominalDiameter' => 0.016]); psets (set name => property
 *   name => value); quantities (set name => quantity name => value or ['type' => 'volume',
 *   'value' => 2.4]); ifc_class (IFC class, sent as "class").
 * - WallOpening: offset (distance along the wall from its start to the near edge); width;
 *   height; sill (height above the wall base: 0, the default, makes a door, more a window);
 *   kind ("door", "window" or "opening" for a bare hole; overrides the choice from sill);
 *   name (of the door or window); fill (false for a bare hole, or element fields for the door
 *   or window).
 * - WallOptions (+ ElementFields): base (height above the storey); external
 *   (Pset_WallCommon.IsExternal); load_bearing (Pset_WallCommon.LoadBearing); extend_start
 *   (extend beyond the start point, e.g. half a thickness to close a corner); extend_end;
 *   openings (doors and windows, WallOpening).
 * - SlabOptions (+ ElementFields): elevation (height of the top face above the storey, default
 *   0); holes (each an outline [[x, y], ...]); class / ifc_class ("IfcSlab" (default),
 *   "IfcRoof", "IfcCovering", ...).
 * - SpaceOptions (+ ElementFields; name is the room number, long_name the room name): base.
 * - ColumnOptions (+ ElementFields): width and depth (rectangular), or diameter (round);
 *   rotation (degrees); base.
 * - BeamOptions (+ ElementFields): justify (where the axis runs in the section: "center"
 *   (default), "top" or "bottom").
 * - OpeningFields: geometry as for an element (placement, items, extrusions), name, guid, key;
 *   fill (an element id, or element fields for the door or window created in the opening).
 * - StoreyFields: long_name, guid, key, psets. MaterialFields: category.
 * - TypeFields: predefined_type, element_type, tag, material, psets, guid, key.
 * - WriterOptions: project (IfcProject name); site; building; author and organization (file
 *   header and owner history); application; application_version; timestamp (Unix seconds,
 *   now when absent); seed (for reproducible GlobalIds); project_key (stable key that gives
 *   the project the same GlobalId on every export).
 * - CreateOptions (+ WriterOptions): schema ("IFC4", "IFC2X3" or "IFC4X3"); units (m, cm, mm, ft, in);
 *   overwrite (replace an existing file).
 *
 * @psalm-type ModelInfo = array{schema: string, entities: int, bytes: int, duplicates: int, types: array<string, int>}
 * @psalm-type EntityRecord = array{id: int, type: string, args: list<mixed>}
 * @psalm-type ElementRecord = array{
 *     id?: int,
 *     guid?: string,
 *     type?: string,
 *     name?: string|null,
 *     storey?: string|null,
 *     container?: string|null,
 *     props?: array<string, array<string, mixed>>,
 *     ...
 * }
 * @psalm-type GroupRow = array{keys: list<string>, count: int, sums: list<float|int>}
 * @psalm-type GroupResult = array{by: list<string>, sum: list<string>, rows: list<GroupRow>}
 * @psalm-type TreeNode = array{id: int, type: string, name: string, guid: string, children: list<mixed>}
 * @psalm-type ClashItem = array{model: string, id: int, guid: string, type: string, name: string|null, storey: string|null}
 * @psalm-type Clash = array{key: string, a: ClashItem, b: ClashItem, distance: float|int, point: list<float|int>, box: list<list<float|int>>}
 * @psalm-type ClashTestResult = array{
 *     test: array<string, mixed>,
 *     count: int,
 *     listed: int,
 *     candidates: int,
 *     checked: int,
 *     ms: float|int,
 *     clashes: list<Clash>
 * }
 * @psalm-type ClashError = array{model: string, id: int, error: string}
 * @psalm-type ConvertTable = array{name: string, rows: int, columns: int}
 * @psalm-type ConvertGeometry = array{
 *     products: int,
 *     triangles: int,
 *     failed: int,
 *     warnings: int,
 *     errors: list<array{id: int, error: string}>
 * }
 * @psalm-type ConvertReport = array{
 *     format: string,
 *     files: list<string>,
 *     bytes: int,
 *     tables: list<ConvertTable>,
 *     geometry?: ConvertGeometry,
 *     warnings: list<string>,
 *     seconds: float|int
 * }
 * @psalm-type ConvertFormat = array{
 *     name: string,
 *     extensions: list<string>,
 *     kind: string,
 *     multi_table: bool,
 *     bytes: bool,
 *     description: string
 * }
 * @psalm-type ClashReport = array{
 *     units: string,
 *     models: list<string>,
 *     elements: int,
 *     triangles: int,
 *     mesh_ms: float|int,
 *     errors: list<ClashError>,
 *     tests: list<ClashTestResult>
 * }
 * @psalm-type ValidationFailure = array{
 *     id: int,
 *     guid?: string,
 *     type?: string,
 *     name?: string,
 *     result: string,
 *     message: string,
 *     values?: array<string, mixed>
 * }
 * @psalm-type ValidationRule = array{
 *     id: string,
 *     name: string,
 *     severity: string,
 *     status: string,
 *     check: string,
 *     scope: int,
 *     applicable: int,
 *     passed: int,
 *     failed: int,
 *     missing: int,
 *     errors: int,
 *     fields_without_value?: list<string>,
 *     failures: list<ValidationFailure>,
 *     truncated: bool,
 *     ...
 * }
 * @psalm-type ValidationReport = array{
 *     name?: string,
 *     schema?: string,
 *     ok: bool,
 *     elements?: int,
 *     ms?: float|int,
 *     summary?: array<string, mixed>,
 *     rules?: list<ValidationRule>,
 *     text?: string
 * }
 * @psalm-type FormulaValue = array{id: int, type?: string, name?: string, value?: mixed, error?: string}
 * @psalm-type FormulaCheck = array{
 *     ok?: bool,
 *     fields?: list<string>,
 *     problem?: array{message: string, line: int, column: int, snippet: string},
 *     functions?: list<string>
 * }
 * @psalm-type ElementRef = array{id: int, guid: string}
 * @psalm-type OpeningRef = array{id: int, fill?: ElementRef}
 * @psalm-type ElementResult = array{id: int, guid: string, openings?: list<OpeningRef>}
 * @psalm-type WriteSummary = array{
 *     entities: int,
 *     elements: int,
 *     spaces: int,
 *     storeys: int,
 *     types: int,
 *     materials: int,
 *     items: int,
 *     triangles: int,
 *     psets: int,
 *     openings: int,
 *     warnings: list<string>
 * }
 * @psalm-type AttributeResult = array{id: int, set: array<string, int>}
 * @psalm-type PropertySetResult = array{element: int, pset: int|null, created: bool}
 * @psalm-type QuantitySetResult = array{element: int, qto: int|null, created: bool}
 * @psalm-type DeleteResult = array{deleted: list<int>, relationships: int, property_sets: int, updated: int}
 * @psalm-type EditorStatus = array{
 *     path: string,
 *     schema: string,
 *     entities: int,
 *     added: int,
 *     changed: int,
 *     deleted: int,
 *     next_id: int,
 *     warnings?: list<string>
 * }
 * @psalm-type SaveResult = array{
 *     path?: string,
 *     bytes: int,
 *     entities: int,
 *     added: int,
 *     changed: int,
 *     deleted: int,
 *     warnings?: list<string>
 * }
 * @psalm-type CreateResult = array{path: string, summary: WriteSummary, results: list<mixed>}
 * @psalm-type EditResult = array{path: string, saved: SaveResult, results: list<mixed>}
 * @psalm-type VersionInfo = array{
 *     abi: int,
 *     version: string,
 *     objects: list<string>,
 *     model_ops: list<string>,
 *     writer_ops: list<string>,
 *     editor_ops: list<string>,
 *     static_ops: list<string>
 * }
 * @psalm-type LogRecord = array{seq: int, time: string|null, level: string, target: string, op?: string, message: string}
 * @psalm-type LogOptions = array{level?: 'off'|'error'|'warn'|'info'|'debug'|'trace'|null, file?: string|null, stderr?: bool|null}
 * @psalm-type LogConfig = array{level: string, file: string|null, stderr: bool, capacity: int, seq: int}
 * @psalm-type DiagnosticsReport = array{
 *     version: string,
 *     abi: int,
 *     host: string,
 *     target: array{os: string, arch: string, family: string, pointer_width: int},
 *     build: string,
 *     threads: int,
 *     log: array{level: string, file: string|null, stderr: bool, installed: bool},
 *     env: list<string>,
 *     recent: list<LogRecord>,
 *     last_error: LogRecord|null
 * }
 * @psalm-type ElementFields = array{
 *     name?: string,
 *     description?: string,
 *     object_type?: string,
 *     tag?: string,
 *     predefined_type?: string,
 *     long_name?: string,
 *     guid?: string,
 *     key?: string,
 *     storey?: string|int,
 *     material?: string|int,
 *     type?: string|int,
 *     color?: string|list<float>,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     overall_height?: float,
 *     overall_width?: float,
 *     attributes?: array<string, mixed>,
 *     psets?: array<string, array<string, mixed>>,
 *     quantities?: array<string, array<string, mixed>>,
 *     ifc_class?: string,
 *     ...
 * }
 * @psalm-type WallOpening = array{
 *     offset: float,
 *     width: float,
 *     height: float,
 *     sill?: float,
 *     kind?: 'door'|'window'|'opening',
 *     name?: string,
 *     fill?: false|array<string, mixed>,
 *     ...
 * }
 * @psalm-type WallOptions = array{
 *     base?: float,
 *     external?: bool,
 *     load_bearing?: bool,
 *     extend_start?: float,
 *     extend_end?: float,
 *     openings?: list<WallOpening>,
 *     name?: string,
 *     description?: string,
 *     object_type?: string,
 *     tag?: string,
 *     predefined_type?: string,
 *     long_name?: string,
 *     guid?: string,
 *     key?: string,
 *     storey?: string|int,
 *     material?: string|int,
 *     type?: string|int,
 *     color?: string|list<float>,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     overall_height?: float,
 *     overall_width?: float,
 *     attributes?: array<string, mixed>,
 *     psets?: array<string, array<string, mixed>>,
 *     quantities?: array<string, array<string, mixed>>,
 *     ifc_class?: string,
 *     ...
 * }
 * @psalm-type SlabOptions = array{
 *     elevation?: float,
 *     holes?: list<list<array{float, float}>>,
 *     class?: string,
 *     name?: string,
 *     description?: string,
 *     object_type?: string,
 *     tag?: string,
 *     predefined_type?: string,
 *     long_name?: string,
 *     guid?: string,
 *     key?: string,
 *     storey?: string|int,
 *     material?: string|int,
 *     type?: string|int,
 *     color?: string|list<float>,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     overall_height?: float,
 *     overall_width?: float,
 *     attributes?: array<string, mixed>,
 *     psets?: array<string, array<string, mixed>>,
 *     quantities?: array<string, array<string, mixed>>,
 *     ifc_class?: string,
 *     ...
 * }
 * @psalm-type SpaceOptions = array{
 *     base?: float,
 *     name?: string,
 *     description?: string,
 *     object_type?: string,
 *     tag?: string,
 *     predefined_type?: string,
 *     long_name?: string,
 *     guid?: string,
 *     key?: string,
 *     storey?: string|int,
 *     material?: string|int,
 *     type?: string|int,
 *     color?: string|list<float>,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     overall_height?: float,
 *     overall_width?: float,
 *     attributes?: array<string, mixed>,
 *     psets?: array<string, array<string, mixed>>,
 *     quantities?: array<string, array<string, mixed>>,
 *     ifc_class?: string,
 *     ...
 * }
 * @psalm-type ColumnOptions = array{
 *     width?: float,
 *     depth?: float,
 *     diameter?: float,
 *     rotation?: float,
 *     base?: float,
 *     name?: string,
 *     description?: string,
 *     object_type?: string,
 *     tag?: string,
 *     predefined_type?: string,
 *     long_name?: string,
 *     guid?: string,
 *     key?: string,
 *     storey?: string|int,
 *     material?: string|int,
 *     type?: string|int,
 *     color?: string|list<float>,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     overall_height?: float,
 *     overall_width?: float,
 *     attributes?: array<string, mixed>,
 *     psets?: array<string, array<string, mixed>>,
 *     quantities?: array<string, array<string, mixed>>,
 *     ifc_class?: string,
 *     ...
 * }
 * @psalm-type BeamOptions = array{
 *     justify?: 'center'|'top'|'bottom',
 *     name?: string,
 *     description?: string,
 *     object_type?: string,
 *     tag?: string,
 *     predefined_type?: string,
 *     long_name?: string,
 *     guid?: string,
 *     key?: string,
 *     storey?: string|int,
 *     material?: string|int,
 *     type?: string|int,
 *     color?: string|list<float>,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     overall_height?: float,
 *     overall_width?: float,
 *     attributes?: array<string, mixed>,
 *     psets?: array<string, array<string, mixed>>,
 *     quantities?: array<string, array<string, mixed>>,
 *     ifc_class?: string,
 *     ...
 * }
 * @psalm-type OpeningFields = array{
 *     fill?: int|array<string, mixed>,
 *     name?: string,
 *     guid?: string,
 *     key?: string,
 *     placement?: array<string, mixed>|list<float>,
 *     items?: list<int>,
 *     extrusions?: list<array<string, mixed>>,
 *     ...
 * }
 * @psalm-type StoreyFields = array{long_name?: string, guid?: string, key?: string, psets?: array<string, array<string, mixed>>, ...}
 * @psalm-type MaterialFields = array{category?: string, ...}
 * @psalm-type TypeFields = array{
 *     predefined_type?: string,
 *     element_type?: string,
 *     tag?: string,
 *     material?: string|int,
 *     psets?: array<string, array<string, mixed>>,
 *     guid?: string,
 *     key?: string,
 *     ...
 * }
 * @psalm-type WriterOptions = array{
 *     project?: string,
 *     site?: string,
 *     building?: string,
 *     author?: string,
 *     organization?: string,
 *     application?: string,
 *     application_version?: string,
 *     timestamp?: int,
 *     seed?: int,
 *     project_key?: string,
 *     ...
 * }
 * @psalm-type CreateOptions = array{
 *     schema?: 'IFC4'|'IFC2X3'|'IFC4X3',
 *     units?: 'm'|'cm'|'mm'|'ft'|'in',
 *     overwrite?: bool,
 *     project?: string,
 *     site?: string,
 *     building?: string,
 *     author?: string,
 *     organization?: string,
 *     application?: string,
 *     application_version?: string,
 *     timestamp?: int,
 *     seed?: int,
 *     project_key?: string,
 *     ...
 * }
 */
final class Types
{
    private function __construct()
    {
    }
}

/** The C ABI through FFI (internal; used by Handle, Records and the functions below). */
final class Native
{
    // The ABI declarations, as in the fixed ifcnext.h: the stream type is `ifcnext_stream_t`
    // (the original `typedef ... ifcnext_stream` clashed with the function of the same
    // name). PHP FFI cannot read the header itself because it does not run the preprocessor.
    private const CDEF = <<<'C'
typedef struct ifcnext_handle ifcnext_handle;
typedef struct ifcnext_stream ifcnext_stream_t;
typedef struct ifcnext_bytes { uint8_t *ptr; size_t len; } ifcnext_bytes;
uint32_t ifcnext_abi_version(void);
int32_t ifcnext_new(const char *request, ifcnext_handle **out, ifcnext_bytes *out_json);
int32_t ifcnext_call(ifcnext_handle *handle, const char *request, const uint8_t *in, size_t in_len, ifcnext_bytes *out_json, ifcnext_bytes *out_bin);
int32_t ifcnext_stream(ifcnext_handle *handle, const char *request, const uint8_t *in, size_t in_len, ifcnext_stream_t **out, ifcnext_bytes *out_json);
int32_t ifcnext_next(ifcnext_stream_t *stream, ifcnext_bytes *out_json, ifcnext_bytes *out_bin);
void ifcnext_stream_close(ifcnext_stream_t *stream);
void ifcnext_close(ifcnext_handle *handle);
void ifcnext_free(ifcnext_bytes bytes);
C;

    private static ?FFI $ffi = null;

    /**
     * Whether this Linux uses musl libc (Alpine, ...): the glibc build must not be loaded there.
     * The libc mapped into this process decides (a glibc system may also have musl installed).
     *
     * @return bool
     */
    public static function isMusl(): bool
    {
        $maps = @file_get_contents('/proc/self/maps');
        if (is_string($maps) && $maps !== '') {
            return (bool) preg_match('#/ld-musl-|/libc\.musl-#', $maps);
        }
        return (glob('/lib/ld-musl-*') ?: []) !== [] && (glob('/lib*/ld-linux*') ?: []) === [];
    }

    /**
     * The loaded library (loaded on first use): IFCNEXT_LIB, else native/<rid>/ next to this file.
     *
     * @return FFI The FFI instance bound to the ifcnext C ABI.
     * @throws \RuntimeException When no library is found (e.g. musl Linux without a musl build)
     *   or the library's ABI version is not 1.
     */
    public static function ffi(): FFI
    {
        if (self::$ffi === null) {
            $name = match (PHP_OS_FAMILY) {
                'Windows' => 'ifcnext.dll',
                'Darwin' => 'libifcnext.dylib',
                default => 'libifcnext.so',
            };
            // IFCNEXT_LIB (a path), else the library packed with this file (native/<rid>/). Never
            // searched by name: the loader path includes the current directory on Windows.
            $rid = match (PHP_OS_FAMILY) {
                'Windows' => 'win',
                'Darwin' => 'osx',
                default => self::isMusl() ? 'linux-musl' : 'linux',
            } . '-' . (preg_match('/arm64|aarch64/i', php_uname('m')) ? 'arm64' : 'x64');
            $lib = getenv('IFCNEXT_LIB') ?: '';
            if ($lib === '') {
                $bundled = __DIR__ . "/native/$rid/$name";
                if (!is_file($bundled)) {
                    throw new \RuntimeException(str_starts_with($rid, 'linux-musl')
                        ? "ifcnext: musl libc detected, but there is no musl build at $bundled (the glibc build cannot be used); set IFCNEXT_LIB to a musl build of $name"
                        : "ifcnext: no native library for $rid at $bundled; set IFCNEXT_LIB to the path of $name");
                }
                $lib = $bundled;
            }
            self::$ffi = FFI::cdef(self::CDEF, $lib);
            $v = self::$ffi->ifcnext_abi_version();
            if ($v !== 1) {
                throw new \RuntimeException("ifcnext ABI $v loaded, binding expects 1");
            }
        }
        return self::$ffi;
    }

    /**
     * Copy a returned buffer into a PHP string and free it.
     *
     * @param mixed $b An ifcnext_bytes FFI struct.
     * @return string The bytes (empty when the buffer was empty).
     */
    public static function take($b): string
    {
        $s = ($b->len > 0 && !FFI::isNull($b->ptr)) ? FFI::string($b->ptr, $b->len) : '';
        self::ffi()->ifcnext_free($b);
        return $s;
    }

    /**
     * Decode a reply and turn a negative status into an exception.
     *
     * @param int $status The ABI status code.
     * @param string $json The JSON reply.
     * @return mixed The decoded reply (arrays for JSON objects).
     * @throws IfcException When $status is negative.
     * @throws \JsonException When the reply is not valid JSON.
     */
    public static function check(int $status, string $json): mixed
    {
        $doc = $json === '' ? null : json_decode($json, true, 512, JSON_THROW_ON_ERROR);
        if ($status < 0) {
            $e = is_array($doc) ? ($doc['error'] ?? []) : [];
            throw new IfcException($e['code'] ?? ($status === -2 ? 'panic' : 'error'), $e['message'] ?? "status $status");
        }
        return $doc;
    }

    /**
     * The JSON request of an operation; null arguments are left out.
     *
     * @param string $op Operation name.
     * @param array<string, mixed> $args Request fields.
     * @return string The JSON request.
     * @throws \JsonException When the arguments cannot be encoded.
     */
    public static function request(string $op, array $args): string
    {
        $args = array_filter($args, fn ($v) => $v !== null);
        return json_encode(['op' => $op] + $args, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
    }

    /**
     * Run an operation on a handle (null: a stateless operation).
     *
     * @param mixed $h The native handle, or null.
     * @param string $op Operation name.
     * @param array<string, mixed> $args Request fields.
     * @param string $input Binary input (e.g. mesh buffers).
     * @return array{0: mixed, 1: string} The decoded reply and the binary side buffer.
     * @throws IfcException When the operation fails.
     */
    public static function callRaw($h, string $op, array $args, string $input = ''): array
    {
        $f = self::ffi();
        $j = $f->new('ifcnext_bytes');
        $b = $f->new('ifcnext_bytes');
        [$p, $n] = self::input($input);
        $st = $f->ifcnext_call($h, self::request($op, $args), $p, $n, FFI::addr($j), FFI::addr($b));
        $json = self::take($j);
        $bin = self::take($b);
        return [self::check($st, $json), $bin];
    }

    /**
     * A native copy of binary input.
     *
     * @param string $data The bytes.
     * @return array{0: mixed, 1: int} The buffer (null when empty) and its length.
     */
    public static function input(string $data): array
    {
        if ($data === '') {
            return [null, 0];
        }
        $buf = self::ffi()->new('uint8_t[' . strlen($data) . ']');
        FFI::memcpy($buf, $data, strlen($data));
        return [$buf, strlen($data)];
    }
}

/** Any ABI object (model, writer, editor): generic call / stream. */
class Handle
{
    private $h;

    /**
     * The reply of the open operation (kind, path, schema, operations).
     *
     * @var array<string, mixed>|null
     */
    public readonly mixed $description;

    /**
     * Opens an ABI object with $op (open, open.stream, writer.new, editor.open).
     *
     * @param string $op The opening operation.
     * @param array<string, mixed> $args Request fields.
     * @param \Closure|null $load Runs on the new object before it is returned (e.g. sends a
     *        model's bytes); its result becomes the description. The object is closed if it throws.
     * @throws IfcException When the object cannot be opened.
     */
    protected function __construct(string $op, array $args, ?\Closure $load = null)
    {
        $f = Native::ffi();
        $out = $f->new('ifcnext_handle*');
        $j = $f->new('ifcnext_bytes');
        $st = $f->ifcnext_new(Native::request($op, $args), FFI::addr($out), FFI::addr($j));
        $description = Native::check($st, Native::take($j));
        $this->h = $out;
        if ($load !== null) {
            try {
                $description = $load($this);
            } catch (\Throwable $e) {
                $this->close();
                throw $e;
            }
        }
        $this->description = $description;
    }

    private function live()
    {
        if ($this->h === null) {
            throw new IfcException('closed', 'handle is closed');
        }
        return $this->h;
    }

    /**
     * Whether close() was called.
     *
     * @return bool
     */
    public function isClosed(): bool
    {
        return $this->h === null;
    }

    /**
     * Runs an operation by name and returns the reply with its binary payload.
     *
     * @param string $op Operation name, see docs/ABI.md.
     * @param array<string, mixed> $args Request fields; null values are left out.
     * @param string $input Binary input (e.g. mesh buffers).
     * @return array{0: mixed, 1: string} The decoded reply and the binary side buffer.
     * @throws IfcException When the operation fails or the handle is closed.
     */
    public function callRaw(string $op, array $args = [], string $input = ''): array
    {
        return Native::callRaw($this->live(), $op, $args, $input);
    }

    /**
     * Runs an operation by name, e.g. call('group', ['by' => ['storey']]).
     *
     * @param string $op Operation name, see docs/ABI.md.
     * @param array<string, mixed> $args Request fields; null values are left out.
     * @return mixed The decoded reply.
     * @throws IfcException When the operation fails or the handle is closed.
     */
    public function call(string $op, array $args = []): mixed
    {
        return $this->callRaw($op, $args)[0];
    }

    /**
     * A streaming operation by name, one record at a time; request errors are thrown here, eagerly.
     *
     * @param string $op Streaming operation name (elements, entities).
     * @param array<string, mixed> $args Request fields; null values are left out.
     * @param string $input Binary input.
     * @return Records<mixed> The lazy records.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function stream(string $op, array $args = [], string $input = ''): Records
    {
        $f = Native::ffi();
        $out = $f->new('ifcnext_stream_t*');
        $j = $f->new('ifcnext_bytes');
        [$p, $n] = Native::input($input);
        $st = $f->ifcnext_stream($this->live(), Native::request($op, $args), $p, $n, FFI::addr($out), FFI::addr($j));
        Native::check($st, Native::take($j));
        return new Records($out);
    }

    /**
     * Closes the object (a writer completes its file; an editor discards unsaved edits). Idempotent.
     *
     * @return void
     */
    public function close(): void
    {
        if ($this->h !== null) {
            Native::ffi()->ifcnext_close($this->h);
            $this->h = null;
        }
    }

    /** Releases the native object if close() was not called. */
    public function __destruct()
    {
        $this->close();
    }
}

/**
 * A lazy stream of JSON records (foreach-able); closes itself at the end or on error.
 *
 * @template T
 * @implements \IteratorAggregate<int, T>
 */
final class Records implements \IteratorAggregate
{
    /**
     * Wraps a native stream (from Handle::stream).
     *
     * @param mixed $s The native stream.
     */
    public function __construct(private $s)
    {
    }

    /**
     * The records, one at a time.
     *
     * @return \Generator<int, T, mixed, void>
     * @throws IfcException When reading a record fails (the stream is closed first).
     */
    public function getIterator(): \Generator
    {
        $f = Native::ffi();
        while ($this->s !== null) {
            $j = $f->new('ifcnext_bytes');
            $b = $f->new('ifcnext_bytes');
            $st = $f->ifcnext_next($this->s, FFI::addr($j), FFI::addr($b));
            $json = Native::take($j);
            Native::take($b);
            if ($st === 1) {
                $this->close();
                return;
            }
            try {
                $rec = Native::check($st, $json);
            } catch (IfcException $e) {
                $this->close();
                throw $e;
            }
            yield $rec;
        }
    }

    /**
     * Stops the stream early and releases it. Idempotent.
     *
     * @return void
     */
    public function close(): void
    {
        if ($this->s !== null) {
            Native::ffi()->ifcnext_stream_close($this->s);
            $this->s = null;
        }
    }

    /** Releases the stream if it was not exhausted. */
    public function __destruct()
    {
        $this->close();
    }
}

/**
 * A read-only IFC model (IFC2X3, IFC4, IFC4X3). The file is memory-mapped, not loaded, so
 * opening is instant and files larger than RAM work.
 *
 *   $m = Ifcnext\Model::open('model.ifc');
 *   echo $m->info()['schema'], ': ', $m->count(types: ['IfcWall']), " walls\n";
 *   foreach ($m->elements(types: ['IfcDoor'], select: ['guid', 'name', 'storey']) as $door) {
 *       echo "{$door['guid']} {$door['name']} on {$door['storey']}\n";
 *   }
 *   $m->close();
 *
 * @psalm-import-type ModelInfo from Types
 * @psalm-import-type EntityRecord from Types
 * @psalm-import-type ElementRecord from Types
 * @psalm-import-type GroupResult from Types
 * @psalm-import-type TreeNode from Types
 * @psalm-import-type ClashReport from Types
 * @psalm-import-type ConvertReport from Types
 * @psalm-import-type ValidationReport from Types
 * @psalm-import-type FormulaValue from Types
 */
final class Model extends Handle
{
    /**
     * Opens an IFC file (STEP, .ifc, or .ifc.gz).
     *
     * @param string $path Path of the .ifc file.
     * @return self The model; close() it when done.
     * @throws IfcException When the file cannot be read (io, ifc).
     */
    public static function open(string $path): self
    {
        return new self('open', ['path' => $path]);
    }

    /**
     * Opens an IFC model held in memory (plain or gzip), with no file on disk.
     *
     * @param string $data The whole file (binary string), or the file compressed with gzip.
     * @param string|null $name What description['path'] shows (e.g. the object's URL).
     * @return self The model; close() it when done.
     * @throws IfcException When the bytes are not an IFC file (ifc).
     */
    public static function openBytes(string $data, ?string $name = null): self
    {
        return self::fromPieces([$data], strlen($data), $name);
    }

    /**
     * Opens an IFC model from a stream, read 1 MB at a time (plain or gzip): a stream resource
     * (fopen() of a file, of https://..., of s3://... with the AWS SDK's stream wrapper), a PSR-7
     * StreamInterface (Guzzle, the AWS and Azure SDKs' bodies), or any iterable of string pieces.
     * Only one piece is held in PHP memory at a time.
     *
     * @param mixed $stream A stream resource, an object with read($n) and eof(), or an iterable of strings.
     * @param int|null $size Bytes expected (e.g. Content-Length), so memory is reserved once.
     * @param string|null $name What description['path'] shows (e.g. the object's URL).
     * @return self The model; close() it when done.
     * @throws IfcException When the data is not an IFC file (ifc), or reading fails (io).
     */
    public static function openStream(mixed $stream, ?int $size = null, ?string $name = null): self
    {
        if (is_resource($stream)) {
            $pieces = (function () use ($stream) {
                while (!feof($stream)) {
                    $piece = fread($stream, 1 << 20);
                    if ($piece === false) {
                        throw new IfcException('io', 'reading the stream failed');
                    }
                    yield $piece;
                }
            })();
        } elseif (is_object($stream) && method_exists($stream, 'read') && method_exists($stream, 'eof')) {
            $pieces = (function () use ($stream) {
                while (!$stream->eof()) {
                    yield $stream->read(1 << 20);
                }
            })();
        } elseif (is_iterable($stream)) {
            $pieces = $stream;
        } else {
            throw new \InvalidArgumentException('openStream: a stream resource, a PSR-7 stream or an iterable of strings');
        }
        return self::fromPieces($pieces, $size, $name);
    }

    /**
     * @param iterable<string> $pieces The file, in order.
     * @throws IfcException
     */
    private static function fromPieces(iterable $pieces, ?int $size, ?string $name): self
    {
        return new self('open.stream', ['size' => $size, 'name' => $name], function (Handle $m) use ($pieces) {
            foreach ($pieces as $piece) {
                if ($piece !== '') {
                    $m->callRaw('append', [], $piece);
                }
            }
            return $m->call('finish');
        });
    }

    /**
     * Schema, entity count, file size and the number of entities of each IFC type.
     *
     * @return ModelInfo
     * @throws IfcException When the model is closed.
     */
    public function info(): array
    {
        return $this->call('info');
    }

    /**
     * Counts elements; answered from the index when there are no filters.
     *
     * @param list<string>|null $types IFC classes, e.g. ['IfcWall', 'IfcDoor'] (case-insensitive, subtypes not included).
     * @param list<string>|null $where Filters, all must match: 'Pset_WallCommon.IsExternal=true',
     *     'Qto_WallBaseQuantities.NetVolume>2.5', 'storey=Level 1', 'Pset_DoorCommon.FireRating?' (exists).
     * @return int The number of matching elements.
     * @throws IfcException When a filter is invalid (bad_request) or the model is closed.
     */
    public function count(?array $types = null, ?array $where = null): int
    {
        return $this->call('count', ['types' => $types, 'where' => $where])['count'];
    }

    /**
     * Raw entity records by STEP id (#12 is 12); a missing id gives null. See getEntity() for one record.
     *
     * @param int ...$ids STEP ids.
     * @return list<EntityRecord|null> One record (or null) per id, in order.
     * @throws IfcException When the model is closed.
     */
    public function get(int ...$ids): array
    {
        return $this->call('get', ['ids' => $ids]);
    }

    /**
     * One entity by STEP id (#12 is 12), or null when there is none.
     *
     * @param int $id STEP id.
     * @return EntityRecord|null
     * @throws IfcException When the model is closed.
     */
    public function getEntity(int $id): ?array
    {
        $r = $this->get($id)[0] ?? null;
        return is_array($r) ? $r : null;
    }

    /**
     * Elements (products with a GlobalId) as a lazy sequence; nothing is held in memory.
     *
     * @param list<string>|null $types IFC classes, e.g. ['IfcWall']; all elements when null.
     * @param list<string>|null $where Filters, as for count().
     * @param list<string>|null $select Fields to return: id, guid, type, name, storey, container, props,
     *     or one property as 'Pset.Name' (returned under that key).
     * @param int|null $limit Stop after this many records.
     * @return Records<ElementRecord>
     * @throws IfcException When the request is invalid (bad_request), eagerly, or the model is closed.
     */
    public function elements(?array $types = null, ?array $where = null, ?array $select = null, ?int $limit = null): Records
    {
        return $this->stream('elements', ['types' => $types, 'where' => $where, 'select' => $select, 'limit' => $limit]);
    }

    /**
     * Every entity of one IFC type (or all), as a lazy sequence of raw records.
     *
     * @param string|null $type An IFC type such as 'IfcCartesianPoint'; every entity when null.
     * @return Records<EntityRecord>
     * @throws IfcException When the model is closed.
     */
    public function entities(?string $type = null): Records
    {
        return $this->stream('entities', ['type' => $type]);
    }

    /**
     * Counts (and sums) elements grouped by fields, like SQL GROUP BY.
     *
     * @param list<string> $by Grouping fields: storey, type, name, or a property 'Pset.Name'.
     * @param list<string>|null $types IFC classes to include.
     * @param list<string>|null $where Filters, as for count().
     * @param list<string>|null $sum Numeric properties to add up per group, e.g. 'Qto_WallBaseQuantities.NetVolume'.
     * @return GroupResult
     * @throws IfcException When a field or filter is invalid (bad_request) or the model is closed.
     */
    public function group(array $by, ?array $types = null, ?array $where = null, ?array $sum = null): array
    {
        return $this->call('group', ['by' => $by, 'types' => $types, 'where' => $where, 'sum' => $sum]);
    }

    /**
     * The spatial structure: project, site, building, storeys, spaces and the elements in them.
     *
     * @return list<TreeNode> One root per IfcProject; each object appears once.
     * @throws IfcException When the model is closed.
     */
    public function tree(): array
    {
        return $this->call('tree');
    }

    /**
     * The project's units, and the unit of each property field that has one (the unit named on
     * the property, else the project's unit of the value's kind).
     *
     *   $m->units(['Qto_WallBaseQuantities.Length']); // ['project' => ['LENGTHUNIT' => 'mm', ...],
     *                                                 //  'fields' => ['Qto_WallBaseQuantities.Length' => 'mm']]
     *
     * @param list<string> $fields 'Pset.Property' names, as for elements() select.
     * @return array{project: array<string, string>, fields: array<string, string>}
     * @throws IfcException When a field is invalid (bad_request) or the model is closed.
     */
    public function units(array $fields = []): array
    {
        return $this->call('units', ['fields' => array_values($fields)]);
    }

    /**
     * Clash detection inside this model: hard clashes, clearance, duplicates.
     *
     *   $m->clash([['kind' => 'clearance', 'tolerance' => 0.05, 'a' => ['types' => ['IfcPipeSegment']]]]);
     *
     * @param list<array<string, mixed>> $tests The tests, each ['kind' => 'hard'|'clearance'|'duplicate',
     *     'name'?, 'tolerance'? (m), 'a'?/'b'? => ['models'?, 'types'?, 'where'?], 'ignore'? => ['same'?,
     *     'related'?, 'same_model'?], 'limit'?] (see docs/ABI.md).
     * @param string|null $name The model's name in the report; null uses the file name without .ifc.
     * @return ClashReport
     * @throws IfcException When a test is invalid (bad_request) or the model is closed.
     */
    public function clash(array $tests, ?string $name = null): array
    {
        return $this->call('clash', ['tests' => array_values($tests), 'name' => $name]);
    }

    /**
     * Converts this model to another format, written to $output (its extension gives the format
     * unless $options has 'format'): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb),
     * a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
     *
     *   $m->convert('walls.xlsx', ['types' => ['IfcWall'], 'wide' => true]);
     *
     * @param string $output The file to write.
     * @param array<string, mixed> $options The fields of docs/ABI.md, "convert": types, where, tables,
     *     wide, select, overwrite, activities, y_up, center, ...
     * @return ConvertReport
     * @throws IfcException "exists" when the file exists and overwrite is off; "bad_request" for a bad
     *     option or a model the format cannot hold (XER without tasks, ...).
     */
    public function convert(string $output, array $options = []): array
    {
        return $this->call('convert', ['output' => $output] + $options);
    }

    /**
     * Converts this model to bytes in memory (every format but obj and duckdb).
     *
     * @param string $format csv, tsv, json, ndjson, xlsx, sqlite, parquet, xer, stl, glb, gltf or usd.
     * @param array<string, mixed> $options As for convert().
     * @return array{0: string, 1: ConvertReport} The bytes and their report.
     */
    public function convertBytes(string $format, array $options = []): array
    {
        unset($options['output']);
        [$report, $bytes] = $this->callRaw('convert', ['format' => $format] + $options);
        return [$bytes, $report];
    }

    /**
     * Checks this model's data against rules. A rule is a formula over an element's attributes,
     * properties and relations, with regular expressions; a missing value is null, and a check
     * that reads null counts as "missing", not as passed.
     *
     *   $r = $m->validate([
     *       'IfcDoor, IfcWindow: exists([Identity Data].[Mark])',
     *       ['id' => 'T', 'types' => 'IfcWall', 'check' => '[Tag] is not null', 'message' => '{[Name]} has no tag'],
     *   ]);
     *
     * @param array<mixed>|string $rules A list of rules (strings "TYPES: FORMULA" or arrays with types,
     *     where, if, check, message, severity, id, name), a rule set ['name' => ..., 'rules' => [...]],
     *     or text (JSON, an IDS file, a CSV check table, or one formula per line).
     * @param array<string, mixed> $options The fields of docs/ABI.md, "validate": max_failures, values,
     *     ids, only, severity, format ('json', 'csv' or 'text': then the reply is ['ok', 'text']).
     * @return ValidationReport
     * @throws IfcException "bad_request" for a rule that does not compile (the message shows where).
     */
    public function validate(array|string $rules, array $options = []): array
    {
        return $this->call('validate', ['rules' => $rules] + $options);
    }

    /**
     * The value of a formula on each element (or once, for a model formula); try a formula
     * before writing a rule.
     *
     *   $m->evaluate('[Host].[Name]', ['IfcDoor'], null, 5);
     *
     * @param string $formula The formula.
     * @param list<string>|string|null $types Entity types; null: every element.
     * @param list<string>|string|null $where Filters (FIELD OP VALUE).
     * @param int|null $limit At most this many elements.
     * @return list<FormulaValue> One per element: id, type, name, and value or error.
     * @throws IfcException "bad_request" for a formula that does not compile.
     */
    public function evaluate(string $formula, array|string|null $types = null, array|string|null $where = null, ?int $limit = null): array
    {
        return $this->call('evaluate', ['formula' => $formula, 'types' => $types, 'where' => $where, 'limit' => $limit])['values'];
    }
}

/**
 * The building operations shared by Writer and Editor. Lengths are in the file's units;
 * heights (base, elevation, sill, z of beam/box) are relative to the storey; building
 * operations use the last storey unless 'storey' names another. $fields are extra request
 * fields (name, material, type, color, psets, quantities, key, ...), see docs/ABI.md and
 * the option shapes in Types; 'ifc_class' is sent as "class".
 *
 * @psalm-import-type ElementResult from Types
 * @psalm-import-type OpeningRef from Types
 * @psalm-import-type ElementFields from Types
 * @psalm-import-type WallOptions from Types
 * @psalm-import-type SlabOptions from Types
 * @psalm-import-type SpaceOptions from Types
 * @psalm-import-type ColumnOptions from Types
 * @psalm-import-type BeamOptions from Types
 * @psalm-import-type OpeningFields from Types
 * @psalm-import-type StoreyFields from Types
 * @psalm-import-type MaterialFields from Types
 * @psalm-import-type TypeFields from Types
 */
abstract class Building extends Handle
{
    /**
     * Request fields: 'ifc_class' sent as "class"; empty psets/properties/quantities as {} (not []).
     *
     * @param array<array-key, mixed> $fields Request fields.
     * @return array<string, mixed> The fields as sent.
     */
    public static function fields(array $fields): array
    {
        $out = [];
        foreach ($fields as $k => $v) {
            $k = $k === 'ifc_class' ? 'class' : (string) $k;
            if (is_array($v) && in_array($k, ['psets', 'properties', 'quantities'], true)) {
                if ($k === 'psets') {
                    $v = array_map(fn ($p) => is_array($p) && $p === [] ? new \stdClass() : $p, $v);
                }
                $v = $v === [] ? new \stdClass() : $v;
            }
            $out[$k] = $v;
        }
        return $out;
    }

    /**
     * Any writer or editor operation by name; returns the decoded reply.
     *
     * @param string $op Operation name, see docs/ABI.md.
     * @param array<string, mixed> $args Request fields ('ifc_class' is sent as "class"); null values are left out.
     * @return mixed The decoded reply.
     * @throws IfcException When the operation fails or the handle is closed.
     */
    public function call(string $op, array $args = []): mixed
    {
        return parent::call($op, self::fields($args));
    }

    /**
     * A storey (IfcBuildingStorey); the same name returns the existing one.
     *
     * @param string $name Storey name, e.g. 'Level 1'.
     * @param float $elevation Elevation of the storey.
     * @param StoreyFields $fields Extra fields: long_name, guid, key, psets.
     * @return int The storey id.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function storey(string $name, float $elevation = 0.0, array $fields = []): int
    {
        return $this->call('storey', ['name' => $name, 'elevation' => $elevation] + $fields)['id'];
    }

    /**
     * A material; the same name returns the existing one.
     *
     * @param string $name Material name, e.g. 'Concrete'.
     * @param string|list<float>|null $color "#RRGGBB" / "#RRGGBBAA" or [r, g, b] (0..1).
     * @param MaterialFields $fields Extra fields: category.
     * @return int The material id.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function material(string $name, mixed $color = null, array $fields = []): int
    {
        return $this->call('material', ['name' => $name, 'color' => $color] + $fields)['id'];
    }

    /**
     * An element type (IfcWallType, IfcDoorType, ...) that elements can reference by id or name.
     *
     * @param string $ifcClass 'IfcWall' or 'IfcWallType', ...
     * @param string|null $name Type name.
     * @param TypeFields $fields Extra fields: predefined_type, element_type, tag, material, psets, guid, key.
     * @return int The type id.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function type(string $ifcClass, ?string $name = null, array $fields = []): int
    {
        return $this->call('type', ['class' => $ifcClass, 'name' => $name] + $fields)['id'];
    }

    /**
     * A triangle mesh that elements can use as geometry ('items').
     *
     * @param list<float> $positions Flat x, y, z positions.
     * @param list<int> $indices 0-based triangle indices, three per triangle.
     * @param string|list<float>|null $color Colour of the mesh.
     * @return int The geometry item id.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function mesh(array $positions, array $indices, mixed $color = null): int
    {
        return $this->call('mesh', ['positions' => array_values($positions), 'indices' => array_values($indices), 'color' => $color])['item'];
    }

    /**
     * An extruded profile that elements can use as geometry ('items').
     *
     * @param array<string, mixed> $profile ['type' => 'rectangle', 'x' => .., 'y' => ..] or ['type' => 'circle', 'radius' => ..], ...
     * @param float $depth Extrusion depth.
     * @param array<string, mixed>|null $position Placement of the profile (['origin' => [x, y, z], ...]).
     * @param list<float>|null $direction Extrusion direction [x, y, z] (default up).
     * @param string|list<float>|null $color Colour.
     * @return int The geometry item id.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function extrusion(array $profile, float $depth, ?array $position = null, ?array $direction = null, mixed $color = null): int
    {
        return $this->call('extrusion', ['profile' => $profile, 'depth' => $depth, 'position' => $position, 'direction' => $direction, 'color' => $color])['item'];
    }

    /**
     * Any element in world coordinates (items, extrusions, meshes, placement, openings, ...).
     *
     * @param string $ifcClass IFC class, e.g. 'IfcWall', 'IfcFurniture'; unknown classes become
     *     IfcBuildingElementProxy with a warning.
     * @param ElementFields $fields Element fields.
     * @return ElementResult
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function element(string $ifcClass, array $fields = []): array
    {
        return $this->call('element', ['class' => $ifcClass] + $fields);
    }

    /**
     * Cuts an opening into $host; 'fill' is an element id or an element request.
     *
     * @param int $host The element to cut.
     * @param OpeningFields $fields Geometry as for element() (world coordinates), name, guid, key, fill.
     * @return OpeningRef The opening id, and the fill (door or window) when there is one.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function opening(int $host, array $fields = []): array
    {
        return $this->call('opening', ['host' => $host] + $fields);
    }

    /**
     * A property set or element quantity on an element, storey name, "project", "site" or "building".
     *
     * @param int|string $element Element id, or a name as above.
     * @param string $name Set name, e.g. 'Pset_WallCommon'.
     * @param array<string, mixed>|null $properties Name => value (string, bool, number, or ['type' => 'IfcLengthMeasure', 'value' => 2.5]).
     * @param array<string, mixed>|null $quantities Name => value for an element quantity (Qto_*).
     * @return int|null The set id, or null when it was empty.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function pset(mixed $element, string $name, ?array $properties = null, ?array $quantities = null): ?int
    {
        return $this->call('pset', ['element' => $element, 'name' => $name, 'properties' => $properties, 'quantities' => $quantities])['id'];
    }

    /**
     * A straight wall from $start to $end, with doors and windows ('openings'), base quantities
     * and Pset_WallCommon.
     *
     *   $w->wall([0, 0], [6000, 0], 200, 3000, ['external' => true, 'openings' => [
     *       ['offset' => 1000, 'width' => 900, 'height' => 2100]]]);
     *
     * @param array{0: float, 1: float}|list<float> $start Plan point [x, y].
     * @param array{0: float, 1: float}|list<float> $end Plan point [x, y].
     * @param float $thickness Wall thickness.
     * @param float $height Wall height.
     * @param WallOptions $fields base, external, load_bearing, extend_start, extend_end, openings, and element fields.
     * @return ElementResult The wall, with its openings in request order.
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function wall(array $start, array $end, float $thickness, float $height, array $fields = []): array
    {
        return $this->call('wall', ['start' => $start, 'end' => $end, 'thickness' => $thickness, 'height' => $height] + $fields);
    }

    /**
     * A slab (or 'ifc_class' => 'IfcRoof', 'IfcCovering', ...) from a rectangle or outline; its top is at 'elevation'.
     *
     * @param float $thickness Slab thickness.
     * @param list<float>|null $rect Rectangle [x0, y0, x1, y1].
     * @param list<list<float>>|null $outline Outline [[x, y], ...] (instead of $rect).
     * @param SlabOptions $fields elevation, holes, class / ifc_class, and element fields.
     * @return ElementResult
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function slab(float $thickness, ?array $rect = null, ?array $outline = null, array $fields = []): array
    {
        return $this->call('slab', ['thickness' => $thickness, 'rect' => $rect, 'outline' => $outline] + $fields);
    }

    /**
     * A space (room, IfcSpace) from a rectangle or outline; 'name' is the room number, 'long_name' the room name.
     *
     * @param float $height Space height.
     * @param list<float>|null $rect Rectangle [x0, y0, x1, y1].
     * @param list<list<float>>|null $outline Outline [[x, y], ...] (instead of $rect).
     * @param SpaceOptions $fields base, and element fields.
     * @return ElementResult
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function space(float $height, ?array $rect = null, ?array $outline = null, array $fields = []): array
    {
        return $this->call('space', ['height' => $height, 'rect' => $rect, 'outline' => $outline] + $fields);
    }

    /**
     * A column at a plan point: rectangular ('width', 'depth') or round ('diameter'); 'rotation' in degrees.
     *
     * @param list<float> $at Plan point [x, y].
     * @param float $height Column height.
     * @param ColumnOptions $fields width / depth or diameter, rotation, base, and element fields.
     * @return ElementResult
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function column(array $at, float $height, array $fields = []): array
    {
        return $this->call('column', ['at' => $at, 'height' => $height] + $fields);
    }

    /**
     * A beam between two 3D points (z relative to the storey).
     *
     * @param list<float> $start [x, y, z].
     * @param list<float> $end [x, y, z].
     * @param float $width Section width.
     * @param float $height Section height.
     * @param BeamOptions $fields justify (center, top, bottom), and element fields.
     * @return ElementResult
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function beam(array $start, array $end, float $width, float $height, array $fields = []): array
    {
        return $this->call('beam', ['start' => $start, 'end' => $end, 'width' => $width, 'height' => $height] + $fields);
    }

    /**
     * A box-shaped element (furniture, equipment, ...) from its min and max corners.
     *
     * @param string $ifcClass IFC class, e.g. 'IfcFurniture', 'IfcSanitaryTerminal'.
     * @param list<float> $min [x, y, z].
     * @param list<float> $max [x, y, z].
     * @param ElementFields $fields Element fields.
     * @return ElementResult
     * @throws IfcException When the request is invalid or the handle is closed.
     */
    public function box(string $ifcClass, array $min, array $max, array $fields = []): array
    {
        return $this->call('box', ['class' => $ifcClass, 'min' => $min, 'max' => $max] + $fields);
    }
}

/**
 * Create an IFC file ({"op":"writer.new"}). Every method writes at once; finish()
 * (or close(), or the destructor) completes the file.
 *
 *   $w = new Ifcnext\Writer('flat.ifc', units: 'mm', options: ['project' => 'Flat']);
 *   $w->storey('Level 1', 0);
 *   $w->wall([0, 0], [6000, 0], 200, 3000, ['external' => true, 'openings' => [
 *       ['offset' => 1000, 'width' => 900, 'height' => 2100],
 *       ['offset' => 3000, 'width' => 1500, 'height' => 1200, 'sill' => 900]]]);
 *   $w->slab(200, rect: [0, 0, 6000, 4000]);
 *   $summary = $w->finish();
 *   $w->close();
 *
 * Lengths are in $units.
 *
 * @psalm-import-type WriteSummary from Types
 * @psalm-import-type WriterOptions from Types
 */
final class Writer extends Building
{
    /**
     * The summary once the file is finished.
     *
     * @var WriteSummary|null
     */
    public ?array $summary = null;

    /**
     * Starts a new IFC file.
     *
     * @param string $path Output .ifc path.
     * @param string $schema 'IFC4' (default), 'IFC2X3' or 'IFC4X3'.
     * @param string $units Length unit of every coordinate: m, cm, mm, ft, in.
     * @param WriterOptions $options project, site, building, author, organization, application,
     *     application_version, timestamp, seed, project_key.
     * @throws IfcException When the file cannot be created or an option is invalid.
     */
    public function __construct(string $path, string $schema = 'IFC4', string $units = 'm', array $options = [])
    {
        parent::__construct('writer.new', ['path' => $path, 'schema' => $schema, 'units' => $units] + $options);
    }

    /**
     * Complete the file; returns the summary (counts and warnings). Cached; later operations fail.
     *
     * @return WriteSummary
     * @throws IfcException When finishing fails or the writer is closed.
     */
    public function finish(): array
    {
        if ($this->summary === null) {
            $this->summary = $this->call('finish');
        }
        return $this->summary;
    }

    /**
     * Finishes the file if needed, then releases the handle (always). Idempotent.
     *
     * @return void
     * @throws IfcException When finishing the file fails (the handle is released anyway).
     */
    public function close(): void
    {
        if ($this->isClosed()) {
            return;
        }
        try {
            if ($this->summary === null) {
                $this->finish();
            }
        } finally {
            parent::close();
        }
    }

    /**
     * Releases a writer that was not closed. It is not finished, so no file is written:
     * call close() (or finish()) yourself.
     */
    public function __destruct()
    {
        parent::close();
    }
}

/**
 * Edit an existing IFC file ({"op":"editor.open"}): change attributes, properties and
 * quantities, delete elements, add new ones with the building operations (storey-local
 * coordinates, in the file's units). Nothing is written until save().
 *
 *   $e = new Ifcnext\Editor('flat.ifc');
 *   $e->setProperty($slabId, 'Pset_SlabCommon', 'IsExternal', true);
 *   $e->setAttribute($slabId, 'Name', 'Floor');
 *   $e->delete($wallId);
 *   $e->save('flat-edited.ifc');          // no path: in place, atomically
 *   $e->close();
 *
 * Elements are entity ids (int) or GlobalIds (string); null clears an attribute or
 * removes a property.
 *
 * @psalm-import-type AttributeResult from Types
 * @psalm-import-type PropertySetResult from Types
 * @psalm-import-type QuantitySetResult from Types
 * @psalm-import-type DeleteResult from Types
 * @psalm-import-type EntityRecord from Types
 * @psalm-import-type EditorStatus from Types
 * @psalm-import-type SaveResult from Types
 */
final class Editor extends Building
{
    /**
     * Opens an IFC file for editing (nothing is loaded into memory).
     *
     * @param string $path The .ifc file.
     * @throws IfcException When the file cannot be read (io, ifc).
     */
    public function __construct(string $path)
    {
        parent::__construct('editor.open', ['path' => $path]);
    }

    /**
     * Sets one attribute of an entity.
     *
     * @param int $id Entity id.
     * @param string|int $attribute Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or a 0-based index.
     * @param mixed $value New value; null clears it.
     * @return AttributeResult
     * @throws IfcException When the entity or attribute does not exist or the value does not fit.
     */
    public function setAttribute(int $id, string|int $attribute, mixed $value): array
    {
        // null must survive the request (top-level nulls are dropped), so it goes in a map
        return $value === null
            ? $this->call('set_attribute', ['id' => $id, 'attributes' => [(string) $attribute => null]])
            : $this->call('set_attribute', ['id' => $id, 'attribute' => $attribute, 'value' => $value]);
    }

    /**
     * Sets several attributes of an entity at once.
     *
     * @param int $id Entity id.
     * @param array<string|int, mixed> $attributes Attribute name (or 0-based index) => value; null clears it.
     * @return AttributeResult
     * @throws IfcException When the entity or an attribute does not exist or a value does not fit.
     */
    public function setAttributes(int $id, array $attributes): array
    {
        return $this->call('set_attribute', ['id' => $id, 'attributes' => $attributes]);
    }

    /**
     * Changes or adds one property of $element in $pset (the set is created when missing); null removes it.
     *
     * @param int|string $element Element id or GlobalId.
     * @param string $pset Property set name, e.g. 'Pset_WallCommon'.
     * @param string $name Property name, e.g. 'FireRating'.
     * @param mixed $value String, bool, number, ['type' => 'IfcLabel', 'value' => 'x'], or null.
     * @return PropertySetResult
     * @throws IfcException When the element does not exist (not_found) or the value is invalid.
     */
    public function setProperty(int|string $element, string $pset, string $name, mixed $value): array
    {
        return $this->call('set_property', ['element' => $element, 'pset' => $pset, 'properties' => [$name => $value]]);
    }

    /**
     * Changes or adds several properties of one set.
     *
     * @param int|string $element Element id or GlobalId.
     * @param string $pset Property set name.
     * @param array<string, mixed> $properties Name => value (null removes it).
     * @return PropertySetResult
     * @throws IfcException When the element does not exist (not_found) or a value is invalid.
     */
    public function setProperties(int|string $element, string $pset, array $properties): array
    {
        return $this->call('set_property', ['element' => $element, 'pset' => $pset, 'properties' => $properties]);
    }

    /**
     * Changes or adds one quantity (the element quantity set is created when missing).
     *
     * @param int|string $element Element id or GlobalId.
     * @param string $qto Quantity set name, e.g. 'Qto_WallBaseQuantities'.
     * @param string $name Quantity name, e.g. 'NetVolume'.
     * @param float $value The value.
     * @param string|null $kind length, area, volume, count, weight, time; null infers it from the name.
     * @return QuantitySetResult
     * @throws IfcException When the element does not exist (not_found) or the quantity is invalid.
     */
    public function setQuantity(int|string $element, string $qto, string $name, float $value, ?string $kind = null): array
    {
        return $this->call('set_quantity', ['element' => $element, 'qto' => $qto, 'name' => $name, 'value' => $value, 'kind' => $kind]);
    }

    /**
     * Changes or adds several quantities of one set.
     *
     * @param int|string $element Element id or GlobalId.
     * @param string $qto Quantity set name.
     * @param array<string, float|int|array{type: string, value: float}|null> $quantities Name => number or ['type' => .., 'value' => ..].
     * @return QuantitySetResult
     * @throws IfcException When the element does not exist (not_found) or a quantity is invalid.
     */
    public function setQuantities(int|string $element, string $qto, array $quantities): array
    {
        return $this->call('set_quantity', ['element' => $element, 'qto' => $qto, 'quantities' => $quantities]);
    }

    /**
     * Deletes elements with their openings, fillings and parts, and cleans up the relationships
     * and property sets that pointed at them.
     *
     * @param int|string ...$ids Element ids or GlobalIds.
     * @return DeleteResult
     * @throws IfcException When an element does not exist (not_found).
     */
    public function delete(int|string ...$ids): array
    {
        return $this->call('delete_element', ['ids' => array_values($ids)]);
    }

    /**
     * The current (edited) raw records; a deleted or missing id gives null. See getEntity() for one record.
     *
     * @param int ...$ids STEP ids.
     * @return list<EntityRecord|null> One record (or null) per id, in order.
     * @throws IfcException When the editor is closed.
     */
    public function get(int ...$ids): array
    {
        return $this->call('get', ['ids' => array_values($ids)]);
    }

    /**
     * One entity as edited, or null when it does not exist or was deleted.
     *
     * @param int $id STEP id.
     * @return EntityRecord|null
     * @throws IfcException When the editor is closed.
     */
    public function getEntity(int $id): ?array
    {
        $r = $this->get($id)[0] ?? null;
        return is_array($r) ? $r : null;
    }

    /**
     * What has changed so far (added, changed, deleted entities).
     *
     * @return EditorStatus
     * @throws IfcException When the editor is closed.
     */
    public function status(): array
    {
        return $this->call('status');
    }

    /**
     * Writes the edited file to $path, or atomically over the opened file when null.
     *
     * @param string|null $path Output path; null replaces the opened file.
     * @param bool $overwrite Allow replacing an existing $path.
     * @return SaveResult
     * @throws IfcException When $path exists without $overwrite (exists) or writing fails (io).
     */
    public function save(?string $path = null, bool $overwrite = false): array
    {
        return $this->call('save', ['path' => $path, 'overwrite' => $overwrite ?: null]);
    }
}

/**
 * Write a whole IFC file in one call: writer options plus a list of operations
 * (['op' => 'wall', ...]). The file appears only when every operation succeeded.
 *
 * @param string $path Output .ifc path.
 * @param list<array<string, mixed>> $ops The operations, in order, each ['op' => name, ...fields] (see docs/ABI.md, Writer).
 * @param array{
 *     schema?: 'IFC4'|'IFC2X3'|'IFC4X3',
 *     units?: 'm'|'cm'|'mm'|'ft'|'in',
 *     overwrite?: bool,
 *     project?: string,
 *     site?: string,
 *     building?: string,
 *     author?: string,
 *     organization?: string,
 *     application?: string,
 *     application_version?: string,
 *     timestamp?: int,
 *     seed?: int,
 *     project_key?: string,
 *     ...
 * } $options Writer options (see Types: CreateOptions).
 * @return array{
 *     path: string,
 *     summary: array{entities: int, elements: int, spaces: int, storeys: int, types: int, materials: int, items: int, triangles: int, psets: int, openings: int, warnings: list<string>},
 *     results: list<mixed>
 * } The file written, what was written, and the reply of each operation.
 * @throws IfcException When an operation fails (the message names it: "ops[2] (wall): ...").
 */
function create(string $path, array $ops, array $options = []): array
{
    return call('create', ['path' => $path, 'ops' => array_values(array_map(fn ($o) => Building::fields($o), $ops))] + $options);
}

/**
 * Edit an IFC file in one call: the operations (['op' => 'set_property', ...] or any building
 * operation) run in order and are saved to $output (null: in place) only when every one
 * succeeded.
 *
 * @param string $path The .ifc file to edit.
 * @param list<array<string, mixed>> $ops The operations, in order, each ['op' => name, ...fields] (see docs/ABI.md, Editor).
 * @param string|null $output Output path; null replaces $path atomically.
 * @param bool $overwrite Allow replacing an existing $output.
 * @return array{
 *     path: string,
 *     saved: array{bytes: int, entities: int, added: int, changed: int, deleted: int, warnings?: list<string>},
 *     results: list<mixed>
 * } The file written, what was saved, and the reply of each operation.
 * @throws IfcException When an operation fails (the message names it) or the file cannot be written.
 */
function edit(string $path, array $ops, ?string $output = null, bool $overwrite = false): array
{
    return call('edit', ['path' => $path, 'output' => $output, 'overwrite' => $overwrite ?: null, 'ops' => array_values(array_map(fn ($o) => Building::fields($o), $ops))]);
}

/**
 * Clash detection across several IFC files: opens them and checks them together.
 *
 *   Ifcnext\clash([['path' => 'arch.ifc', 'name' => 'arch'], 'mep.ifc'],
 *                 [['kind' => 'hard', 'a' => ['models' => ['arch']], 'b' => ['models' => ['mep']]]]);
 *
 * @param list<string|array{path: string, name?: string}> $models The files: paths, or
 *     ['path' => ..., 'name' => ...] (names must differ, so name them when the same file is passed
 *     twice; a path's name is its file name without .ifc).
 * @param list<array<string, mixed>> $tests The tests, as for Model::clash().
 * @return array{
 *     units: string,
 *     models: list<string>,
 *     elements: int,
 *     triangles: int,
 *     mesh_ms: float|int,
 *     errors: list<array{model: string, id: int, error: string}>,
 *     tests: list<array{
 *         test: array<string, mixed>,
 *         count: int,
 *         listed: int,
 *         candidates: int,
 *         checked: int,
 *         ms: float|int,
 *         clashes: list<array{
 *             key: string,
 *             a: array{model: string, id: int, guid: string, type: string, name: string|null, storey: string|null},
 *             b: array{model: string, id: int, guid: string, type: string, name: string|null, storey: string|null},
 *             distance: float|int,
 *             point: list<float|int>,
 *             box: list<list<float|int>>
 *         }>
 *     }>
 * } A clash report (see Types: ClashReport).
 * @throws IfcException When a file cannot be opened or a test is invalid (bad_request, also for duplicate names).
 */
function clash(array $models, array $tests): array
{
    return call('clash', ['models' => array_values($models), 'tests' => array_values($tests)]);
}

/**
 * Converts the IFC file $path to $output without keeping it open (see Model::convert).
 *
 * @param string $path The IFC file.
 * @param string $output The file to write.
 * @param array<string, mixed> $options As for Model::convert.
 * @return array<string, mixed> The report (see Types: ConvertReport).
 * @throws IfcException As Model::convert, and when the file cannot be read (io, ifc).
 */
function convert(string $path, string $output, array $options = []): array
{
    return call('convert', ['path' => $path, 'output' => $output] + $options);
}

/**
 * The formats convert() writes.
 *
 * @return list<array<string, mixed>> The formats (see Types: ConvertFormat).
 */
function convertFormats(): array
{
    return call('convert', ['formats' => true])['formats'];
}

/**
 * Checks the IFC file $path against rules without keeping it open (see Model::validate).
 *
 * @param string $path The IFC file.
 * @param array<mixed>|string $rules The rules, as for Model::validate.
 * @param array<string, mixed> $options As for Model::validate.
 * @return array<string, mixed> The report (see Types: ValidationReport).
 * @throws IfcException As Model::validate, and when the file cannot be read (io, ifc).
 */
function validate(string $path, array|string $rules, array $options = []): array
{
    return call('validate', ['path' => $path, 'rules' => $rules] + $options);
}

/**
 * Compiles a validation formula without a model.
 *
 * @param string|null $formula The formula; null lists every function name.
 * @return array<string, mixed> ['ok' => true, 'fields' => [...]] with the fields it reads, or
 *     ['ok' => false, 'problem' => ['message', 'line', 'column', 'snippet']]; with no formula,
 *     ['functions' => [...]] (see Types: FormulaCheck).
 */
function checkFormula(?string $formula = null): array
{
    return call('validate_check', ['formula' => $formula]);
}

/**
 * A stateless operation by name, e.g. call('version') (ABI and library version, and every
 * operation this library offers: ['abi', 'version', 'objects', 'model_ops', 'writer_ops',
 * 'editor_ops', 'static_ops']).
 *
 * @param string $op Operation name: version, create, edit, merge, clash, convert, validate, validate_check, log, diagnostics.
 * @param array<string, mixed> $args Request fields; null values are left out.
 * @return mixed The decoded reply.
 * @throws IfcException When the operation fails.
 */
function call(string $op, array $args = []): mixed
{
    return Native::callRaw(null, $op, $args)[0];
}

/**
 * Changes where the library's log records go, for the whole process; with no option it only
 * reports. An option left out (or a null level / stderr) keeps its value; 'file' => null stops
 * writing to a file. The environment variables IFCNEXT_LOG and IFCNEXT_LOG_FILE set the same
 * at start-up.
 *
 * @param array{level?: string|null, file?: string|null, stderr?: bool|null} $options level (off, error,
 *     warn, info, debug or trace), file (a file to append the records to; null: stop), stderr (print on stderr).
 * @return array{level: string, file: string|null, stderr: bool, capacity: int, seq: int} Where log records
 *     go now; capacity: records kept in memory (500); seq: the last record's number.
 * @throws IfcException bad_request for a bad level; io when the file cannot be opened (nothing changes).
 */
function setLog(array $options = []): array
{
    $req = ['op' => 'log'];
    if (isset($options['level'])) {
        $req['level'] = $options['level'];
    }
    if (array_key_exists('file', $options)) {
        $req['file'] = $options['file'] === null ? null : (string) $options['file'];
    }
    if (isset($options['stderr'])) {
        $req['stderr'] = $options['stderr'];
    }
    $f = Native::ffi();
    $j = $f->new('ifcnext_bytes');
    $b = $f->new('ifcnext_bytes');
    $json = json_encode($req, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
    $st = $f->ifcnext_call(null, $json, null, 0, FFI::addr($j), FFI::addr($b));
    $reply = Native::take($j);
    Native::take($b);
    return Native::check($st, $reply);
}

/**
 * The log records after sequence number $since, oldest first (the last 500 are kept). To follow
 * the log, pass the 'seq' of the last record seen (or of setLog()).
 *
 * @param int $since A record's 'seq'; 0 returns every record kept.
 * @return list<array{seq: int, time: string|null, level: string, target: string, op?: string, message: string}> The records.
 * @throws IfcException When the operation fails.
 */
function logRecords(int $since = 0): array
{
    return call('log', ['since' => $since])['records'];
}

/**
 * The diagnostics report: version, platform, build, log configuration, names of the environment
 * variables set, the last log records and the last error. Attach it to bug reports: it contains
 * no model contents or secrets.
 *
 * @param int|null $recent How many of the last log records to include (null: 200; at most 500).
 * @return array{
 *     version: string, abi: int, host: string,
 *     target: array{os: string, arch: string, family: string, pointer_width: int},
 *     build: string, threads: int,
 *     log: array{level: string, file: string|null, stderr: bool, installed: bool},
 *     env: list<string>,
 *     recent: list<array<string, mixed>>,
 *     last_error: array<string, mixed>|null
 * } The report ("recent" and "last_error" are LogRecord arrays).
 * @throws IfcException When the operation fails.
 */
function diagnostics(?int $recent = null): array
{
    return call('diagnostics', ['recent' => $recent]);
}
