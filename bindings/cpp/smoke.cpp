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
        return 0;
    } catch (const std::exception& e) {
        std::cerr << "FAIL exception: " << e.what() << "\n";
        return 1;
    }
}
