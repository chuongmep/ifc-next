/* ifcnext from C: the header *is* the binding (crates/ifcnext-ffi/include/ifcnext.h).
 *
 * Build (MSVC):  cl /nologo /I ..\..\crates\ifcnext-ffi\include smoke.c ifcnext.dll.lib
 * Build (gcc):   cc -I ../../crates/ifcnext-ffi/include smoke.c -L <dir> -lifcnext
 * Run:           smoke <fixture.ifc>   (ifcnext.dll / libifcnext.so on the loader path)
 *
 * C has no JSON parser built in; this example only checks substrings. Real code
 * would hand the returned JSON to cJSON, yyjson, jansson, ...
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ifcnext.h"

/* Copy a returned buffer into a NUL-terminated malloc'd string and free it. */
static char *take(ifcnext_bytes *b) {
    char *s = (char *)malloc(b->len + 1);
    if (b->len) memcpy(s, b->ptr, b->len);
    s[b->len] = 0;
    ifcnext_free(*b);
    b->ptr = NULL;
    b->len = 0;
    return s;
}

static int failures = 0;
#define CHECK(cond, what, json)                                            \
    do {                                                                   \
        if (!(cond)) {                                                     \
            fprintf(stderr, "FAIL %s: %s\n", what, json ? json : "");     \
            failures++;                                                    \
        }                                                                  \
    } while (0)

/* Run one call; returns the JSON (caller frees) and the status in *st. */
static char *call(ifcnext_handle *h, const char *req, int32_t *st) {
    ifcnext_bytes j = {0}, b = {0};
    *st = ifcnext_call(h, req, NULL, 0, &j, &b);
    ifcnext_free(b);
    return take(&j);
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: smoke <fixture.ifc>\n");
        return 2;
    }
    CHECK(ifcnext_abi_version() == IFCNEXT_ABI_VERSION, "abi_version", "");

    int32_t st;
    char *s = call(NULL, "{\"op\":\"version\"}", &st);
    CHECK(st == IFCNEXT_OK && strstr(s, "\"abi\":1"), "version", s);
    free(s);

    /* open: the path goes into JSON, so escape backslashes */
    char req[4096], path[2048];
    size_t k = 0;
    for (const char *p = argv[1]; *p && k < sizeof path - 2; p++) {
        if (*p == '\\' || *p == '"') path[k++] = '\\';
        path[k++] = *p;
    }
    path[k] = 0;
    snprintf(req, sizeof req, "{\"op\":\"open\",\"path\":\"%s\"}", path);
    ifcnext_handle *m = NULL;
    ifcnext_bytes j = {0}, b = {0};
    st = ifcnext_new(req, &m, &j);
    s = take(&j);
    CHECK(st == IFCNEXT_OK && m, "open", s);
    free(s);
    if (!m) return 1;

    s = call(m, "{\"op\":\"info\"}", &st);
    CHECK(st == 0 && strstr(s, "\"schema\":\"IFC4\"") && strstr(s, "\"entities\":69"), "info", s);
    free(s);

    s = call(m, "{\"op\":\"count\",\"types\":[\"IfcWall\"]}", &st);
    CHECK(st == 0 && strcmp(s, "{\"count\":1}") == 0, "count", s);
    free(s);

    s = call(m, "{\"op\":\"get\",\"ids\":[100]}", &st);
    CHECK(st == 0 && strstr(s, "\"type\":\"IFCWALL\"") && strstr(s, "Wall 'A'"), "get", s);
    free(s);

    /* stream: one JSON record per ifcnext_next */
    struct ifcnext_stream *it = NULL;
    st = ifcnext_stream(m, "{\"op\":\"elements\",\"types\":[\"IfcWall\",\"IfcSlab\"],\"select\":[\"id\",\"name\"]}", NULL, 0, &it, &j);
    s = take(&j);
    CHECK(st == 0 && it, "elements", s);
    free(s);
    int n = 0, saw100 = 0, saw300 = 0;
    while ((st = ifcnext_next(it, &j, &b)) == IFCNEXT_OK) {
        s = take(&j);
        ifcnext_free(b);
        n++;
        saw100 |= strstr(s, "\"id\":100,") != NULL;
        saw300 |= strstr(s, "\"id\":300,") != NULL;
        free(s);
    }
    CHECK(st == IFCNEXT_END && n == 2 && saw100 && saw300, "elements records", "");
    ifcnext_stream_close(it);

    /* errors come back as {"error":{"code":..,"message":..}} */
    st = ifcnext_stream(m, "{\"op\":\"elements\",\"where\":[\"bad\"]}", NULL, 0, &it, &j);
    s = take(&j);
    CHECK(st == IFCNEXT_ERROR && it == NULL && strstr(s, "\"code\":\"bad_request\""), "bad filter", s);
    free(s);
    ifcnext_close(m);

    ifcnext_handle *bad = NULL;
    st = ifcnext_new("{\"op\":\"open\",\"path\":\"does/not/exist.ifc\"}", &bad, &j);
    s = take(&j);
    CHECK(st == IFCNEXT_ERROR && bad == NULL && strstr(s, "\"error\""), "open missing", s);
    free(s);

    if (failures) return 1;
    printf("PASS c: 69 entities, elements=%d\n", n);
    return 0;
}
