/* Validation tests for the raw C ABI on crates/ifcnext-core/tests/data/wall_opening.ifc:
 * Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
 *
 * Build (MSVC):  cl /nologo /I ..\..\crates\ifcnext-ffi\include validate_test.c ifcnext.dll.lib
 * Build (gcc):   cc -I ../../crates/ifcnext-ffi/include validate_test.c -L <dir> -lifcnext
 * Run:           validate_test [fixture]  (argv[1], else IFCNEXT_FIXTURE, else the repo path from the working dir)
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

/* The two rules, as JSON: a "TYPES: FORMULA" string (a regular expression) and a rule object. */
#define RULES                                                       \
    "[\"IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\\\\d+$'\","  \
    "{\"id\":\"T\",\"types\":\"IfcWall\",\"check\":\"[Tag] is not null\",\"message\":\"{[Name]} has no tag\"}]"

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

/* One call; returns the JSON reply (caller frees). */
static char *call(ifcnext_handle *h, const char *r, int32_t *st) {
    ifcnext_bytes j = {0}, b = {0};
    *st = ifcnext_call(h, r, NULL, 0, &j, &b);
    ifcnext_free(b);
    return take(&j);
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

    snprintf(req, sizeof req, "{\"op\":\"open\",\"path\":\"%s\"}", path);
    ifcnext_bytes j = {0};
    int32_t st = ifcnext_new(req, &m, &j);
    char *s = take(&j);
    cur = s;
    group = "open";
    if (st != IFCNEXT_OK || !m) FAIL("open the fixture");
    free(s);

    group = "rules pass and fail";
    s = call(m, "{\"op\":\"validate\",\"rules\":" RULES "}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"ok\":false");
    /* the first rule passed, then comes the second */
    HAS(s, "\"status\":\"passed\",\"truncated\":false},{");
    HAS(s, "\"failed\":1,\"failures\":[{\"guid\":\"0aS3BCk291UvhgP2a6eflL\",\"id\":100,"
           "\"message\":\"Wall 'A' has no tag\",\"name\":\"Wall 'A'\",\"result\":\"fail\",\"type\":\"IFCWALL\"");
    HAS(s, "\"id\":\"T\"");
    HAS(s, "\"status\":\"failed\"");
    free(s);

    group = "text rule sets and options";
    s = call(m, "{\"op\":\"validate\",\"rules\":\"# two rules\\nIfcWall: true\\nIfcSlab: count(elements('IfcWall')) == 1\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"ok\":true");
    HAS(s, "\"rules\":2,");
    free(s);
    s = call(m, "{\"op\":\"validate\",\"rules\":{\"name\":\"set\",\"rules\":" RULES "},\"max_failures\":0,\"only\":[\"T\"]}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"name\":\"set\"");
    HAS(s, "\"rules\":1,");
    HAS(s, "\"failed\":1,\"failures\":[],");
    free(s);
    s = call(m, "{\"op\":\"validate\",\"rules\":" RULES ",\"format\":\"csv\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"text\":\"rule,severity,id,guid,type,name,result,message\\n");
    free(s);
    s = call(m, "{\"op\":\"validate\",\"rules\":[{\"types\":\"IfcWall\",\"check\":\"false\",\"severity\":\"warning\"}]}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"ok\":true");
    free(s);

    group = "evaluate";
    s = call(m, "{\"op\":\"evaluate\",\"formula\":\"upper([Name])\",\"types\":[\"IfcWall\"]}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"values\":[{\"id\":100,\"name\":\"Wall 'A'\",\"type\":\"IFCWALL\",\"value\":\"WALL 'A'\"}");
    free(s);
    s = call(m, "{\"op\":\"evaluate\",\"formula\":\"count(elements('IfcWall'))\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"values\":[{\"id\":0,");
    HAS(s, "\"value\":1}");
    free(s);
    s = call(m, "{\"op\":\"evaluate\",\"formula\":\"[Name] + 1\",\"types\":\"IfcWall\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"error\":\"");
    HAS(s, "not a number");
    free(s);

    group = "errors and validate_check";
    s = call(m, "{\"op\":\"validate\",\"rules\":[\"IfcWall: [Name] ==\"]}", &st);
    cur = s;
    if (st != IFCNEXT_ERROR) FAIL("a rule that does not compile");
    HAS(s, "\"code\":\"bad_request\"");
    free(s);
    s = call(NULL, "{\"op\":\"validate_check\",\"formula\":\"[A] > 1\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "{\"fields\":[\"A\"],\"ok\":true}");
    free(s);
    s = call(NULL, "{\"op\":\"validate_check\",\"formula\":\"lenn(1)\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"ok\":false");
    HAS(s, "did you mean \\\"len\\\"");
    free(s);
    s = call(NULL, "{\"op\":\"validate_check\"}", &st);
    cur = s;
    OK(st);
    HAS(s, "\"regex_replace\"");
    free(s);

    group = "without keeping the model open";
    snprintf(req, sizeof req, "{\"op\":\"validate\",\"path\":\"%s\",\"rules\":" RULES "}", path);
    s = call(NULL, req, &st);
    cur = s;
    OK(st);
    HAS(s, "\"failed\":1,\"failures\":[{");
    HAS(s, "\"id\":\"T\"");
    free(s);

    ifcnext_close(m);
    printf("validate tests: ok\n");
    return 0;
}
