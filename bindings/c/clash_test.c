/* Clash detection tests for the raw C ABI on crates/ifcnext-core/tests/data/clash.ifc.
 *
 * Build (MSVC):  cl /nologo /I ..\..\crates\ifcnext-ffi\include clash_test.c ifcnext.dll.lib
 * Build (gcc):   cc -I ../../crates/ifcnext-ffi/include clash_test.c -L <dir> -lifcnext
 * Run:           clash_test [fixture]  (argv[1], else IFCNEXT_CLASH_FIXTURE, else the repo path from the working dir)
 *
 * No JSON parser: the replies are compact JSON with sorted keys, so the checks are substrings.
 */
#ifdef _MSC_VER
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ifcnext.h"

#define W "1imbKJ$rbU8vnC6J$fTCGl"
#define C "0o_W5bz5zHfQHZwkLdRPL2"
#define B "01GrTtnQ5V0f7ZzvXeFVBS"
#define R "3lK0iS1APSpRN6RGjhSvyT"

static char path[2048]; /* the fixture, escaped for JSON */
static char req[8192];
static ifcnext_handle *m = NULL;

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

/* One call on a model (h) or a static call (h = NULL); returns the JSON (caller frees). */
static char *call(ifcnext_handle *h, const char *r, int32_t *st) {
    ifcnext_bytes j = {0}, b = {0};
    *st = ifcnext_call(h, r, NULL, 0, &j, &b);
    ifcnext_free(b);
    return take(&j);
}

/* Count the occurrences of `needle` in `s`. */
static int occurrences(const char *s, const char *needle) {
    int n = 0;
    size_t k = strlen(needle);
    for (const char *p = strstr(s, needle); p; p = strstr(p + k, needle)) n++;
    return n;
}

static const char *cur = "";   /* the reply being checked, printed on failure */
static const char *group = ""; /* the case being run */
#define FAIL(what)                                                                     \
    do {                                                                               \
        fprintf(stderr, "FAIL [%s] %s\nreply: %s\n", group, what, cur ? cur : "");    \
        exit(1);                                                                       \
    } while (0)
#define OK(st) do { if ((st) != IFCNEXT_OK) FAIL("status is not OK"); } while (0)
#define HAS(s, sub) do { if (!strstr((s), (sub))) FAIL("expected to contain: " sub); } while (0)
#define LACKS(s, sub) do { if (strstr((s), (sub))) FAIL("expected not to contain: " sub); } while (0)
#define TIMES(s, sub, n)                                                                       \
    do {                                                                                       \
        int got_ = occurrences((s), (sub));                                                    \
        if (got_ != (n)) {                                                                     \
            fprintf(stderr, "FAIL [%s] expected %d x %s, got %d\nreply: %s\n", group, (n), sub, \
                    got_, s);                                                                  \
            exit(1);                                                                           \
        }                                                                                      \
    } while (0)

/* Runs model clash tests (JSON array text) and returns the reply; must succeed. */
static char *model_clash(const char *tests) {
    int32_t st;
    snprintf(req, sizeof req, "{\"op\":\"clash\",\"tests\":%s}", tests);
    char *s = call(m, req, &st);
    cur = s;
    OK(st);
    return s;
}

/* Static clash with models/tests as JSON array text; returns the reply and status. */
static char *static_clash(const char *models, const char *tests, int32_t *st) {
    snprintf(req, sizeof req, "{\"op\":\"clash\",\"models\":%s,\"tests\":%s}", models, tests);
    char *s = call(NULL, req, st);
    cur = s;
    return s;
}

/* Expects an error with code bad_request whose message contains `text` (as JSON text). */
static void expect_bad_request(ifcnext_handle *h, const char *r, const char *text) {
    int32_t st;
    char *s = call(h, r, &st);
    cur = s;
    if (st != IFCNEXT_ERROR) FAIL("expected IFCNEXT_ERROR");
    HAS(s, "\"code\":\"bad_request\"");
    if (!strstr(s, text)) {
        fprintf(stderr, "FAIL [%s] message lacks %s\nreply: %s\n", group, text, s);
        exit(1);
    }
    free(s);
}

int main(int argc, char **argv) {
    const char *fixture = argc > 1 ? argv[1] : getenv("IFCNEXT_CLASH_FIXTURE");
    if (!fixture) fixture = "../../crates/ifcnext-core/tests/data/clash.ifc";
    size_t k = 0;
    for (const char *p = fixture; *p && k < sizeof path - 2; p++) {
        if (*p == '\\' || *p == '"') path[k++] = '\\';
        path[k++] = *p;
    }
    path[k] = 0;

    if (ifcnext_abi_version() != IFCNEXT_ABI_VERSION) {
        fprintf(stderr, "FAIL abi version\n");
        return 1;
    }
    snprintf(req, sizeof req, "{\"op\":\"open\",\"path\":\"%s\"}", path);
    ifcnext_bytes j = {0};
    int32_t st = ifcnext_new(req, &m, &j);
    char *s = take(&j);
    cur = s;
    group = "open";
    if (st != IFCNEXT_OK || !m) FAIL("open the fixture");
    free(s);
    int cases = 0;

    /* 1 + 2: report shape and hard clash details */
    group = "report shape";
    s = model_clash("[{\"kind\":\"hard\"}]");
    HAS(s, "\"units\":\"m\"");
    HAS(s, "\"models\":[\"clash\"]");
    HAS(s, "\"elements\":5,");
    HAS(s, "\"triangles\":60");
    HAS(s, "\"errors\":[]");
    HAS(s, "\"mesh_ms\":");
    HAS(s, "\"kind\":\"hard\"");
    HAS(s, "\"name\":\"hard\"");
    HAS(s, "\"tolerance\":0.001");
    HAS(s, "\"limit\":10000");
    HAS(s, "\"b\":null");
    HAS(s, "\"related\":true");
    HAS(s, "\"same_model\":false");
    HAS(s, "\"count\":3,");
    HAS(s, "\"listed\":3,");
    HAS(s, "\"candidates\":3,");
    HAS(s, "\"checked\":3,");
    HAS(s, "\"ms\":");
    LACKS(s, "\"ms\":-");
    LACKS(s, "\"mesh_ms\":-");
    TIMES(s, "\"key\":", 3);
    printf("ok 1 report shape\n");
    cases++;

    group = "hard clash details";
    {
        const char *k0 = strstr(s, "\"key\":\"" C "|" W "\"");
        const char *k1 = strstr(s, "\"key\":\"" B "|" W "\"");
        const char *k2 = strstr(s, "\"key\":\"" B "|" C "\"");
        if (!k0 || !k1 || !k2) FAIL("the three keys");
        if (!(k0 < k1 && k1 < k2)) FAIL("clash order");
    }
    /* first clash: Wall A | Wall A copy (keys are sorted, so "a" comes first in each clash) */
    HAS(s, "\"clashes\":[{\"a\":{\"guid\":\"" W "\",\"id\":36,\"model\":\"clash\",\"name\":\"Wall A\",\"storey\":\"Level 1\",\"type\":\"IFCWALL\"},"
           "\"b\":{\"guid\":\"" C "\",\"id\":44,\"model\":\"clash\",\"name\":\"Wall A copy\",\"storey\":\"Level 1\",\"type\":\"IFCWALL\"},"
           "\"box\":[[0");
    HAS(s, "\"distance\":-0.2,\"key\":\"" C "|" W "\",\"point\":[2");
    /* second clash: full items */
    HAS(s, "{\"a\":{\"guid\":\"" W "\",\"id\":36,\"model\":\"clash\",\"name\":\"Wall A\",\"storey\":\"Level 1\",\"type\":\"IFCWALL\"},"
           "\"b\":{\"guid\":\"" B "\",\"id\":52,\"model\":\"clash\",\"name\":\"Beam 1\",\"storey\":\"Level 1\",\"type\":\"IFCBEAM\"},");
    HAS(s, "\"distance\":-0.2,\"key\":\"" B "|" W "\",\"point\":[1.15,0.1,2.15]");
    HAS(s, "\"box\":[[1");
    /* third clash */
    HAS(s, "\"name\":\"Wall A copy\",\"storey\":\"Level 1\",\"type\":\"IFCWALL\"},\"b\":{\"guid\":\"" B "\"");
    HAS(s, "\"distance\":-0.2,\"key\":\"" B "|" C "\"");
    TIMES(s, "\"distance\":-0.2,", 3);
    LACKS(s, "\"id\":68");
    LACKS(s, "Column far");
    free(s);
    printf("ok 2 hard clash details\n");
    cases++;

    group = "clearance";
    s = model_clash("[{\"kind\":\"clearance\",\"tolerance\":0.05}]");
    HAS(s, "\"count\":5,");
    TIMES(s, "\"distance\":0.03,", 2);
    HAS(s, "\"distance\":0.03,\"key\":\"" W "|" R "\"");
    HAS(s, "\"distance\":0.03,\"key\":\"" C "|" R "\"");
    TIMES(s, ",0.215,", 2);
    TIMES(s, "\"name\":\"Rail 1\"", 2);
    free(s);
    s = model_clash("[{\"kind\":\"clearance\",\"tolerance\":0.02,\"a\":{\"types\":[\"IfcMember\"]},\"b\":{\"types\":[\"IfcWall\"]}}]");
    HAS(s, "\"count\":0,");
    HAS(s, "\"clashes\":[]");
    free(s);
    s = model_clash("[{\"kind\":\"clearance\",\"tolerance\":0.05,\"a\":{\"types\":[\"IfcMember\"]},\"b\":{\"types\":[\"IfcWall\"]}}]");
    HAS(s, "\"elements\":3,");
    HAS(s, "\"count\":2,");
    HAS(s, "\"clashes\":[{\"a\":{\"guid\":\"" W "\",\"id\":36,\"model\":\"clash\",\"name\":\"Wall A\"");
    HAS(s, "\"b\":{\"guid\":\"" R "\",\"id\":60,\"model\":\"clash\",\"name\":\"Rail 1\"");
    {
        const char *first = strstr(s, "\"key\":");
        if (!first || strncmp(first, "\"key\":\"" W "|" R "\"", strlen("\"key\":\"" W "|" R "\"")) != 0)
            FAIL("first clearance key");
    }
    free(s);
    printf("ok 3 clearance\n");
    cases++;

    group = "duplicate";
    s = model_clash("[{\"kind\":\"duplicate\"}]");
    HAS(s, "\"count\":1,");
    HAS(s, "\"candidates\":3,");
    HAS(s, "\"checked\":3,");
    HAS(s, "\"key\":\"" C "|" W "\"");
    TIMES(s, "\"key\":", 1);
    if (!strstr(s, "\"distance\":0,") && !strstr(s, "\"distance\":0.0,")) FAIL("distance 0");
    free(s);
    printf("ok 4 duplicate\n");
    cases++;

    group = "selections";
    s = model_clash("[{\"kind\":\"hard\",\"name\":\"beam x wall\",\"a\":{\"types\":[\"IfcBeam\"]},\"b\":{\"types\":[\"IfcWall\"]}}]");
    HAS(s, "\"elements\":3,");
    HAS(s, "\"count\":2,");
    HAS(s, "\"name\":\"beam x wall\"");
    HAS(s, "\"key\":\"" B "|" W "\"");
    HAS(s, "\"key\":\"" B "|" C "\"");
    free(s);
    s = model_clash("[{\"kind\":\"hard\",\"a\":{\"types\":[\"ifcbe*\"]},\"b\":{\"types\":[\"IfcWall\"]}}]");
    HAS(s, "\"count\":2,");
    free(s);
    s = model_clash("[{\"kind\":\"hard\",\"a\":{\"where\":[\"name=Beam 1\"]},\"b\":{\"types\":[\"IfcWall\"]}}]");
    HAS(s, "\"count\":2,");
    free(s);
    s = model_clash("[{\"kind\":\"hard\",\"a\":{\"where\":[\"name=Beam 1\"]}}]");
    HAS(s, "\"elements\":1,");
    HAS(s, "\"count\":0,");
    free(s);
    printf("ok 5-6 selections by type and where\n");
    cases += 2;

    group = "limit";
    s = model_clash("[{\"kind\":\"hard\",\"limit\":1}]");
    HAS(s, "\"count\":3,");
    HAS(s, "\"listed\":1,");
    TIMES(s, "\"key\":", 1);
    free(s);
    printf("ok 7 limit\n");
    cases++;

    group = "ignore same";
    s = model_clash("[{\"kind\":\"hard\",\"ignore\":{\"same\":[\"type\"]}}]");
    HAS(s, "\"count\":2,");
    HAS(s, "\"candidates\":3,");
    HAS(s, "\"checked\":2,");
    LACKS(s, "\"key\":\"" C "|" W "\"");
    free(s);
    printf("ok 8 ignore same\n");
    cases++;

    group = "several tests";
    s = model_clash("[{\"kind\":\"hard\",\"name\":\"first\"},{\"kind\":\"duplicate\",\"name\":\"second\"}]");
    {
        const char *t1 = strstr(s, "\"name\":\"first\"");
        const char *t2 = strstr(s, "\"name\":\"second\"");
        if (!t1 || !t2 || t1 > t2) FAIL("tests in order");
        /* each test result ends with its "test" object, so its count comes before its name */
        const char *c3 = strstr(s, "\"count\":3,");
        const char *c1 = strstr(s, "\"count\":1,");
        if (!c3 || !c1 || !(c3 < t1 && t1 < c1 && c1 < t2)) FAIL("counts 3 then 1");
    }
    free(s);
    printf("ok 9 several tests in order\n");
    cases++;

    group = "model name";
    snprintf(req, sizeof req, "{\"op\":\"clash\",\"tests\":[{\"kind\":\"hard\"}],\"name\":\"site\"}");
    s = call(m, req, &st);
    cur = s;
    OK(st);
    HAS(s, "\"models\":[\"site\"]");
    TIMES(s, "\"model\":\"site\"", 6);
    LACKS(s, "\"model\":\"clash\"");
    free(s);
    printf("ok 10 model name\n");
    cases++;

    group = "static, two models";
    {
        char models[4600];
        snprintf(models, sizeof models, "[{\"path\":\"%s\",\"name\":\"arch\"},{\"path\":\"%s\",\"name\":\"mep\"}]", path, path);
        s = static_clash(models,
                         "[{\"kind\":\"hard\",\"a\":{\"models\":[\"arch\"],\"types\":[\"IfcWall\"]},"
                         "\"b\":{\"models\":[\"mep\"],\"types\":[\"IfcBeam\"]}}]",
                         &st);
        OK(st);
        HAS(s, "\"models\":[\"arch\",\"mep\"]");
        HAS(s, "\"elements\":3,");
        HAS(s, "\"count\":2,");
        HAS(s, "\"clashes\":[{\"a\":{\"guid\":\"" W "\",\"id\":36,\"model\":\"arch\",\"name\":\"Wall A\"");
        HAS(s, "\"b\":{\"guid\":\"" B "\",\"id\":52,\"model\":\"mep\",\"name\":\"Beam 1\"");
        HAS(s, "\"distance\":-0.2,\"key\":\"" B "|" W "\"");
        free(s);
        printf("ok 11 static, two models\n");
        cases++;

        group = "static, plain path";
        snprintf(models, sizeof models, "[\"%s\"]", path);
        s = static_clash(models, "[{\"kind\":\"duplicate\"}]", &st);
        OK(st);
        HAS(s, "\"models\":[\"clash\"]");
        HAS(s, "\"count\":1,");
        free(s);
        printf("ok 12 static, plain path\n");
        cases++;

        group = "errors";
        expect_bad_request(m, "{\"op\":\"clash\",\"tests\":[{\"kind\":\"nope\"}]}", "unknown kind \\\"nope\\\"");
        expect_bad_request(m, "{\"op\":\"clash\",\"tests\":[]}", "no tests given");
        expect_bad_request(m, "{\"op\":\"clash\",\"tests\":[{\"kind\":\"clearance\",\"tolerance\":-1}]}", "tolerance");
        expect_bad_request(m, "{\"op\":\"clash\",\"tests\":[{\"kind\":\"hard\",\"a\":{\"where\":[\"bad filter\"]}}]}", "bad filter");
        snprintf(req, sizeof req, "{\"op\":\"clash\",\"models\":[{\"path\":\"%s\"},{\"path\":\"%s\"}],\"tests\":[{\"kind\":\"hard\"}]}",
                 path, path);
        expect_bad_request(NULL, req, "two models are named");
        expect_bad_request(NULL, "{\"op\":\"clash\",\"models\":[],\"tests\":[{\"kind\":\"hard\"}]}", "models");
        snprintf(models, sizeof models, "[\"%s.missing\"]", path);
        s = static_clash(models, "[{\"kind\":\"hard\"}]", &st);
        if (st != IFCNEXT_ERROR) FAIL("missing file: expected IFCNEXT_ERROR");
        HAS(s, "\"error\"");
        LACKS(s, "\"code\":\"bad_request\"");
        free(s);
        s = model_clash("[{\"kind\":\"duplicate\"}]");
        HAS(s, "\"count\":1,");
        free(s);
        printf("ok 13 errors\n");
        cases++;
    }

    ifcnext_close(m);
    printf("PASS c clash: %d cases\n", cases);
    return 0;
}
