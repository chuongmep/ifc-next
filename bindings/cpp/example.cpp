// ifcnext from C++17: the example used in the docs (ifcnext.org/docs/sdk-cpp.html).
//
// Build (MSVC): cl /EHsc /std:c++17 /I <repo>\crates\ifcnext-ffi\include /I <repo>\bindings\cpp example.cpp <repo>\target\release\ifcnext.dll.lib
// Build (gcc):  c++ -std=c++17 -I <repo>/crates/ifcnext-ffi/include -I <repo>/bindings/cpp example.cpp -L <repo>/target/release -lifcnext
// Run:          example <model.ifc>
//
// Results are JSON text (std::string): parse them with nlohmann::json, simdjson, boost::json, ...
#include <iostream>

#include "ifcnext.hpp"

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    try {
        ifcnext::Model m(argv[1]);  // closed automatically (RAII)

        // typed helper: arguments are JSON array text
        std::cout << "walls: " << m.count(R"(["IfcWall"])") << "\n";

        // a stream of JSON records, usable with range-for
        for (const std::string& rec : m.elements(R"(["IfcWall","IfcSlab"])", "", R"(["id","name","storey"])"))
            std::cout << rec << "\n";

        // any operation by name
        std::cout << m.call(R"({"op":"group","types":["IfcWall","IfcSlab"],"by":["storey"]})") << "\n";

        // errors throw ifcnext::Error with a machine-readable code
        try {
            m.elements("", R"(["bad filter"])");
        } catch (const ifcnext::Error& e) {
            std::cout << "error: " << e.code() << "\n";
        }
    } catch (const ifcnext::Error& e) {
        std::cerr << e.what() << "\n";
        return 1;
    }
    return 0;
}
