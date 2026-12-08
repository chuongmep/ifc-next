// ifcnext for C++17: a header-only RAII wrapper over the frozen C ABI.
//
//   #include "ifcnext.hpp"   // needs crates/ifcnext-ffi/include on the include path
//   ifcnext::Model m("model.ifc");
//   std::string info = m.call(R"({"op":"info"})");          // JSON text
//   for (auto& rec : m.stream(R"({"op":"elements","types":["IfcWall"]})")) ...
//
//
//   ifcnext::Writer w("flat.ifc", R"({"units":"mm"})");      // create IFC files
//   w.storey("Level 1", 0);
//   w.wall({0, 0}, {6000, 0}, 200, 3000, R"({"openings":[{"offset":1000,"width":900,"height":2100}]})");
//   std::string summary = w.finish();
//
//   ifcnext::Editor e("flat.ifc");                             // edit IFC files
//   e.set_property(slab_id, "Pset_SlabCommon", "IsExternal", "true");
//   e.delete_elements({wall_id});
//   e.save("flat-edited.ifc");
//
// The wrapper returns JSON as std::string so it does not impose a JSON library:
// pass it to nlohmann::json, simdjson, boost::json, ... Errors throw ifcnext::Error
// with the ABI error code and message.
#pragma once

#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#include "ifcnext.h"

namespace ifcnext {

class Error : public std::runtime_error {
public:
    Error(std::string code, std::string message)
        : std::runtime_error(code + ": " + message), code_(std::move(code)), message_(std::move(message)) {}
    const std::string& code() const noexcept { return code_; }
    const std::string& message() const noexcept { return message_; }

private:
    std::string code_, message_;
};

namespace detail {
// Owns one returned buffer.
struct Buf {
    ifcnext_bytes b{nullptr, 0};
    Buf() = default;
    Buf(const Buf&) = delete;
    Buf& operator=(const Buf&) = delete;
    ~Buf() { ifcnext_free(b); }
    std::string str() const { return b.len ? std::string(reinterpret_cast<const char*>(b.ptr), b.len) : std::string(); }
    std::vector<uint8_t> vec() const { return b.len ? std::vector<uint8_t>(b.ptr, b.ptr + b.len) : std::vector<uint8_t>(); }
};

// Value of a top-level-ish JSON string field, enough for {"error":{"code":..,"message":..}}.
inline std::string field(const std::string& js, const std::string& key) {
    auto k = js.find("\"" + key + "\":\"");
    if (k == std::string::npos) return {};
    std::string out;
    for (size_t i = k + key.size() + 4; i < js.size() && js[i] != '"'; i++) {
        if (js[i] == '\\' && i + 1 < js.size()) i++;
        out += js[i];
    }
    return out;
}

inline void check(int32_t st, const std::string& js) {
    if (st < 0) {
        auto code = field(js, "code");
        throw Error(code.empty() ? (st == IFCNEXT_PANIC ? "panic" : "error") : code, field(js, "message"));
    }
}

// Escape a string for embedding in a JSON request.
inline std::string quote(const std::string& s) {
    std::string o = "\"";
    for (char c : s) {
        if (c == '"' || c == '\\') o += '\\';
        if (static_cast<unsigned char>(c) < 0x20) {
            char buf[8];
            std::snprintf(buf, sizeof buf, "\\u%04x", c);
            o += buf;
            continue;
        }
        o += c;
    }
    return o + "\"";
}
}  // namespace detail

namespace detail {
// A number as JSON (shortest round-trip form; integers without a fraction).
inline std::string num(double v) {
    char buf[32];
    std::snprintf(buf, sizeof buf, "%.17g", v);
    std::string s(buf);
    // %.17g may print 0.20000000000000001; prefer the shortest form that round-trips
    for (int p = 1; p < 17; p++) {
        std::snprintf(buf, sizeof buf, "%.*g", p, v);
        if (std::strtod(buf, nullptr) == v) return buf;
    }
    return s;
}
template <size_t N>
inline std::string arr(const std::array<double, N>& a) {
    std::string s = "[";
    for (size_t i = 0; i < N; i++) s += (i ? "," : "") + num(a[i]);
    return s + "]";
}
// `head` is an unclosed JSON object ({"op":"x","a":1); `fields` a JSON object text or "".
inline std::string merge(const std::string& head, const std::string& fields) {
    auto b = fields.find_first_not_of(" \t\r\n");
    if (b == std::string::npos) return head + "}";
    if (fields[b] != '{') throw Error("bad_request", "fields must be a JSON object");
    auto inner = fields.substr(b + 1);
    auto i = inner.find_first_not_of(" \t\r\n");
    if (i == std::string::npos || inner[i] == '}') return head + "}";
    return head + "," + inner;
}
// Integer value of `"key":` (first occurrence), for {"id":28} style replies.
inline int64_t integer(const std::string& js, const std::string& key) {
    auto k = js.find("\"" + key + "\":");
    if (k == std::string::npos) throw Error("internal", "no " + key + " in " + js);
    return std::stoll(js.substr(k + key.size() + 3));
}
}  // namespace detail

inline std::string json_string(const std::string& s) { return detail::quote(s); }

struct Result {
    std::string json;
    std::vector<uint8_t> bin;
};

// A lazy sequence of JSON records; use with range-for.
class Stream {
public:
    explicit Stream(struct ifcnext_stream* s) : s_(s, &ifcnext_stream_close) {}

    // Next record into `out`; false at the end. Throws on error.
    bool next(Result& out) {
        if (!s_) return false;
        detail::Buf j, b;
        int32_t st = ifcnext_next(s_.get(), &j.b, &b.b);
        if (st == IFCNEXT_END) {
            s_.reset();
            return false;
        }
        detail::check(st, j.str());
        out.json = j.str();
        out.bin = b.vec();
        return true;
    }

    class iterator {
    public:
        iterator() = default;
        explicit iterator(Stream* s) : s_(s) { ++*this; }
        const std::string& operator*() const { return cur_.json; }
        const Result& record() const { return cur_; }
        iterator& operator++() {
            if (!s_->next(cur_)) s_ = nullptr;
            return *this;
        }
        bool operator!=(const iterator& o) const { return s_ != o.s_; }

    private:
        Stream* s_ = nullptr;
        Result cur_;
    };
    iterator begin() { return iterator(this); }
    iterator end() { return iterator(); }

private:
    std::unique_ptr<struct ifcnext_stream, void (*)(struct ifcnext_stream*)> s_;
};

// Any ABI object (a model, a writer, ...). Move-only; closed on destruction.
class Handle {
public:
    explicit Handle(const std::string& request) : h_(nullptr, &ifcnext_close) {
        ifcnext_handle* h = nullptr;
        detail::Buf j;
        int32_t st = ifcnext_new(request.c_str(), &h, &j.b);
        detail::check(st, j.str());
        h_.reset(h);
        description_ = j.str();
    }

    // Run one operation; JSON plus the binary side buffer.
    Result call_raw(const std::string& request, const uint8_t* in = nullptr, size_t in_len = 0) const {
        detail::Buf j, b;
        int32_t st = ifcnext_call(h_.get(), request.c_str(), in, in_len, &j.b, &b.b);
        detail::check(st, j.str());
        return {j.str(), b.vec()};
    }
    std::string call(const std::string& request) const { return call_raw(request).json; }

    Stream stream(const std::string& request, const uint8_t* in = nullptr, size_t in_len = 0) const {
        struct ifcnext_stream* s = nullptr;
        detail::Buf j;
        int32_t st = ifcnext_stream(h_.get(), request.c_str(), in, in_len, &s, &j.b);
        detail::check(st, j.str());
        return Stream(s);
    }

    const std::string& description() const { return description_; }
    void close() { h_.reset(); }

private:
    std::unique_ptr<ifcnext_handle, void (*)(ifcnext_handle*)> h_;
    std::string description_;
};

// A read-only IFC model.
class Model : public Handle {
public:
    explicit Model(const std::string& path) : Handle("{\"op\":\"open\",\"path\":" + detail::quote(path) + "}") {}

    std::string info() const { return call(R"({"op":"info"})"); }

    // types: a JSON array text such as R"(["IfcWall"])"; "" for all.
    int64_t count(const std::string& types_json = "", const std::string& where_json = "") const {
        std::string r = "{\"op\":\"count\"";
        if (!types_json.empty()) r += ",\"types\":" + types_json;
        if (!where_json.empty()) r += ",\"where\":" + where_json;
        auto js = call(r + "}");
        return std::stoll(js.substr(js.find(':') + 1));
    }

    std::string get(const std::vector<uint64_t>& ids) const {
        std::string r = R"({"op":"get","ids":[)";
        for (size_t i = 0; i < ids.size(); i++) r += (i ? "," : "") + std::to_string(ids[i]);
        return call(r + "]}");
    }

    // Each argument is a JSON array text or "" (omitted).
    Stream elements(const std::string& types_json = "", const std::string& where_json = "",
                    const std::string& select_json = "") const {
        std::string r = "{\"op\":\"elements\"";
        if (!types_json.empty()) r += ",\"types\":" + types_json;
        if (!where_json.empty()) r += ",\"where\":" + where_json;
        if (!select_json.empty()) r += ",\"select\":" + select_json;
        return stream(r + "}");
    }
};

// The building operations shared by Writer and Editor. `fields` are extra
// request fields as JSON object text (name, material, type, color, psets,
// quantities, key, openings, ...), see docs/ABI.md (Writer). Lengths are in
// `units`; heights (base, elevation, sill, z of beam/box) are relative to the
// storey; building operations use the last storey unless "storey" names another.
class Building : public Handle {
public:
    // Any writer operation: {"op":op, ...fields}; returns the JSON reply.
    std::string op(const std::string& name, const std::string& fields = "{}") const {
        return call(detail::merge("{\"op\":" + detail::quote(name), fields));
    }

    int64_t storey(const std::string& name, double elevation = 0, const std::string& fields = "{}") const {
        return detail::integer(call(detail::merge("{\"op\":\"storey\",\"name\":" + detail::quote(name) + ",\"elevation\":" + detail::num(elevation), fields)), "id");
    }
    int64_t material(const std::string& name, const std::string& color = "", const std::string& fields = "{}") const {
        std::string h = "{\"op\":\"material\",\"name\":" + detail::quote(name);
        if (!color.empty()) h += ",\"color\":" + detail::quote(color);
        return detail::integer(call(detail::merge(h, fields)), "id");
    }
    int64_t type(const std::string& ifc_class, const std::string& name, const std::string& fields = "{}") const {
        return detail::integer(call(detail::merge("{\"op\":\"type\",\"class\":" + detail::quote(ifc_class) + ",\"name\":" + detail::quote(name), fields)), "id");
    }
    // A triangle mesh as binary input (f64 positions, u32 indices); returns the geometry item.
    int64_t mesh(const std::vector<double>& positions, const std::vector<uint32_t>& indices, const std::string& fields = "{}") const {
        std::vector<uint8_t> bin(positions.size() * 8 + indices.size() * 4);
        for (size_t i = 0; i < positions.size(); i++) le(&bin[i * 8], positions[i]);
        for (size_t i = 0; i < indices.size(); i++) le32(&bin[positions.size() * 8 + i * 4], indices[i]);
        auto r = call_raw(detail::merge("{\"op\":\"mesh\",\"vertices\":" + std::to_string(positions.size() / 3) + ",\"triangles\":" + std::to_string(indices.size() / 3), fields), bin.data(), bin.size());
        return detail::integer(r.json, "item");
    }
    // profile: JSON text such as R"({"type":"rectangle","x":1,"y":0.2})"; fields: position, direction, color.
    int64_t extrusion(const std::string& profile, double depth, const std::string& fields = "{}") const {
        return detail::integer(call(detail::merge("{\"op\":\"extrusion\",\"profile\":" + profile + ",\"depth\":" + detail::num(depth), fields)), "item");
    }
    // Any element in world coordinates (items, extrusions, placement, openings, ...): {"id","guid",...}.
    std::string element(const std::string& ifc_class, const std::string& fields = "{}") const {
        return call(detail::merge("{\"op\":\"element\",\"class\":" + detail::quote(ifc_class), fields));
    }
    // Cut an opening into `host`; "fill" is an element id or an element request.
    std::string opening(int64_t host, const std::string& fields) const {
        return call(detail::merge("{\"op\":\"opening\",\"host\":" + std::to_string(host), fields));
    }
    // fields: {"properties":{...}} or {"quantities":{...}}
    std::string pset(int64_t element, const std::string& name, const std::string& fields) const {
        return call(detail::merge("{\"op\":\"pset\",\"element\":" + std::to_string(element) + ",\"name\":" + detail::quote(name), fields));
    }
    // fields: openings [{offset,width,height,sill?,kind?,name?,fill?}], external, base, material, ...
    std::string wall(std::array<double, 2> start, std::array<double, 2> end, double thickness, double height, const std::string& fields = "{}") const {
        return call(detail::merge("{\"op\":\"wall\",\"start\":" + detail::arr(start) + ",\"end\":" + detail::arr(end) + ",\"thickness\":" + detail::num(thickness) + ",\"height\":" + detail::num(height), fields));
    }
    // fields: rect [x0,y0,x1,y1] or outline [[x,y],...], elevation (top), holes, class (IfcRoof, ...)
    std::string slab(double thickness, const std::string& fields) const {
        return call(detail::merge("{\"op\":\"slab\",\"thickness\":" + detail::num(thickness), fields));
    }
    std::string space(double height, const std::string& fields) const {
        return call(detail::merge("{\"op\":\"space\",\"height\":" + detail::num(height), fields));
    }
    // fields: width / depth, or diameter; rotation (degrees); base
    std::string column(std::array<double, 2> at, double height, const std::string& fields) const {
        return call(detail::merge("{\"op\":\"column\",\"at\":" + detail::arr(at) + ",\"height\":" + detail::num(height), fields));
    }
    std::string beam(std::array<double, 3> start, std::array<double, 3> end, double width, double height, const std::string& fields = "{}") const {
        return call(detail::merge("{\"op\":\"beam\",\"start\":" + detail::arr(start) + ",\"end\":" + detail::arr(end) + ",\"width\":" + detail::num(width) + ",\"height\":" + detail::num(height), fields));
    }
    std::string box(const std::string& ifc_class, std::array<double, 3> min, std::array<double, 3> max, const std::string& fields = "{}") const {
        return call(detail::merge("{\"op\":\"box\",\"class\":" + detail::quote(ifc_class) + ",\"min\":" + detail::arr(min) + ",\"max\":" + detail::arr(max), fields));
    }

protected:
    explicit Building(const std::string& request) : Handle(request) {}

private:
    static void le(uint8_t* p, double v) {
        uint64_t u;
        std::memcpy(&u, &v, 8);
        for (int i = 0; i < 8; i++) p[i] = static_cast<uint8_t>(u >> (8 * i));
    }
    static void le32(uint8_t* p, uint32_t v) {
        for (int i = 0; i < 4; i++) p[i] = static_cast<uint8_t>(v >> (8 * i));
    }
};

// Creates an IFC file. Every method writes at once; finish() (or the
// destructor) completes the file.
class Writer : public Building {
public:
    // options: JSON object text, e.g. R"({"schema":"IFC4","units":"mm","project":"Flat"})".
    explicit Writer(const std::string& path, const std::string& options = "{}")
        : Building(detail::merge("{\"op\":\"writer.new\",\"path\":" + detail::quote(path), options)) {}
    Writer(Writer&& o) noexcept : Building(std::move(o)), finished_(o.finished_), summary_(std::move(o.summary_)) { o.finished_ = true; }
    Writer& operator=(Writer&&) = delete;
    ~Writer() {
        if (!finished_) {
            try { finish(); } catch (...) {}  // closing still completes the file
        }
    }

    // Complete the file; returns the summary JSON (counts and warnings).
    std::string finish() {
        if (!finished_) {
            summary_ = call(R"({"op":"finish"})");
            finished_ = true;
        }
        return summary_;
    }

private:
    bool finished_ = false;
    std::string summary_;
};

// Edits an existing IFC file: change attributes, properties and quantities,
// delete elements, add new ones with the building operations (storey-local
// coordinates, in the file's units). Nothing is written until save(); with no
// path, save() replaces the file in place (atomically). Elements are entity
// ids; the string overloads take a GlobalId. Values are JSON text
// (R"("Floor")", "true", "3.5", "null" to clear).
class Editor : public Building {
public:
    explicit Editor(const std::string& path) : Building("{\"op\":\"editor.open\",\"path\":" + detail::quote(path) + "}") {}

    std::string set_attribute(int64_t id, const std::string& attribute, const std::string& value_json) const {
        return call("{\"op\":\"set_attribute\",\"id\":" + std::to_string(id) + ",\"attribute\":" + detail::quote(attribute) + ",\"value\":" + value_json + "}");
    }
    // attributes: JSON object text, e.g. R"({"Name":"W1","Description":null})".
    std::string set_attributes(int64_t id, const std::string& attributes_json) const {
        return call("{\"op\":\"set_attribute\",\"id\":" + std::to_string(id) + ",\"attributes\":" + attributes_json + "}");
    }
    std::string set_property(int64_t element, const std::string& pset, const std::string& name, const std::string& value_json) const {
        return set_property(std::to_string(element), pset, name, value_json, 0);
    }
    std::string set_property(const std::string& global_id, const std::string& pset, const std::string& name, const std::string& value_json) const {
        return set_property(detail::quote(global_id), pset, name, value_json, 0);
    }
    // properties: JSON object text, e.g. R"({"IsExternal":true,"FireRating":"EI60"})".
    std::string set_properties(int64_t element, const std::string& pset, const std::string& properties_json) const {
        return call("{\"op\":\"set_property\",\"element\":" + std::to_string(element) + ",\"pset\":" + detail::quote(pset) + ",\"properties\":" + properties_json + "}");
    }
    // kind: "" (inferred from the name), "length", "area", "volume", "count", "weight" or "time".
    std::string set_quantity(int64_t element, const std::string& qto, const std::string& name, double value, const std::string& kind = "") const {
        std::string r = "{\"op\":\"set_quantity\",\"element\":" + std::to_string(element) + ",\"qto\":" + detail::quote(qto) + ",\"name\":" + detail::quote(name) + ",\"value\":" + detail::num(value);
        if (!kind.empty()) r += ",\"kind\":" + detail::quote(kind);
        return call(r + "}");
    }
    // quantities: JSON object text: {"NetArea":12.5} or {"Count":{"type":"count","value":3}}.
    std::string set_quantities(int64_t element, const std::string& qto, const std::string& quantities_json) const {
        return call("{\"op\":\"set_quantity\",\"element\":" + std::to_string(element) + ",\"qto\":" + detail::quote(qto) + ",\"quantities\":" + quantities_json + "}");
    }
    // Deletes the elements with what only they use (openings, fillings,
    // placements, geometry, relationships); returns {"deleted":[ids...]}.
    std::string delete_elements(const std::vector<int64_t>& ids) const {
        return call("{\"op\":\"delete_element\",\"ids\":" + id_list(ids) + "}");
    }
    // The current (edited) records; deleted ids are null.
    std::string get(const std::vector<int64_t>& ids) const {
        return call("{\"op\":\"get\",\"ids\":" + id_list(ids) + "}");
    }
    std::string status() const { return call(R"({"op":"status"})"); }
    // Write the edits: to `path` ("" = the opened file, atomically) unless it
    // exists and overwrite is false (error "exists").
    std::string save(const std::string& path = "", bool overwrite = false) const {
        std::string r = "{\"op\":\"save\"";
        if (!path.empty()) r += ",\"path\":" + detail::quote(path);
        if (overwrite) r += ",\"overwrite\":true";
        return call(r + "}");
    }

private:
    std::string set_property(const std::string& element_json, const std::string& pset, const std::string& name, const std::string& value_json, int) const {
        return call("{\"op\":\"set_property\",\"element\":" + element_json + ",\"pset\":" + detail::quote(pset) + ",\"name\":" + detail::quote(name) + ",\"value\":" + value_json + "}");
    }
    static std::string id_list(const std::vector<int64_t>& ids) {
        std::string r = "[";
        for (size_t i = 0; i < ids.size(); i++) r += (i ? "," : "") + std::to_string(ids[i]);
        return r + "]";
    }
};

// A stateless operation, e.g. call_static(R"({"op":"version"})").
inline std::string call_static(const std::string& request) {
    detail::Buf j, b;
    int32_t st = ifcnext_call(nullptr, request.c_str(), nullptr, 0, &j.b, &b.b);
    detail::check(st, j.str());
    return j.str();
}

// Write a whole IFC file in one call. ops: a JSON array text of operations;
// options: JSON object text (schema, units, project, ...). Returns
// {"summary","results","path"}; the file appears only if every op succeeded.
inline std::string create(const std::string& path, const std::string& ops, const std::string& options = "{}") {
    return call_static(detail::merge("{\"op\":\"create\",\"path\":" + detail::quote(path) + ",\"ops\":" + ops, options));
}

// Edit an IFC file in one call: ops (a JSON array text of editor operations)
// run in order and are saved to `output` ("" = in place) only if every op
// succeeded. Returns {"path","saved","results"}.
inline std::string edit(const std::string& path, const std::string& ops, const std::string& output = "", bool overwrite = false) {
    std::string r = "{\"op\":\"edit\",\"path\":" + detail::quote(path) + ",\"ops\":" + ops;
    if (!output.empty()) r += ",\"output\":" + detail::quote(output);
    if (overwrite) r += ",\"overwrite\":true";
    return call_static(r + "}");
}

inline void check_abi() {
    if (ifcnext_abi_version() != IFCNEXT_ABI_VERSION) throw Error("abi", "library ABI version mismatch");
}

}  // namespace ifcnext
