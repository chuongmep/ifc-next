/* Conversion tests for the raw C ABI on crates/ifcnext-core/tests/data/wall_opening.ifc.
 *
 * Build (MSVC):  cl /nologo /I ..\..\crates\ifcnext-ffi\include convert_test.c ifcnext.dll.lib
 * Build (gcc):   cc -I ../../crates/ifcnext-ffi/include convert_test.c -L <dir> -lifcnext
 * Run:           convert_test [fixture]  (argv[1], else IFCNEXT_FIXTURE, else the repo path from the working dir)
 *
 * The outputs are written to the working directory (convert_test.*) and removed first.
 * No JSON parser: the replies are compact JSON with sorted keys, so the checks are substrings.
 */
#ifdef _MSC_VER
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ifcnext.h"

static char path[2048]; /* the fixture, escaped for JSON */
static char req[8192];
static ifcnext_handle *m = NULL;
static const char *cur = "";
static const char *group = "";

#define FAIL(what)                                                                  \
    do {                                                                            \
        fprintf(stderr, "FAIL [%s] %s\nreply: %s\n", group, what, cur ? cur : ""); \
        exit(1);                                                                    \
    } while (0)
#define OK(st) do { if ((st) != IFCNEXT_OK) FAIL("status is not OK"); } while (0)
#define HAS(s, sub) do { if (!strstr((s), (sub))) FAIL("expected to contain: " sub); } while (0)

static char *take(ifcnext_bytes *b) {
    char *s = (char *)malloc(b->len + 1);
    if (b->len) memcpy(s, b->ptr, b->len);
    s[b->len] = 0;
    ifcnext_free(*b);
    b->ptr = NULL;
    b->len = 0;
    return s;
}

/* One call; returns the JSON (caller frees) and, when `bin` is given, the binary buffer. */
static char *call(ifcnext_handle *h, const char *r, int32_t *st, ifcnext_bytes *bin) {
    ifcnext_bytes j = {0}, b = {0};
    *st = ifcnext_call(h, r, NULL, 0, &j, &b);
    if (bin) *bin = b;
    else ifcnext_free(b);
    return take(&j);
}

static long file_size(const char *f) {
    FILE *fp = fopen(f, "rb");
    if (!fp) return -1;
    fseek(fp, 0, SEEK_END);
    long n = ftell(fp);
    fclose(fp);
    return n;
}

static int starts_with_file(const char *f, const char *prefix, size_t n) {
    char buf[64] = {0};
    FILE *fp = fopen(f, "rb");
    if (!fp) return 0;
    size_t got = fread(buf, 1, n, fp);
    fclose(fp);
    return got == n && memcmp(buf, prefix, n) == 0;
}

int main(int argc, char **argv) {
    const char *fixture = argc > 1 ? argv[1] : getenv("IFCNEXT_FIXTURE");
    if (!fixture) fixture = "../../crates/ifcnext-core/tests/data/wall_opening.ifc";
    size_t k = 0;
    for (const char *p = fixture; *p && k < sizeof path - 2; p++) {
        if (*p == '\\' || *p == '"') path[k++] = '\\';
        path[k++] = *p;
    }
    path[k] = 0;
    const char *outs[] = {"convert_test.csv", "convert_test.sqlite", "convert_test.glb", "convert_test.xer"};
    for (size_t i = 0; i < sizeof outs / sizeof *outs; i++) remove(outs[i]);

    snprintf(req, sizeof req, "{\"op\":\"open\",\"path\":\"%s\"}", path);
    ifcnext_bytes j = {0};
    int32_t st = ifcnext_new(req, &m, &j);
    char *s = take(&j);
    cur = s;
    group = "open";
    if (st != IFCNEXT_OK || !m) FAIL("open the fixture");
    free(s);

    group = "a file, the format from the extension";
    s = call(m, "{\"op\":\"convert\",\"output\":\"convert_test.csv\"}", &st, NULL);
    cur = s;
    OK(st);
    HAS(s, "\"format\":\"csv\"");
    HAS(s, "{\"columns\":14,\"name\":\"elements\",\"rows\":7}");
    if (!starts_with_file("convert_test.csv", "id,type,", 8)) FAIL("the CSV starts with its header");
    free(s);

    group = "bytes";
    ifcnext_bytes bin = {0};
    s = call(m, "{\"op\":\"convert\",\"format\":\"csv\",\"types\":[\"IfcWall\"],\"select\":[\"id\",\"name\"]}", &st, &bin);
    cur = s;
    OK(st);
    HAS(s, "\"files\":[]");
    const char *want = "id,name\r\n100,Wall 'A'\r\n";
    if (bin.len != strlen(want) || memcmp(bin.ptr, want, bin.len) != 0) FAIL("the CSV bytes");
    ifcnext_free(bin);
    free(s);
    s = call(m, "{\"op\":\"convert\",\"format\":\"obj\"}", &st, NULL);
    cur = s;
    if (st != IFCNEXT_ERROR) FAIL("obj is two files: no bytes");
    HAS(s, "\"code\":\"bad_request\"");
    free(s);

    group = "static, tables, overwrite";
    snprintf(req, sizeof req, "{\"op\":\"convert\",\"path\":\"%s\",\"output\":\"convert_test.sqlite\"}", path);
    s = call(NULL, req, &st, NULL);
    cur = s;
    OK(st);
    HAS(s, "\"name\":\"elements\"");
    HAS(s, "\"name\":\"properties\"");
    HAS(s, "\"name\":\"tree\"");
    HAS(s, "\"name\":\"model\"");
    if (!starts_with_file("convert_test.sqlite", "SQLite format 3", 16)) FAIL("a SQLite file");
    free(s);
    s = call(NULL, req, &st, NULL);
    cur = s;
    if (st != IFCNEXT_ERROR) FAIL("an existing file is kept");
    HAS(s, "\"code\":\"exists\"");
    free(s);

    group = "geometry and schedule";
    s = call(m, "{\"op\":\"convert\",\"output\":\"convert_test.glb\",\"center\":true}", &st, NULL);
    cur = s;
    OK(st);
    HAS(s, "\"products\":2,");
    HAS(s, "\"failed\":0,");
    if (!starts_with_file("convert_test.glb", "glTF", 4)) FAIL("a GLB file");
    free(s);
    s = call(m, "{\"op\":\"convert\",\"output\":\"convert_test.xer\"}", &st, NULL);
    cur = s;
    if (st != IFCNEXT_ERROR) FAIL("no tasks, no XER");
    HAS(s, "\"code\":\"bad_request\"");
    if (file_size("convert_test.xer") >= 0) FAIL("a failed conversion leaves nothing");
    free(s);
    s = call(m, "{\"op\":\"convert\",\"output\":\"convert_test.xer\",\"activities\":\"elements\"}", &st, NULL);
    cur = s;
    OK(st);
    HAS(s, "\"name\":\"TASK\"");
    free(s);

    group = "formats";
    s = call(NULL, "{\"op\":\"convert\",\"formats\":true}", &st, NULL);
    cur = s;
    OK(st);
    HAS(s, "\"name\":\"parquet\"");
    HAS(s, "\"name\":\"usd\"");
    free(s);

    ifcnext_close(m);
    for (size_t i = 0; i < sizeof outs / sizeof *outs; i++) remove(outs[i]);
    printf("convert tests: ok\n");
    return 0;
}
