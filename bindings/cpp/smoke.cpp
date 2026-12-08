// Build (MSVC): cl /nologo /EHsc /std:c++17 /I ..\..\crates\ifcnext-ffi\include smoke.cpp ifcnext.dll.lib
#include <cstdio>
#include <iostream>

#include "ifcnext.hpp"

#define CHECK(c, what)                                         \
    do {                                                       \
        if (!(c)) {                                            \
            std::cerr << "FAIL " << what << "\n";              \
            return 1;                                          \
        }                                                      \
    } while (0)

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    try {
        ifcnext::check_abi();
        CHECK(ifcnext::call_static(R"({"op":"version"})").find("\"abi\":1") != std::string::npos, "version");
        int n = 0;
        {
            ifcnext::Model m(argv[1]);
            auto info = m.info();
            CHECK(info.find("\"schema\":\"IFC4\"") != std::string::npos, "info " + info);
            CHECK(info.find("\"entities\":69") != std::string::npos, "info " + info);
            CHECK(m.count(R"(["IfcWall"])") == 1, "count");
            auto wall = m.get({100});
            CHECK(wall.find("Wall 'A'") != std::string::npos, "get " + wall);
            bool s100 = false, s300 = false;
            for (const std::string& rec : m.elements(R"(["IfcWall","IfcSlab"])", "", R"(["id","name"])")) {
                n++;
                s100 |= rec.find("\"id\":100,") != std::string::npos;
                s300 |= rec.find("\"id\":300,") != std::string::npos;
            }
            CHECK(n == 2 && s100 && s300, "elements");
            try {
                m.elements("", R"(["bad"])");
                CHECK(false, "bad filter accepted");
            } catch (const ifcnext::Error& e) {
                CHECK(e.code() == "bad_request", "error code " + e.code());
            }
        }  // model closed here (RAII)
        try {
            ifcnext::Model missing("does/not/exist.ifc");
            CHECK(false, "missing file opened");
        } catch (const ifcnext::Error& e) {
            CHECK(!e.code().empty(), "open error code");
        }
        std::printf("PASS cpp: 69 entities, elements=%d\n", n);

        // writer: a wall with a door and a window, a slab; reread it
        const std::string out = "ifcnext_smoke_writer_cpp.ifc";
        std::string summary;
        {
            ifcnext::Writer w(out, R"({"units":"mm","project":"Smoke"})");
            w.storey("Level 1", 0);
            w.wall({0, 0}, {6000, 0}, 200, 3000,
                   R"({"openings":[{"offset":1000,"width":900,"height":2100},{"offset":3500,"width":1200,"height":1200,"sill":900}]})");
            w.slab(200, R"({"rect":[0,0,6000,4000]})");
            summary = w.finish();
        }
        CHECK(summary.find("\"elements\":4") != std::string::npos && summary.find("\"openings\":2") != std::string::npos,
              "writer summary " + summary);
        {
            ifcnext::Model r(out);
            CHECK(r.count(R"(["IfcDoor","IfcWindow"])") == 2, "writer reread");
        }
        std::remove(out.c_str());
        auto made = ifcnext::create(out, R"([{"op":"storey","name":"L1"},{"op":"slab","rect":[0,0,4,3],"thickness":0.2}])");
        CHECK(made.find("\"elements\":1") != std::string::npos, "create " + made);
        std::remove(out.c_str());
        try {
            ifcnext::create("ifcnext_smoke_bad_cpp.ifc", R"([{"op":"wall","start":[0,0]}])");
            CHECK(false, "bad create accepted");
        } catch (const ifcnext::Error& e) {
            CHECK(e.code() == "bad_request" && std::string(e.what()).find("ops[0] (wall)") != std::string::npos,
                  std::string("bad create ") + e.what());
        }
        std::printf("PASS cpp writer: 4 elements, 2 openings\n");
        return 0;
    } catch (const std::exception& e) {
        std::cerr << "FAIL exception: " << e.what() << "\n";
        return 1;
    }
}
