// Validation tests for the C++ SDK on crates/ifcnext-core/tests/data/wall_opening.ifc: Wall 'A'
// (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
// Build (MSVC): cl /nologo /EHsc /std:c++17 /I ..\..\crates\ifcnext-ffi\include validate_test.cpp ifcnext.dll.lib
// Run: validate_test [fixture]   (argv[1], else IFCNEXT_FIXTURE, else the repo path from the working dir)
#ifdef _MSC_VER
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <algorithm>
#include <cstdlib>
#include <functional>
#include <iostream>
#include <string>
#include <vector>

#include "ifcnext.hpp"

#define CHECK(c, what)                            \
    do {                                          \
        if (!(c)) {                               \
            std::cerr << "FAIL " << what << "\n"; \
            return 1;                             \
        }                                         \
    } while (0)

// The two rules, as JSON text: a "TYPES: FORMULA" string (a regular expression) and a rule object.
static const std::string RULES =
    R"([ "IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\\d+$'",
         {"id": "T", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"} ])";

static std::string code_of(const std::function<void()>& f) {
    try {
        f();
    } catch (const ifcnext::Error& e) {
        return e.code();
    }
    return "";
}

static bool contains(const std::vector<std::string>& v, const std::string& x) { return std::find(v.begin(), v.end(), x) != v.end(); }

int main(int argc, char** argv) {
    const char* env = std::getenv("IFCNEXT_FIXTURE");
    std::string fixture = argc > 1 ? argv[1] : env ? env : "../../crates/ifcnext-core/tests/data/wall_opening.ifc";
    ifcnext::check_abi();
    ifcnext::Model m(fixture);

    // rules pass and fail
    ifcnext::ValidationReport r = m.validate(RULES);
    CHECK(!r.ok(), "not ok");
    CHECK(r.rules().size() == 2 && r.rules()[0].status() == "passed", "first rule passed");
    ifcnext::RuleResult t = r.rules()[1];
    CHECK(t.id() == "T" && t.status() == "failed" && t.failed() == 1, "rule T failed once");
    ifcnext::ValidationFailure f = t.failures().at(0);
    CHECK(f.id() == 100 && f.type() == "IFCWALL" && f.result() == "fail", "the failure");
    CHECK(f.message() == "Wall 'A' has no tag", "the message");

    // text rule sets and options
    r = m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1");
    CHECK(r.ok() && r.rules().size() == 2, "text rules");
    r = m.validate(R"({"name": "set", "rules": )" + RULES + "}", R"({"max_failures":0,"only":["T"]})");
    CHECK(r.name() == "set" && r.rules().size() == 1, "rule set, only T");
    CHECK(r.rules()[0].failed() == 1 && r.rules()[0].failures().empty(), "counted, not listed");
    r = m.validate(RULES, R"({"format":"csv"})");
    CHECK(r.formatted().rfind("rule,severity,id,guid,type,name,result,message\n", 0) == 0, "CSV report");
    CHECK(m.validate(R"([{"types":"IfcWall","check":"false","severity":"warning"}])").ok(), "a warning is ok");

    // evaluate
    std::vector<ifcnext::EvaluatedValue> v = m.evaluate("upper([Name])", {"IfcWall"});
    CHECK(v.size() == 1 && v[0].value().as_string() == "WALL 'A'" && v[0].id() == 100, "upper");
    v = m.evaluate("count(elements('IfcWall'))");
    CHECK(v.size() == 1 && v[0].id() == 0 && v[0].value().is_integer() && v[0].value().as_int() == 1, "model formula");
    v = m.evaluate("[Name] + 1", {"IfcWall"});
    CHECK(v[0].error() && v[0].error()->find("not a number") != std::string::npos, "text is not a number");

    // errors and check_formula
    CHECK(code_of([&] { m.validate(R"(["IfcWall: [Name] =="])"); }) == "bad_request", "a rule that does not compile");
    ifcnext::FormulaCheck c = ifcnext::check_formula("[A] > 1");
    CHECK(c.ok() && c.fields() == std::vector<std::string>{"A"}, "check ok");
    c = ifcnext::check_formula("lenn(1)");
    CHECK(!c.ok() && c.problem() && c.problem()->message().find("did you mean \"len\"") != std::string::npos, "check problem");
    CHECK(contains(ifcnext::check_formula().functions(), "regex_replace"), "function names");

    // without keeping the model open
    r = ifcnext::validate(fixture, RULES);
    CHECK(r.rules().size() == 2 && r.rules()[1].failed() == 1, "static validate");

    m.close();
    std::cout << "validate tests: ok\n";
    return 0;
}
