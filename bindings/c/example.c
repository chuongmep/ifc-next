/* ifcnext from C: the example used in the docs (ifcnext.org/docs/sdk-c.html).
 *
 * Build (MSVC): cl /I <repo>\crates\ifcnext-ffi\include example.c <repo>\target\release\ifcnext.dll.lib
 * Build (gcc):  cc -I <repo>/crates/ifcnext-ffi/include example.c -L <repo>/target/release -lifcnext
 * Run:          example <model.ifc>      (the library must be on the loader path)
 *
 * Results are JSON text: hand them to cJSON, yyjson, jansson, ... in real code.
 */
#include <stdio.h>
#include <string.h>

#include "ifcnext.h"

/* Print a returned buffer and release it (every ifcnext_bytes must be freed). */
static void print_and_free(const char *label, ifcnext_bytes b) {
    printf("%s%.*s\n", label, (int)b.len, (const char *)b.ptr);
    ifcnext_free(b);
}

/* The "code" of an {"error":{"code":"...",...}} reply (enough for this example). */
static void print_error_code(ifcnext_bytes b) {
    const char *s = (const char *)b.ptr, *k = "\"code\":\"";
    const char *p = b.len ? strstr(s, k) : NULL;
    if (p) {
        p += strlen(k);
        printf("error: %.*s\n", (int)(strchr(p, '"') - p), p);
    }
    ifcnext_free(b);
}

int main(int argc, char **argv) {
    if (argc < 2 || ifcnext_abi_version() != IFCNEXT_ABI_VERSION) return 2;
    ifcnext_bytes json = {0}, bin = {0};

    /* open: requests are JSON objects with an "op" field (escape \ and " in the path) */
    char path[2048], req[4096];
    size_t n = 0;
    for (const char *c = argv[1]; *c && n + 2 < sizeof path; c++) {
        if (*c == '\\' || *c == '"') path[n++] = '\\';
        path[n++] = *c;
    }
    path[n] = '\0';
    snprintf(req, sizeof req, "{\"op\":\"open\",\"path\":\"%s\"}", path);
    ifcnext_handle *m = NULL;
    if (ifcnext_new(req, &m, &json) != IFCNEXT_OK) { print_error_code(json); return 1; }
    ifcnext_free(json);

    /* one call: count walls (answered from the index) */
    if (ifcnext_call(m, "{\"op\":\"count\",\"types\":[\"IfcWall\"]}", NULL, 0, &json, &bin) == IFCNEXT_OK)
        print_and_free("walls: ", json);
    ifcnext_free(bin);

    /* a stream: one JSON record per ifcnext_next */
    ifcnext_stream_t *s = NULL;
    const char *q = "{\"op\":\"elements\",\"types\":[\"IfcWall\",\"IfcSlab\"],\"select\":[\"id\",\"name\",\"storey\"]}";
    if (ifcnext_stream(m, q, NULL, 0, &s, &json) == IFCNEXT_OK) {
        ifcnext_free(json);
        int rc;
        while ((rc = ifcnext_next(s, &json, &bin)) == IFCNEXT_OK) {
            print_and_free("", json);
            ifcnext_free(bin);
        }
        if (rc < 0) print_error_code(json);
        ifcnext_stream_close(s);
    }

    /* group by storey and count */
    if (ifcnext_call(m, "{\"op\":\"group\",\"types\":[\"IfcWall\",\"IfcSlab\"],\"by\":[\"storey\"]}", NULL, 0, &json, &bin) == IFCNEXT_OK)
        print_and_free("", json);
    ifcnext_free(bin);

    /* errors: negative status and {"error":{"code","message"}} */
    if (ifcnext_stream(m, "{\"op\":\"elements\",\"where\":[\"bad filter\"]}", NULL, 0, &s, &json) != IFCNEXT_OK)
        print_error_code(json);
    else
        ifcnext_stream_close(s);

    ifcnext_close(m);
    return 0;
}
