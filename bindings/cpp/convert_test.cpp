// Conversion tests for the C++ SDK on crates/ifcnext-core/tests/data/wall_opening.ifc.
// Build (MSVC): cl /nologo /EHsc /std:c++17 /I ..\..\crates\ifcnext-ffi\include convert_test.cpp ifcnext.dll.lib
// Run: convert_test [fixture]   (argv[1], else IFCNEXT_FIXTURE, else the repo path from the working dir)
// The outputs are written to the working directory (convert_test_cpp.*) and removed first.
#ifdef _MSC_VER
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <cstdio>
#include <cstdlib>
#include <fstream>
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

static std::string head(const std::string& f, size_t n) {
    std::ifstream in(f, std::ios::binary);
    std::string s(n, '\0');
    in.read(&s[0], static_cast<std::streamsize>(n));
    s.resize(static_cast<size_t>(in.gcount()));
    return s;
}

static std::string code_of(const std::function<void()>& f) {
    try {
        f();
    } catch (const ifcnext::Error& e) {
        return e.code();
    }
    return "";
}

int main(int argc, char** argv) {
    const char* env = std::getenv("IFCNEXT_FIXTURE");
    std::string fixture = argc > 1 ? argv[1] : env ? env : "../../crates/ifcnext-core/tests/data/wall_opening.ifc";
    for (const char* f : {"convert_test_cpp.csv", "convert_test_cpp.sqlite", "convert_test_cpp.glb", "convert_test_cpp.xer"}) std::remove(f);
    ifcnext::check_abi();
    ifcnext::Model m(fixture);

    // a file, the format from the extension
    ifcnext::ConvertReport r = m.convert("convert_test_cpp.csv");
    CHECK(r.format() == "csv", "format");
    CHECK(r.tables().size() == 1 && r.tables()[0].name() == "elements" && r.tables()[0].rows() == 7, "elements table");
    CHECK(r.files().size() == 1, "one file");
    CHECK(head("convert_test_cpp.csv", 8) == "id,type,", "CSV header");

    // bytes
    ifcnext::ConvertedBytes b = m.convert_bytes("csv", R"({"types":["IfcWall"],"select":["id","name","Pset_WallCommon.FireRating"]})");
    CHECK(std::string(b.data.begin(), b.data.end()) == "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", "CSV bytes");
    CHECK(b.report.files().empty() && b.report.bytes() == static_cast<int64_t>(b.data.size()), "bytes report");
    ifcnext::ConvertedBytes glb = m.convert_bytes("glb");
    CHECK(std::string(glb.data.begin(), glb.data.begin() + 4) == "glTF", "GLB magic");
    CHECK(glb.report.geometry() && glb.report.geometry()->products() == 2, "GLB products");
    CHECK(code_of([&] { m.convert_bytes("obj"); }) == "bad_request", "obj has no bytes");
    // the arguments win over options of the same name
    ifcnext::ConvertedBytes fixed = m.convert_bytes("csv", R"({"format":"tsv","output":"convert_test_cpp_no.csv"})");
    CHECK(fixed.report.format() == "csv" && !fixed.data.empty() && fixed.report.files().empty(), "format and output from the arguments");
    CHECK(!std::ifstream("convert_test_cpp_no.csv").good(), "no file written by convert_bytes");

    // static, tables, overwrite
    r = ifcnext::convert(fixture, "convert_test_cpp.sqlite");
    std::vector<std::string> names;
    for (const auto& t : r.tables()) names.push_back(t.name());
    CHECK((names == std::vector<std::string>{"elements", "properties", "tree", "model"}), "four tables");
    CHECK(head("convert_test_cpp.sqlite", 16) == std::string("SQLite format 3\0", 16), "SQLite file");
    CHECK(code_of([&] { ifcnext::convert(fixture, "convert_test_cpp.sqlite"); }) == "exists", "existing file kept");
    r = ifcnext::convert(fixture, "convert_test_cpp.sqlite", R"({"overwrite":true,"tables":["elements"],"wide":true})");
    CHECK(r.tables().size() == 1 && r.tables()[0].columns() > 12, "wide elements");

    // geometry and schedule
    r = m.convert("convert_test_cpp.glb", R"({"center":true})");
    CHECK(r.geometry() && r.geometry()->products() == 2 && r.geometry()->failed() == 0, "GLB report");
    CHECK(code_of([&] { m.convert("convert_test_cpp.xer"); }) == "bad_request", "no tasks, no XER");
    CHECK(!std::ifstream("convert_test_cpp.xer").good(), "a failed conversion leaves nothing");
    r = m.convert("convert_test_cpp.xer", R"({"activities":"elements"})");
    CHECK(r.tables().size() == 5 && r.tables()[3].name() == "TASK", "XER tables");

    // formats
    bool parquet = false, obj_bytes = true;
    for (const auto& f : ifcnext::convert_formats()) {
        if (f.name() == "parquet") parquet = true;
        if (f.name() == "obj") obj_bytes = f.in_memory();
    }
    CHECK(parquet && !obj_bytes, "formats");

    m.close();
    for (const char* f : {"convert_test_cpp.csv", "convert_test_cpp.sqlite", "convert_test_cpp.glb", "convert_test_cpp.xer"}) std::remove(f);
    std::cout << "convert tests: ok\n";
    return 0;
}
