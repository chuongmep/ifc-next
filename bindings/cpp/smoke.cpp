// Build (MSVC): cl /nologo /EHsc /std:c++17 /I ..\..\crates\ifcnext-ffi\include smoke.cpp ifcnext.dll.lib
#include <algorithm>
#include <array>
#include <cstdio>
#include <fstream>
#include <iterator>
#include <iostream>
#include <stdexcept>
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
            // typed replies
            CHECK(info.schema() == "IFC4" && info.entities() == 69 && info["schema"].as_string() == "IFC4", "typed info " + info);
            auto ent = m.get_entity(100);
            CHECK(ent && ent->id() == 100 && !ent->type().empty(), "get_entity");
            CHECK(!m.get_entity(999999), "get_entity missing");
            auto roots = m.tree();
            CHECK(roots.size() == 1 && roots[0].type() == "IFCPROJECT", "tree roots");
            auto storey = roots[0].children()[0].children()[0].children()[0];
            CHECK(storey.name() == "Level 1" && storey.children().size() == 2 && storey.children()[0].id() == 100
                      && storey.children()[1].type() == "IFCSLAB" && storey.children()[0].guid().size() == 22,
                  "tree storey " + storey);
            auto units = m.units();
            CHECK(!units.project()["LENGTHUNIT"].empty() && units.fields().empty(), "units " + units);
            auto groups = m.group({"storey"}, {"IfcWall", "IfcSlab"});
            CHECK(groups.by().size() == 1 && groups.rows().size() == 1 && groups.rows()[0].count() == 2, "group " + groups);
            auto cr = m.clash(R"([{"kind":"hard"}])");
            CHECK((cr.units() == "m" && cr.models() == std::vector<std::string>{"wall_opening"} && cr.elements() == 2 &&
                      cr.tests().size() == 1 && cr.tests()[0].count() == 0),
                  "clash " + cr);
            std::string f = ifcnext::detail::quote(argv[1]);
            auto pair = ifcnext::clash("[{\"path\":" + f + ",\"name\":\"a\"},{\"path\":" + f + ",\"name\":\"b\"}]",
                                       R"([{"kind":"duplicate"}])");
            CHECK((pair.models() == std::vector<std::string>{"a", "b"} && pair.elements() == 4 && pair.tests().size() == 1 &&
                      pair.tests()[0].count() == 2 && !pair.tests()[0].clashes().empty()),
                  "static clash " + pair);
            auto c = pair.tests()[0].clashes()[0];
            CHECK(c.a().model() == "a" && c.b().model() == "b" && c.a().guid() == "0aS3BCk291UvhgP2a6eflL" &&
                      c.key() == "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" && c.distance() == 0,
                  "static clash pair " + c);
            int typed_n = 0;
            for (const ifcnext::ElementRecord& rec : m.elements(R"(["IfcWall"])", "", R"(["id","name"])")) {
                CHECK(rec.id() == 100 && rec.name() && rec.name()->find("Wall") == 0, "typed element " + rec);
                typed_n++;
            }
            CHECK(typed_n == 1, "typed elements");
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
        {
            // open from bytes, an istream and pushed pieces
            std::ifstream f(argv[1], std::ios::binary);
            std::vector<uint8_t> data((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
            std::ifstream in(argv[1], std::ios::binary);
            ifcnext::ModelLoader loader(-1, "mem://pieces.ifc");
            for (size_t i = 0; i < data.size(); i += 7) loader.append(data.data() + i, std::min<size_t>(7, data.size() - i));
            std::vector<ifcnext::Model> opened;
            opened.push_back(ifcnext::Model::open_bytes(data, "mem://model.ifc"));
            opened.push_back(ifcnext::Model::open_stream(in, static_cast<int64_t>(data.size())));
            opened.push_back(loader.finish());
            for (const auto& s : opened) {
                CHECK(s.count(R"(["IfcWall"])") == 1, "stream count IfcWall");
                CHECK(s.get_entity(100)->args()[size_t{2}].as_string() == "Wall 'A'", "stream get 100");
            }
            CHECK(opened[0].description().find("mem://model.ifc") != std::string::npos, "name " + opened[0].description());
            try {
                ifcnext::Model::open_bytes("not an ifc", 10);
                CHECK(false, "garbage opened");
            } catch (const ifcnext::Error& e) {
                CHECK(e.code() == "ifc", "garbage code " + e.code());
            }
            try {
                loader.append("x", 1);
                CHECK(false, "finished loader accepted a piece");
            } catch (const ifcnext::Error& e) {
                CHECK(e.code() == "closed", "loader code " + e.code());
            }
            std::printf("PASS cpp bytes: %zu ways\n", opened.size());
        }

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
        CHECK(made.summary().elements() == 1, "typed create " + made);
        std::remove(out.c_str());
        try {
            ifcnext::create("ifcnext_smoke_bad_cpp.ifc", R"([{"op":"wall","start":[0,0]}])");
            CHECK(false, "bad create accepted");
        } catch (const ifcnext::Error& e) {
            CHECK(e.code() == "bad_request" && std::string(e.what()).find("ops[0] (wall)") != std::string::npos,
                  std::string("bad create ") + e.what());
        }
        {
            // the same file with typed options
            ifcnext::WriterOptions wopts;
            wopts.project = "Smoke";
            ifcnext::WallOpening door;
            door.offset = 1000;
            door.width = 900;
            door.height = 2100;
            ifcnext::WallOpening window;
            window.offset = 3500;
            window.width = 1200;
            window.height = 1200;
            window.sill = 900.0;
            ifcnext::WallOptions wall;
            wall.name = "W1";
            wall.openings = std::vector<ifcnext::WallOpening>{door, window};
            ifcnext::SlabOptions slab;
            slab.rect = std::array<double, 4>{0, 0, 6000, 4000};
            ifcnext::WriteSummary typed;
            {
                ifcnext::Writer w(out, wopts, "", "mm");
                w.storey("Level 1", 0);
                ifcnext::ElementResult wr = w.wall({0, 0}, {6000, 0}, 200, 3000, wall);
                CHECK(wr.id() > 0 && wr.guid() && wr.openings().size() == 2 && wr.openings()[0].fill(), "typed wall " + wr);
                CHECK(w.slab(200, slab).id() > 0, "typed slab");
                typed = w.finish();
            }
            CHECK(typed.elements() == 4 && typed.openings() == 2, "typed summary " + typed);
            std::remove(out.c_str());
        }
        CHECK(ifcnext::version().abi() == 1, "typed version");
        std::printf("PASS cpp writer: 4 elements, 2 openings\n");

        // editor: write -> edit (property, rename, delete, add wall) -> save elsewhere -> reopen
        const std::string src = "ifcnext_smoke_edit_cpp.ifc", dst = "ifcnext_smoke_edited_cpp.ifc";
        std::remove(src.c_str());
        std::remove(dst.c_str());
        int64_t wall_id, slab_id;
        {
            ifcnext::Writer w(src);
            w.storey("L1");
            wall_id = ifcnext::detail::integer(w.wall({0, 0}, {5, 0}, 0.2, 3, R"({"name":"W1","openings":[{"offset":1,"width":0.9,"height":2.1}]})"), "id");
            slab_id = ifcnext::detail::integer(w.slab(0.2, R"({"name":"S1","rect":[0,0,5,4]})"), "id");
        }
        {
            ifcnext::Editor e(src);
            CHECK(e.description().find("\"kind\":\"editor\"") != std::string::npos, "editor kind " + e.description());
            auto ps = e.set_property(slab_id, "Pset_SlabCommon", "IsExternal", "true");
            CHECK(ps.element() == slab_id && ps.set_id() > 0, "typed set_property " + ps);
            e.set_attribute(slab_id, "Name", R"("Floor")");
            auto del = e.delete_elements({wall_id});
            CHECK(del.find("\"deleted\"") != std::string::npos, "delete " + del);
            CHECK(!del.deleted().empty() && e.status().deleted() > 0, "typed delete " + del);
            CHECK(!e.get_entity(wall_id) && e.get_entity(slab_id), "typed get_entity");
            e.wall({0, 4}, {5, 4}, 0.2, 3, R"({"storey":"L1","name":"W2"})");
            CHECK(e.get({wall_id}).find("null") != std::string::npos, "deleted get");
            e.save(dst);
            try {
                e.save(dst);
                CHECK(false, "save over an existing file accepted");
            } catch (const ifcnext::Error& err) {
                CHECK(err.code() == "exists", "save exists " + err.code());
            }
        }
        {
            ifcnext::Model r(dst);
            CHECK(r.count(R"(["IfcDoor","IfcOpeningElement"])") == 0, "edited: door gone");
            CHECK(r.count(R"(["IfcSlab"])", R"(["name=Floor","Pset_SlabCommon.IsExternal=true"])") == 1, "edited: slab");
            CHECK(r.count(R"(["IfcWall"])", R"(["name=W2"])") == 1, "edited: new wall");
        }
        auto edited = ifcnext::edit(dst, R"([{"op":"set_attribute","id":)" + std::to_string(slab_id) + R"(,"attribute":"Name","value":"Deck"}])");
        CHECK(edited.find("\"saved\"") != std::string::npos, "static edit " + edited);
        CHECK(!edited.path().empty() && edited.saved().entities() > 0, "typed edit " + edited);
        {
            ifcnext::Model r(dst);
            CHECK(r.count(R"(["IfcSlab"])", R"(["name=Deck"])") == 1, "static edit reread");
        }
        std::remove(src.c_str());
        std::remove(dst.c_str());
        std::printf("PASS cpp editor: edit round trip ok\n");

        // a closed or moved-from handle throws "closed" (it must not send NULL: a stateless op)
        {
            ifcnext::Model m(argv[1]);
            ifcnext::Model moved(std::move(m));
            m.close();
            try {
                m.call(R"({"op":"info"})");
                CHECK(false, "closed handle ran an operation");
            } catch (const ifcnext::Error& e) {
                CHECK(e.code() == "closed", "closed code " + e.code());
            }
            try {
                m.stream(R"({"op":"elements"})");
                CHECK(false, "closed handle streamed");
            } catch (const ifcnext::Error& e) {
                CHECK(e.code() == "closed", "closed stream code " + e.code());
            }
        }
        // an exception unwinding a writer's scope publishes no file; abort() neither
        const std::string partial = "ifcnext_smoke_partial_cpp.ifc";
        std::remove(partial.c_str());
        try {
            ifcnext::Writer w(partial);
            w.storey("L1");
            throw std::runtime_error("caller failed mid-export");
        } catch (const std::runtime_error&) {
        }
        CHECK(!std::ifstream(partial).good(), "unwinding writer published a file");
        {
            ifcnext::Writer w(partial);
            w.storey("L1");
            w.abort();
            try {
                w.storey("L2");
                CHECK(false, "aborted writer accepted an operation");
            } catch (const ifcnext::Error& e) {
                CHECK(e.code() == "closed", "aborted code " + e.code());
            }
        }
        CHECK(!std::ifstream(partial).good(), "aborted writer published a file");
        {
            ifcnext::Writer w(partial);  // normal scope exit still finishes the file
            w.storey("L1");
        }
        CHECK(std::ifstream(partial).good(), "normal scope exit finishes the file");
        std::remove(partial.c_str());
        // error messages decode JSON escapes
        CHECK(ifcnext::detail::field("{\"message\":\"a\\nb \\\"q\\\" \\\\ \\u00e9 \\ud83d\\ude00\"}", "message") ==
                  "a\nb \"q\" \\ \xc3\xa9 \xf0\x9f\x98\x80",
              "field unescape");
        std::printf("PASS cpp lifetime: closed handles, unwinding writers, escapes\n");

        // logging and the diagnostics report
        CHECK((ifcnext::version().static_ops() == std::vector<std::string>{"version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"}), "static ops");
        ifcnext::DiagnosticsReport d = ifcnext::diagnostics();
        CHECK(d.abi() == 1 && !d.version().empty() && d["recent"].is_array() && d.host() == "c-abi" && d.target().pointer_width() >= 32,
              "diagnostics " + d);
        CHECK(ifcnext::diagnostics(1).recent().size() <= 1, "diagnostics recent");
        ifcnext::LogConfig before = ifcnext::set_log();
        ifcnext::LogConfig c = ifcnext::set_log("debug");
        CHECK(c.level() == "debug" && c.capacity() == 500 && c.file() == before.file(), "set_log " + c);
        ifcnext::version();
        bool seen = false;
        for (const ifcnext::LogRecord& r : ifcnext::log_records(c.seq())) {
            CHECK(r.seq() > c.seq(), "log_records seq " + r);
            seen = seen || r.op() == std::optional<std::string>("version");
        }
        CHECK(seen, "log_records: no version record");
        CHECK(!ifcnext::stop_log_file().file(), "stop_log_file");
        ifcnext::set_log(before.level(), before.file(), before.to_stderr());
        CHECK(ifcnext::set_log().level() == before.level(), "set_log restored");
        try {
            ifcnext::set_log("loud");
            CHECK(false, "bad level accepted");
        } catch (const ifcnext::Error& e) {
            CHECK(e.code() == "bad_request", "set_log error code " + e.code());
        }
        std::printf("PASS cpp logging: diagnostics abi=%d\n", d.abi());
        return 0;
    } catch (const std::exception& e) {
        std::cerr << "FAIL exception: " << e.what() << "\n";
        return 1;
    }
}
