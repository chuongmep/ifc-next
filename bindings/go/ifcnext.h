/*
 * ifcnext C ABI - the single native interface every language binding uses.
 *
 * Design: the ABI is tiny and frozen; features are added as JSON *operations*
 * ("op" names), never as new C functions. A binding is therefore written once
 * (~100-300 lines per language) and gains every new feature automatically.
 * The operations are the same as the `ifcnext` CLI commands; see docs/ABI.md.
 *
 *  - Requests are UTF-8 JSON objects: {"op": "<name>", ...arguments}.
 *  - Responses are UTF-8 JSON plus an optional binary side buffer (meshes,
 *    GLB, arrays) so that bulk data never goes through JSON.
 *  - Errors: functions return a negative status and the JSON output holds
 *    {"error": {"code": "...", "message": "..."}}.
 *  - Memory: every ifcnext_bytes returned to you is owned by you and must be
 *    released with ifcnext_free (passing an empty one is fine).
 *  - Threads: handles may be used from several threads at once for read
 *    operations. Threads may share a stream: each ifcnext_next call takes the
 *    next record (they are serialised).
 *  - Closing: ifcnext_close / ifcnext_stream_close may run while another
 *    thread is inside a call on the same object; the object is freed when the
 *    last such call returns. A closed (or never opened) handle or stream is an
 *    error (code "bad_handle"), never undefined behaviour; closing twice is a
 *    no-op. Handles are opaque tokens, not pointers to memory.
 */
#ifndef IFCNEXT_H
#define IFCNEXT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IFCNEXT_ABI_VERSION 1

#define IFCNEXT_OK 0
#define IFCNEXT_END 1      /* ifcnext_next: no more items */
#define IFCNEXT_ERROR (-1) /* details in the JSON output */
#define IFCNEXT_PANIC (-2) /* internal error caught at the boundary */

typedef struct ifcnext_handle ifcnext_handle; /* a model, a writer, ... */
/* A lazy sequence of records. Spelled `struct ifcnext_stream` (or the alias
 * ifcnext_stream_t): a typedef named ifcnext_stream would clash with the
 * function ifcnext_stream() below, because C typedefs and functions share one
 * namespace. */
struct ifcnext_stream;
typedef struct ifcnext_stream ifcnext_stream_t;

/** A buffer returned by the library; release it with ifcnext_free(). */
typedef struct ifcnext_bytes {
    uint8_t *ptr; /**< The data (UTF-8 JSON, or binary); NULL when empty. */
    size_t len;   /**< Length in bytes (JSON is not NUL-terminated). */
} ifcnext_bytes;

/* ------------------------------------------------------------------------
 * Operation names, for the "op" field of a request (docs/ABI.md has every
 * argument). Each comment gives the request fields and the JSON reply.
 * ------------------------------------------------------------------------ */

/* Objects (ifcnext_new) */
/** Open a model: {"path"} -> {"kind":"model","schema","entities",...}. */
#define IFCNEXT_OP_OPEN "open"
/** Create an IFC file: {"path","schema"?,"units"?,"project"?,"author"?,"seed"?,...}. */
#define IFCNEXT_OP_WRITER_NEW "writer.new"
/** Edit an existing file: {"path"} -> {"kind":"editor","schema","entities",...}. */
#define IFCNEXT_OP_EDITOR_OPEN "editor.open"
/** A model read from bytes: {"size"?,"name"?,"max_bytes"?} -> {"kind":"model","loading":true,...};
 *  send the file with IFCNEXT_OP_APPEND, then IFCNEXT_OP_FINISH. */
#define IFCNEXT_OP_OPEN_STREAM "open.stream"

/* Model read from bytes (an "open.stream" handle, before IFCNEXT_OP_FINISH) */
/** The next piece of the file as binary input -> {"bytes"}: bytes received so far. */
#define IFCNEXT_OP_APPEND "append"
/* IFCNEXT_OP_FINISH ({} -> the model's description) ends the loading; the handle is then a model. */

/* Model (ifcnext_call / ifcnext_stream on an "open" handle) */
/** {} -> {"schema","entities","bytes","duplicates","types":{"IFCWALL":n,...}}. */
#define IFCNEXT_OP_INFO "info"
/** {"types"?,"where"?} -> {"count"}; with a storey / container filter also {"spatial":{"fields","candidates","unassigned","duplicate_storeys","host_mismatch","host_mismatches"},"warnings"}; "warnings" also when the file lacks its END-ISO-10303-21; trailer. */
#define IFCNEXT_OP_COUNT "count"
/** {"ids":[..]} -> [{"id","type","args":[..]} | null, ...]. */
#define IFCNEXT_OP_GET "get"
/** {"by":[..],"types"?,"where"?,"sum"?} -> {"by","sum","rows":[{"keys","count","sums"}]}, plus "spatial" / "warnings" as for count (and "warnings" when grouping by storey finds elements without one). */
#define IFCNEXT_OP_GROUP "group"
/** Stream. {"types"?,"where"?,"select"?,"limit"?} -> per record {"id","guid","type","name","storey","container","props",...}. */
#define IFCNEXT_OP_ELEMENTS "elements"
/** Stream. {"type"?} -> per record {"id","type","args"}. */
#define IFCNEXT_OP_ENTITIES "entities"
/** {} -> [{"id","type","name","guid","children":[..]}]: the spatial structure, one root per IfcProject. */
#define IFCNEXT_OP_TREE "tree"
/** {"fields"?:["Pset.Prop",..]} -> {"project":{"LENGTHUNIT":"mm",..},"fields":{"Pset.Prop":"mm",..}}. */
#define IFCNEXT_OP_UNITS "units"
/** Model: {"tests":[..],"name"?}; stateless: {"models":[{"path","name"?}|path,..],"tests":[..]}.
 *  A test is {"name"?,"kind":"hard"|"clearance"|"duplicate","tolerance"?,"a"?,"b"?,"ignore"?,"limit"?}
 *  -> {"units","models","elements","triangles","mesh_ms","errors","tests":[..]}. */
#define IFCNEXT_OP_CLASH "clash"

/* Building (writer and editor handles); element replies are
 * {"id","guid","openings"?:[{"id","fill"?:{"id","guid"}}]} */
/** {"name","elevation"?} -> {"id"}. */
#define IFCNEXT_OP_STOREY "storey"
/** {"name","color"?} -> {"id"}. */
#define IFCNEXT_OP_MATERIAL "material"
/** {"class","name"?} -> {"id"} (an element type, e.g. IfcWallType). */
#define IFCNEXT_OP_TYPE "type"
/** {"vertices","triangles"} + binary input -> {"item"}. */
#define IFCNEXT_OP_MESH "mesh"
/** {"profile","depth","position"?,"direction"?} -> {"item"}. */
#define IFCNEXT_OP_EXTRUSION "extrusion"
/** {"class","items"?|"extrusions"?,"placement"?,...fields} -> element reply. */
#define IFCNEXT_OP_ELEMENT "element"
/** {"host","extrusion"?,"fill"?} -> {"id","fill"?}. */
#define IFCNEXT_OP_OPENING "opening"
/** {"element","name","properties"?,"quantities"?} -> {"id"}. */
#define IFCNEXT_OP_PSET "pset"
/** {"start","end","thickness","height","openings"?,"external"?,...} -> element reply. */
#define IFCNEXT_OP_WALL "wall"
/** {"thickness","rect"|"outline","elevation"?,"class"?} -> element reply. */
#define IFCNEXT_OP_SLAB "slab"
/** {"height","rect"|"outline","base"?} -> element reply. */
#define IFCNEXT_OP_SPACE "space"
/** {"at","height","width"+"depth"|"diameter","rotation"?} -> element reply. */
#define IFCNEXT_OP_COLUMN "column"
/** {"start","end","width","height","justify"?} -> element reply. */
#define IFCNEXT_OP_BEAM "beam"
/** {"class","min","max"} -> element reply. */
#define IFCNEXT_OP_BOX "box"
/** Writer: {} -> {"entities","elements","spaces","storeys","types","materials","items","triangles","psets","openings","warnings"}.
 *  Model read from bytes ("open.stream"): {} -> the model's description. */
#define IFCNEXT_OP_FINISH "finish"

/* Editor */
/** {"id","attribute","value"} or {"id","attributes":{..}} -> {"id","set":{name:index}}. */
#define IFCNEXT_OP_SET_ATTRIBUTE "set_attribute"
/** {"element","pset","name","value"} or {..,"properties":{..}} -> {"element","pset","created"}. */
#define IFCNEXT_OP_SET_PROPERTY "set_property"
/** {"element","qto","name","value","kind"?} or {..,"quantities":{..}} -> {"element","qto","created"}. */
#define IFCNEXT_OP_SET_QUANTITY "set_quantity"
/** {"element" or "elements","material":name, id or null} -> {"elements","material","created"}. */
#define IFCNEXT_OP_SET_MATERIAL "set_material"
/** {"crs","east","north","height"?,"rotation"?} -> {"ids","crs"}: metres, degrees. */
#define IFCNEXT_OP_SET_MAP_POSITION "set_map_position"
/** {} -> {"removed","types"}: shapes, profiles and styles that nothing uses. */
#define IFCNEXT_OP_REMOVE_UNUSED "remove_unused"
/** {"ids":[..]} -> {"deleted":[..],"relationships","property_sets","updated"}. */
#define IFCNEXT_OP_DELETE_ELEMENT "delete_element"
/** {} -> {"path","schema","entities","added","changed","deleted","next_id","warnings"}. */
#define IFCNEXT_OP_STATUS "status"
/** {"path"?,"overwrite"?} -> {"path","bytes","entities","added","changed","deleted"}. */
#define IFCNEXT_OP_SAVE "save"

/* Stateless (ifcnext_call with handle NULL) */
/** {} -> {"abi","version","objects","model_ops","writer_ops","editor_ops","static_ops"}. */
#define IFCNEXT_OP_VERSION "version"
/** {"path","ops":[{"op":..},..],...writer options} -> {"path","summary","results"}. */
#define IFCNEXT_OP_CREATE "create"
/** {"path","ops":[..],"output"?,"overwrite"?} -> {"path","results","saved"}. */
#define IFCNEXT_OP_EDIT "edit"
/** {"models":[paths],"output","join"?,"coordinates"?,"overwrite"?} -> {"path","entities","models":[..],"warnings"}. */
#define IFCNEXT_OP_MERGE "merge"
/** {"level"?:"off"|"error"|"warn"|"info"|"debug"|"trace","file"?:path|null,"stderr"?,"since"?}
 *  -> {"level","file","stderr","capacity","seq","records"?}: the shared log. */
#define IFCNEXT_OP_LOG "log"
/** {"recent"?} -> {"version","abi","host","target","build","threads","log","env","recent","last_error"}:
 *  the report to attach to a bug report (environment variable names only, never values). */
#define IFCNEXT_OP_DIAGNOSTICS "diagnostics"

/**
 * IFCNEXT_ABI_VERSION of the loaded library; bindings check it at load.
 * @return The ABI version (1).
 */
uint32_t ifcnext_abi_version(void);

/**
 * Create an object: {"op":"open","path":"a.ifc"} opens a model,
 * {"op":"writer.new","path":"b.ifc","schema":"IFC4"} creates an IFC file,
 * {"op":"editor.open","path":"a.ifc"} edits one.
 * @param request  NUL-terminated UTF-8 JSON request.
 * @param out      Set to the new object on success; release with ifcnext_close().
 * @param out_json A description of the object, or the error; free it.
 * @return IFCNEXT_OK, or a negative status.
 */
int32_t ifcnext_new(const char *request, ifcnext_handle **out, ifcnext_bytes *out_json);

/**
 * Run one operation (IFCNEXT_OP_*).
 * @param handle   The object, or NULL for stateless operations (e.g. {"op":"version"}).
 * @param request  NUL-terminated UTF-8 JSON request.
 * @param in       Optional binary input (e.g. mesh data), or NULL.
 * @param in_len   Length of @p in.
 * @param out_json The JSON reply, or the error; free it.
 * @param out_bin  Binary output (may be empty); free it.
 * @return IFCNEXT_OK, or a negative status.
 */
int32_t ifcnext_call(ifcnext_handle *handle, const char *request,
                     const uint8_t *in, size_t in_len,
                     ifcnext_bytes *out_json, ifcnext_bytes *out_bin);

/**
 * Start a streaming operation (e.g. {"op":"entities","type":"IfcWall"}).
 * Request errors are reported here, before the first record.
 * @param handle   The object.
 * @param request  NUL-terminated UTF-8 JSON request.
 * @param in       Optional binary input, or NULL.
 * @param in_len   Length of @p in.
 * @param out      Set to the stream; read it with ifcnext_next(), release with ifcnext_stream_close().
 * @param out_json Empty, or the error; free it.
 * @return IFCNEXT_OK, or a negative status.
 */
int32_t ifcnext_stream(ifcnext_handle *handle, const char *request,
                       const uint8_t *in, size_t in_len,
                       struct ifcnext_stream **out, ifcnext_bytes *out_json);

/**
 * Read the next record of a stream.
 * @param stream   The stream.
 * @param out_json The record (one JSON object), or the error; free it.
 * @param out_bin  Binary data of the record (may be empty); free it.
 * @return IFCNEXT_OK with a record, IFCNEXT_END when exhausted, or a negative status.
 */
int32_t ifcnext_next(struct ifcnext_stream *stream, ifcnext_bytes *out_json, ifcnext_bytes *out_bin);

/** Release a stream (also before it is exhausted). NULL is ignored. */
void ifcnext_stream_close(struct ifcnext_stream *stream);
/** Release an object. Closing never finishes a writer: without a successful {"op":"finish"} no file is written (its temporary file is removed). An editor discards unsaved edits. */
void ifcnext_close(ifcnext_handle *handle);
/** Release a buffer returned by the library; an empty one is fine. */
void ifcnext_free(ifcnext_bytes bytes);

#ifdef __cplusplus
}
#endif
#endif /* IFCNEXT_H */
