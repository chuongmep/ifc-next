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
 *    operations; a stream must be used by one thread at a time.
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

typedef struct ifcnext_bytes {
    uint8_t *ptr;
    size_t len;
} ifcnext_bytes;

/* IFCNEXT_ABI_VERSION of the loaded library; bindings check it at load. */
uint32_t ifcnext_abi_version(void);

/* Create an object. request: {"op":"open","path":"a.ifc"} opens a model,
 * {"op":"writer.new","schema":"IFC4"} creates an IFC writer.
 * On success *out is set and out_json holds a description of the object. */
int32_t ifcnext_new(const char *request, ifcnext_handle **out, ifcnext_bytes *out_json);

/* Run one operation. handle may be NULL for stateless operations
 * (e.g. {"op":"version"}). in/in_len: optional binary input. */
int32_t ifcnext_call(ifcnext_handle *handle, const char *request,
                     const uint8_t *in, size_t in_len,
                     ifcnext_bytes *out_json, ifcnext_bytes *out_bin);

/* Start a streaming operation (e.g. {"op":"entities","type":"IfcWall"}). */
int32_t ifcnext_stream(ifcnext_handle *handle, const char *request,
                       const uint8_t *in, size_t in_len,
                       struct ifcnext_stream **out, ifcnext_bytes *out_json);

/* Next record: IFCNEXT_OK with data, IFCNEXT_END when exhausted, or < 0. */
int32_t ifcnext_next(struct ifcnext_stream *stream, ifcnext_bytes *out_json, ifcnext_bytes *out_bin);

void ifcnext_stream_close(struct ifcnext_stream *stream);
void ifcnext_close(ifcnext_handle *handle);
void ifcnext_free(ifcnext_bytes bytes);

#ifdef __cplusplus
}
#endif
#endif /* IFCNEXT_H */
