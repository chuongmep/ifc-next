// Clash detection tests for the C++ SDK on crates/ifcnext-core/tests/data/clash.ifc.
// Build (MSVC): cl /nologo /EHsc /std:c++17 /I ..\..\crates\ifcnext-ffi\include clash_test.cpp ifcnext.dll.lib
// Run: clash_test [fixture]   (argv[1], else IFCNEXT_CLASH_FIXTURE, else the repo path from the working dir)
#ifdef _MSC_VER
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <set>
#include <string>
#include <vector>

#include "ifcnext.hpp"

#define CHECK(c, what)                                         \
    do {                                                       \
        if (!(c)) {                                            \
            std::cerr << "FAIL " << what << "\n";              \
            return 1;                                          \
        }                                                      \
    } while (0)

#define EQ(got, want, what)                                                              \
    do {                                                                                 \
        auto g_ = (got);                                                                 \
        auto w_ = (want);                                                                \
        if (!(g_ == w_)) {                                                               \
            std::cerr << "FAIL " << what << ": expected " << w_ << ", got " << g_ << "\n"; \
            return 1;                                                                    \
        }                                                                                \
    } while (0)

#define NEAR(got, want, what)                                                            \
    do {                                                                                 \
        double g_ = (got), w_ = (want);                                                  \
        if (!(std::fabs(g_ - w_) <= 1e-6)) {                                             \
            std::cerr << "FAIL " << what << ": expected " << w_ << ", got " << g_ << "\n"; \
            return 1;                                                                    \
        }                                                                                \
    } while (0)

#define NEARVEC(got, x, y, z, what)                         \
    do {                                                    \
        auto v_ = (got);                                    \
        CHECK(v_.size() == 3, what << ": size " << v_.size()); \
        NEAR(v_[0], x, what << "[0]");                      \
        NEAR(v_[1], y, what << "[1]");                      \
        NEAR(v_[2], z, what << "[2]");                      \
    } while (0)

// Expects `stmt` to throw ifcnext::Error with code "bad_request" and `text` in the message.
#define BAD_REQUEST(stmt, text)                                                                       \
    do {                                                                                              \
        bool thrown_ = false;                                                                         \
        try {                                                                                         \
            stmt;                                                                                     \
        } catch (const ifcnext::Error& e) {                                                           \
            thrown_ = true;                                                                           \
            EQ(e.code(), std::string("bad_request"), #stmt);                                          \
            CHECK(e.message().find(text) != std::string::npos, #stmt << ": message " << e.message()); \
        }                                                                                             \
        CHECK(thrown_, #stmt << ": no error");                                                        \
    } while (0)

static const std::string W = "1imbKJ$rbU8vnC6J$fTCGl";
static const std::string C = "0o_W5bz5zHfQHZwkLdRPL2";
static const std::string B = "01GrTtnQ5V0f7ZzvXeFVBS";
static const std::string R = "3lK0iS1APSpRN6RGjhSvyT";

static std::set<std::string> names(const ifcnext::Clash& c) { return {c.a().name(), c.b().name()}; }

static int run(const std::string& F) {
    using V = std::vector<std::string>;
    int cases = 0;
    const std::string FQ = ifcnext::detail::quote(F);
    ifcnext::Model m(F);

    {  // 1. report shape
        auto r = m.clash(R"([{"kind":"hard"}])");
        EQ(r.units(), std::string("m"), "units");
        CHECK(r.models() == V{"clash"}, "models " << r);
        EQ(r.elements(), 5, "elements");
        EQ(r.triangles(), 60, "triangles");
        CHECK(r.errors().empty(), "errors " << r);
        CHECK(r.mesh_ms() >= 0 && r["mesh_ms"].is_number(), "mesh_ms");
        auto ts = r.tests();
        EQ(ts.size(), 1u, "tests");
        const auto& t = ts[0];
        const ifcnext::Json& test = t.test();
        EQ(test["kind"].as_string(), std::string("hard"), "test.kind");
        EQ(test["name"].as_string(), std::string("hard"), "test.name");
        NEAR(test["tolerance"].as_double(), 0.001, "test.tolerance");
        EQ(test["limit"].as_int(), 10000, "test.limit");
        CHECK(test["b"].is_null(), "test.b");
        CHECK(test["ignore"]["related"].is_bool() && test["ignore"]["related"].as_bool(), "ignore.related");
        CHECK(test["ignore"]["same_model"].is_bool() && !test["ignore"]["same_model"].as_bool(true), "ignore.same_model");
        EQ(t.count(), 3, "count");
        EQ(t.listed(), 3, "listed");
        EQ(t.candidates(), 3, "candidates");
        EQ(t.checked(), 3, "checked");
        CHECK(t.ms() >= 0, "ms");
        std::printf("ok 1 report shape\n");
        cases++;
    }
    {  // 2. hard clash details
        auto cs = m.clash(R"([{"kind":"hard"}])").tests()[0].clashes();
        EQ(cs.size(), 3u, "clashes");
        EQ(cs[0].a().name(), std::string("Wall A"), "[0].a.name");
        EQ(cs[0].b().name(), std::string("Wall A copy"), "[0].b.name");
        NEAR(cs[0].distance(), -0.2, "[0].distance");
        NEARVEC(cs[0].point(), 2, 0.1, 1.5, "[0].point");
        auto box0 = cs[0].box();
        CHECK(box0.size() == 2, "[0].box size");
        NEARVEC(box0[0], 0, 0, 0, "[0].box min");
        NEARVEC(box0[1], 4, 0.2, 3, "[0].box max");
        EQ(cs[0].key(), C + "|" + W, "[0].key");

        auto a = cs[1].a(), b = cs[1].b();
        EQ(a.model(), std::string("clash"), "[1].a.model");
        EQ(a.id(), 36, "[1].a.id");
        CHECK(a["id"].is_integer(), "[1].a.id integer");
        EQ(a.guid(), W, "[1].a.guid");
        EQ(a.type(), std::string("IFCWALL"), "[1].a.type");
        EQ(a.name(), std::string("Wall A"), "[1].a.name");
        EQ(a.storey(), std::string("Level 1"), "[1].a.storey");
        EQ(b.model(), std::string("clash"), "[1].b.model");
        EQ(b.id(), 52, "[1].b.id");
        EQ(b.guid(), B, "[1].b.guid");
        EQ(b.type(), std::string("IFCBEAM"), "[1].b.type");
        EQ(b.name(), std::string("Beam 1"), "[1].b.name");
        EQ(b.storey(), std::string("Level 1"), "[1].b.storey");
        NEAR(cs[1].distance(), -0.2, "[1].distance");
        NEARVEC(cs[1].point(), 1.15, 0.1, 2.15, "[1].point");
        auto box1 = cs[1].box();
        CHECK(box1.size() == 2, "[1].box size");
        NEARVEC(box1[0], 1, 0, 2, "[1].box min");
        NEARVEC(box1[1], 1.3, 0.2, 2.3, "[1].box max");
        EQ(cs[1].key(), B + "|" + W, "[1].key");

        EQ(cs[2].a().name(), std::string("Wall A copy"), "[2].a.name");
        EQ(cs[2].b().name(), std::string("Beam 1"), "[2].b.name");
        NEAR(cs[2].distance(), -0.2, "[2].distance");
        EQ(cs[2].key(), B + "|" + C, "[2].key");
        for (const auto& c : cs) CHECK(c.a().id() != 68 && c.b().id() != 68, "column clashes: " << c);
        std::printf("ok 2 hard clash details\n");
        cases++;
    }
    {  // 3. clearance
        auto t = m.clash(R"([{"kind":"clearance","tolerance":0.05}])").tests()[0];
        EQ(t.count(), 5, "clearance count");
        std::set<std::string> others;
        int rails = 0;
        for (const auto& c : t.clashes()) {
            if (c.a().name() != "Rail 1" && c.b().name() != "Rail 1") continue;
            rails++;
            others.insert(c.a().name() == "Rail 1" ? c.b().name() : c.a().name());
            NEAR(c.distance(), 0.03, "rail gap");
            NEAR(c.point()[1], 0.215, "rail point y");
            NEAR(c.box()[0][1], 0.2, "rail box min y");
            NEAR(c.box()[1][1], 0.23, "rail box max y");
        }
        EQ(rails, 2, "rail clashes");
        CHECK((others == std::set<std::string>{"Wall A", "Wall A copy"}), "rail partners");
        const std::string sel = R"("a":{"types":["IfcMember"]},"b":{"types":["IfcWall"]})";
        EQ(m.clash(R"([{"kind":"clearance","tolerance":0.02,)" + sel + "}]").tests()[0].count(), 0, "tolerance 0.02");
        auto r = m.clash(R"([{"kind":"clearance","tolerance":0.05,)" + sel + "}]");
        EQ(r.elements(), 3, "selected elements");
        EQ(r.tests()[0].count(), 2, "selected count");
        auto c0 = r.tests()[0].clashes()[0];
        EQ(c0.a().name(), std::string("Wall A"), "selected a");
        EQ(c0.b().name(), std::string("Rail 1"), "selected b");
        EQ(c0.key(), W + "|" + R, "selected key");
        std::printf("ok 3 clearance\n");
        cases++;
    }
    {  // 4. duplicate
        auto t = m.clash(R"([{"kind":"duplicate"}])").tests()[0];
        EQ(t.count(), 1, "duplicate count");
        EQ(t.candidates(), 3, "duplicate candidates");
        EQ(t.checked(), 3, "duplicate checked");
        auto c = t.clashes()[0];
        CHECK((names(c) == std::set<std::string>{"Wall A", "Wall A copy"}), "duplicate pair " << c);
        NEAR(c.distance(), 0, "duplicate distance");
        std::printf("ok 4 duplicate\n");
        cases++;
    }
    {  // 5. selections by type
        auto r = m.clash(R"([{"kind":"hard","name":"beam x wall","a":{"types":["IfcBeam"]},"b":{"types":["IfcWall"]}}])");
        EQ(r.elements(), 3, "elements");
        auto t = r.tests()[0];
        EQ(t.count(), 2, "count");
        EQ(t.test()["name"].as_string(), std::string("beam x wall"), "name echoed");
        auto cs = t.clashes();
        CHECK((names(cs[0]) == std::set<std::string>{"Wall A", "Beam 1"}), "pair 0 " << cs[0]);
        CHECK((names(cs[1]) == std::set<std::string>{"Wall A copy", "Beam 1"}), "pair 1 " << cs[1]);
        EQ(m.clash(R"([{"kind":"hard","a":{"types":["ifcbe*"]},"b":{"types":["IfcWall"]}}])").tests()[0].count(), 2,
           "wildcard");
        std::printf("ok 5 selections by type\n");
        cases++;
    }
    {  // 6. selections by where
        EQ(m.clash(R"([{"kind":"hard","a":{"where":["name=Beam 1"]},"b":{"types":["IfcWall"]}}])").tests()[0].count(), 2,
           "where + types");
        auto r = m.clash(R"([{"kind":"hard","a":{"where":["name=Beam 1"]}}])");
        EQ(r.elements(), 1, "where alone elements");
        EQ(r.tests()[0].count(), 0, "where alone count");
        std::printf("ok 6 selections by where\n");
        cases++;
    }
    {  // 7. limit
        auto t = m.clash(R"([{"kind":"hard","limit":1}])").tests()[0];
        EQ(t.count(), 3, "count");
        EQ(t.listed(), 1, "listed");
        EQ(t.clashes().size(), 1u, "clashes");
        std::printf("ok 7 limit\n");
        cases++;
    }
    {  // 8. ignore same
        auto t = m.clash(R"([{"kind":"hard","ignore":{"same":["type"]}}])").tests()[0];
        EQ(t.count(), 2, "count");
        EQ(t.candidates(), 3, "candidates");
        EQ(t.checked(), 2, "checked");
        for (const auto& c : t.clashes())
            CHECK((names(c) != std::set<std::string>{"Wall A", "Wall A copy"}), "walls not ignored " << c);
        std::printf("ok 8 ignore same\n");
        cases++;
    }
    {  // 9. several tests, in order
        auto ts = m.clash(R"([{"kind":"hard","name":"first"},{"kind":"duplicate","name":"second"}])").tests();
        EQ(ts.size(), 2u, "tests");
        EQ(ts[0].test()["name"].as_string(), std::string("first"), "first name");
        EQ(ts[0].count(), 3, "first count");
        EQ(ts[1].test()["name"].as_string(), std::string("second"), "second name");
        EQ(ts[1].count(), 1, "second count");
        std::printf("ok 9 several tests in order\n");
        cases++;
    }
    {  // 10. model name
        auto r = m.clash(R"([{"kind":"hard"}])", "site");
        CHECK(r.models() == V{"site"}, "models " << r);
        auto cs = r.tests()[0].clashes();
        CHECK(!cs.empty(), "clashes");
        for (const auto& c : cs) CHECK(c.a().model() == "site" && c.b().model() == "site", "item model " << c);
        std::printf("ok 10 model name\n");
        cases++;
    }
    {  // 11. static, two models
        auto r = ifcnext::clash("[{\"path\":" + FQ + ",\"name\":\"arch\"},{\"path\":" + FQ + ",\"name\":\"mep\"}]",
                                R"([{"kind":"hard","a":{"models":["arch"],"types":["IfcWall"]},"b":{"models":["mep"],"types":["IfcBeam"]}}])");
        CHECK((r.models() == V{"arch", "mep"}), "models " << r);
        EQ(r.elements(), 3, "elements");
        EQ(r.tests()[0].count(), 2, "count");
        auto c = r.tests()[0].clashes()[0];
        EQ(c.a().model(), std::string("arch"), "a.model");
        EQ(c.a().id(), 36, "a.id");
        EQ(c.a().name(), std::string("Wall A"), "a.name");
        EQ(c.b().model(), std::string("mep"), "b.model");
        EQ(c.b().id(), 52, "b.id");
        EQ(c.b().name(), std::string("Beam 1"), "b.name");
        NEAR(c.distance(), -0.2, "distance");
        EQ(c.key(), B + "|" + W, "key");
        std::printf("ok 11 static, two models\n");
        cases++;
    }
    {  // 12. static, plain path
        auto r = ifcnext::clash("[" + FQ + "]", R"([{"kind":"duplicate"}])");
        CHECK(r.models() == V{"clash"}, "models " << r);
        EQ(r.tests()[0].count(), 1, "count");
        std::printf("ok 12 static, plain path\n");
        cases++;
    }
    {  // 13. errors
        BAD_REQUEST(m.clash(R"([{"kind":"nope"}])"), "unknown kind \"nope\"");
        BAD_REQUEST(m.clash("[]"), "no tests given");
        BAD_REQUEST(m.clash(R"([{"kind":"clearance","tolerance":-1}])"), "tolerance");
        BAD_REQUEST(m.clash(R"([{"kind":"hard","a":{"where":["bad filter"]}}])"), "bad filter");
        BAD_REQUEST(ifcnext::clash("[{\"path\":" + FQ + "},{\"path\":" + FQ + "}]", R"([{"kind":"hard"}])"),
                    "two models are named");
        BAD_REQUEST(ifcnext::clash("[]", R"([{"kind":"hard"}])"), "models");
        bool thrown = false;
        try {
            ifcnext::clash("[" + ifcnext::detail::quote(F + ".missing") + "]", R"([{"kind":"hard"}])");
        } catch (const ifcnext::Error& e) {
            thrown = true;
            CHECK(e.code() != "bad_request", "missing file code " << e.code());
        }
        CHECK(thrown, "missing file: no error");
        EQ(m.clash(R"([{"kind":"duplicate"}])").tests()[0].count(), 1, "model works after errors");
        std::printf("ok 13 errors\n");
        cases++;
    }
    {  // 14. typed views agree with the raw JSON
        auto r = m.clash(R"([{"kind":"hard"}])");
        CHECK(r["elements"].is_integer() && r["triangles"].is_integer(), "integers " << r);
        for (const auto& c : r.tests()[0].clashes()) {
            CHECK(c["distance"].is_number(), "distance number");
            EQ(c.distance(), c["distance"].as_double(), "distance typed");
            CHECK(c["a"]["id"].is_integer() && c["b"]["id"].is_integer(), "ids integer");
            EQ(c.a().id(), c["a"]["id"].as_int(), "a.id typed");
            auto box = c.box();
            CHECK(box.size() == 2 && box[0].size() == 3 && box[1].size() == 3, "box 2x3");
            EQ(c.point().size(), 3u, "point size");
            std::string g1 = c.a().guid(), g2 = c.b().guid();
            EQ(c.key(), g1 < g2 ? g1 + "|" + g2 : g2 + "|" + g1, "key = sorted guids");
        }
        std::printf("ok 14 typed views\n");
        cases++;
    }
    std::printf("PASS cpp clash: %d cases\n", cases);
    return 0;
}

int main(int argc, char** argv) {
    std::string F;
    if (argc > 1) F = argv[1];
    else if (const char* e = std::getenv("IFCNEXT_CLASH_FIXTURE")) F = e;
    else F = "../../crates/ifcnext-core/tests/data/clash.ifc";
    try {
        ifcnext::check_abi();
        return run(F);
    } catch (const std::exception& e) {
        std::cerr << "FAIL unexpected error: " << e.what() << "\n";
        return 1;
    }
}
