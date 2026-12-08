// ifcnext for C++17: a header-only RAII wrapper over the frozen C ABI.
//
//   #include "ifcnext.hpp"   // needs crates/ifcnext-ffi/include on the include path
//   ifcnext::Model m("model.ifc");
//   std::string info = m.call(R"({"op":"info"})");          // JSON text
//   for (auto& rec : m.stream(R"({"op":"elements","types":["IfcWall"]})")) ...
//
// The wrapper returns JSON as std::string so it does not impose a JSON library:
// pass it to nlohmann::json, simdjson, boost::json, ... Errors throw ifcnext::Error
// with the ABI error code and message.
#pragma once

#include <cstdint>
#include <cstdio>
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

// A stateless operation, e.g. call_static(R"({"op":"version"})").
inline std::string call_static(const std::string& request) {
    detail::Buf j, b;
    int32_t st = ifcnext_call(nullptr, request.c_str(), nullptr, 0, &j.b, &b.b);
    detail::check(st, j.str());
    return j.str();
}

inline void check_abi() {
    if (ifcnext_abi_version() != IFCNEXT_ABI_VERSION) throw Error("abi", "library ABI version mismatch");
}

}  // namespace ifcnext
