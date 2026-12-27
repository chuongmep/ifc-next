/// @file ifcnext.hpp
/// ifcnext for C++17: a header-only RAII wrapper over the frozen C ABI, with typed replies and options.
///
/// @code
///   #include "ifcnext.hpp"   // needs crates/ifcnext-ffi/include on the include path
///   ifcnext::Model m("model.ifc");
///   ifcnext::ModelInfo info = m.info();                       // typed reply; still the JSON text too
///   std::cout << info.schema() << ": " << m.count(R"(["IfcWall"])") << " walls\n";
///   for (const ifcnext::ElementRecord& door : m.elements(R"(["IfcDoor"])", "", R"(["guid","name","storey"])"))
///       std::cout << door.guid().value_or("") << " " << door.name().value_or("") << "\n";
///   auto groups = m.group({"storey"}, {"IfcWall", "IfcSlab"});  // GroupResult: rows of keys, count, sums
///   auto hits = m.clash(R"([{"kind":"hard"}])");              // ClashReport: tests()[i].clashes()
///   auto both = ifcnext::clash(R"(["arch.ifc",{"path":"mep.ifc","name":"mep"}])",
///                              R"([{"kind":"clearance","tolerance":0.05}])");  // several files together
///   m.convert("model.xlsx");                                   // tables, a schedule or 3D: ConvertReport
///   m.convert("walls.parquet", R"({"types":["IfcWall*"]})");
///   auto check = m.validate(R"(["IfcDoor: exists([Tag])"])");  // ValidationReport: ok(), rules()[i].failures()
///
///   ifcnext::Writer w("flat.ifc", R"({"units":"mm"})");      // create IFC files
///   w.storey("Level 1", 0);
///   ifcnext::WallOptions wall;                                 // typed options (all fields optional)
///   wall.external = true;
///   wall.openings = {{1000, 900, 2100}};                       // offset, width, height
///   ifcnext::ElementResult r = w.wall({0, 0}, {6000, 0}, 200, 3000, wall);
///   ifcnext::WriteSummary summary = w.finish();
///
///   ifcnext::Editor e("flat.ifc");                             // edit IFC files
///   e.set_property(slab_id, "Pset_SlabCommon", "IsExternal", "true");
///   e.delete_elements({wall_id});
///   e.save("flat-edited.ifc");
/// @endcode
///
/// Every typed reply (ModelInfo, ElementResult, ...) derives from std::string and holds the JSON
/// text of the reply, so code that treats replies as JSON text keeps working; the parsed value is
/// in its `json` member (an ifcnext::Json) and `reply["field"]` reads one field. JSON text
/// arguments (R"(["IfcWall"])") are still accepted everywhere; pass the text to any JSON library
/// you like. Errors throw ifcnext::Error with the ABI error code and message.
#pragma once

#include <array>
#include <cerrno>
#include <clocale>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <map>
#include <memory>
#include <mutex>
#include <istream>
#include <locale>
#include <sstream>
#include <optional>
#include <stdexcept>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

#include "ifcnext.h"

// Numbers are written and read with std::to_chars / std::from_chars, which ignore the C
// locale (snprintf("%g") and strtod follow it: under a comma locale 2.5 became "2,5").
// Library releases without floating-point <charconv> (GCC < 11, older libc++) use a
// locale-independent fallback (also chosen with -DIFCNEXT_FLOAT_CHARCONV=0).
#if defined(__has_include)
#if __has_include(<charconv>)
#include <charconv>
#endif
#endif
#ifndef IFCNEXT_FLOAT_CHARCONV
#if defined(__cpp_lib_to_chars) && __cpp_lib_to_chars >= 201611L
#define IFCNEXT_FLOAT_CHARCONV 1
#else
#define IFCNEXT_FLOAT_CHARCONV 0
#endif
#endif

/// The ifcnext C++ SDK.
namespace ifcnext {

/// An error reported by the library: a machine-readable code ("bad_request", "exists", ...) and a message.
class Error : public std::runtime_error {
public:
    /// Makes an error from its code and message.
    Error(std::string code, std::string message)
        : std::runtime_error(code + ": " + message), code_(std::move(code)), message_(std::move(message)) {}
    /// Machine-readable error code, e.g. "bad_request", "not_found", "exists".
    const std::string& code() const noexcept { return code_; }
    /// Human-readable message.
    const std::string& message() const noexcept { return message_; }

private:
    std::string code_, message_;
};

/// Implementation details; not part of the API.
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

// Appends code point `cp` as UTF-8.
inline void utf8(std::string& out, uint32_t cp) {
    if (cp < 0x80) {
        out += static_cast<char>(cp);
    } else if (cp < 0x800) {
        out += static_cast<char>(0xC0 | (cp >> 6));
        out += static_cast<char>(0x80 | (cp & 0x3F));
    } else if (cp < 0x10000) {
        out += static_cast<char>(0xE0 | (cp >> 12));
        out += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
        out += static_cast<char>(0x80 | (cp & 0x3F));
    } else {
        out += static_cast<char>(0xF0 | (cp >> 18));
        out += static_cast<char>(0x80 | ((cp >> 12) & 0x3F));
        out += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
        out += static_cast<char>(0x80 | (cp & 0x3F));
    }
}

// 4 hex digits at js[i..i+4), or -1.
inline long hex4(const std::string& js, size_t i) {
    if (i + 4 > js.size()) return -1;
    long v = 0;
    for (size_t k = i; k < i + 4; k++) {
        char c = js[k];
        int d = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
        if (d < 0) return -1;
        v = v * 16 + d;
    }
    return v;
}

// Value of a top-level-ish JSON string field, enough for {"error":{"code":..,"message":..}};
// JSON string escapes are decoded (backslash-n, backslash-quote, backslash-u with 4 hex digits
// and surrogate pairs, ...).
inline std::string field(const std::string& js, const std::string& key) {
    auto k = js.find("\"" + key + "\":\"");
    if (k == std::string::npos) return {};
    std::string out;
    for (size_t i = k + key.size() + 4; i < js.size() && js[i] != '"'; i++) {
        if (js[i] != '\\' || i + 1 >= js.size()) {
            out += js[i];
            continue;
        }
        char e = js[++i];
        switch (e) {
            case 'n': out += '\n'; break;
            case 't': out += '\t'; break;
            case 'r': out += '\r'; break;
            case 'b': out += '\b'; break;
            case 'f': out += '\f'; break;
            case 'u': {
                long cp = hex4(js, i + 1);
                if (cp < 0) { out += 'u'; break; }
                i += 4;
                if (cp >= 0xD800 && cp < 0xDC00 && i + 2 < js.size() && js[i + 1] == '\\' && js[i + 2] == 'u') {
                    long lo = hex4(js, i + 3);
                    if (lo >= 0xDC00 && lo < 0xE000) {
                        cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                        i += 6;
                    }
                }
                if (cp >= 0xD800 && cp < 0xE000) cp = 0xFFFD;  // lone surrogate
                utf8(out, static_cast<uint32_t>(cp));
                break;
            }
            default: out += e;  // \" \\ \/
        }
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
            std::snprintf(buf, sizeof buf, "\\u%04x", static_cast<unsigned>(static_cast<unsigned char>(c)));
            o += buf;
            continue;
        }
        o += c;
    }
    return o + "\"";
}
}  // namespace detail

namespace detail {
// A number as JSON (shortest round-trip form; integers without a fraction), whatever the
// C locale.
inline std::string num(double v) {
#if IFCNEXT_FLOAT_CHARCONV
    char buf[64];
    auto r = std::to_chars(buf, buf + sizeof buf, v);
    return std::string(buf, r.ptr);
#else
    char buf[64];
    std::snprintf(buf, sizeof buf, "%.17g", v);
    // %.17g may print 0.20000000000000001; prefer the shortest form that round-trips
    // (strtod reads what snprintf wrote: both follow the same locale)
    for (int p = 1; p < 17; p++) {
        char t[64];
        std::snprintf(t, sizeof t, "%.*g", p, v);
        if (std::strtod(t, nullptr) == v) {
            std::memcpy(buf, t, sizeof t);
            break;
        }
    }
    // the locale's decimal separator (e.g. ",") becomes JSON's "."
    std::string s(buf);
    const char* dp = std::localeconv()->decimal_point;
    std::string sep = dp && *dp ? dp : ".";
    if (sep != ".") {
        size_t at = s.find(sep);
        if (at != std::string::npos) s.replace(at, sep.size(), ".");
    }
    return s;
#endif
}

// A JSON number lexeme (with "."), whatever the C locale.
inline double parse_double(const std::string& lexeme) {
#if IFCNEXT_FLOAT_CHARCONV
    double v = 0;
    auto r = std::from_chars(lexeme.data(), lexeme.data() + lexeme.size(), v);
    if (r.ec == std::errc::result_out_of_range) {
        // as strtod: overflow is +-inf, underflow 0
        bool neg = !lexeme.empty() && lexeme[0] == '-';
        size_t e = lexeme.find_first_of("eE");
        bool big = e != std::string::npos && lexeme[e + 1] != '-';
        return big ? (neg ? -HUGE_VAL : HUGE_VAL) : (neg ? -0.0 : 0.0);
    }
    return v;
#else
    std::istringstream in(lexeme);
    in.imbue(std::locale::classic());
    double v = 0;
    in >> v;
    return v;
#endif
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
// Like merge(), with `tail` (",\"output\":...") after the fields, so the fixed arguments win:
// with a key twice the library keeps the last one.
inline std::string merge_last(const std::string& head, const std::string& fields, const std::string& tail) {
    std::string s = merge(head, fields);
    auto e = s.find_last_not_of(" \t\r\n");
    s.erase(e);  // the closing brace (and any space after it)
    return s + tail + "}";
}
// Integer value of `"key":` (first occurrence), for {"id":28} style replies.
inline int64_t integer(const std::string& js, const std::string& key) {
    auto k = js.find("\"" + key + "\":");
    if (k == std::string::npos) throw Error("internal", "no " + key + " in " + js);
    return std::stoll(js.substr(k + key.size() + 3));
}
// A JSON array of strings.
inline std::string string_array(const std::vector<std::string>& items) {
    std::string s = "[";
    for (size_t i = 0; i < items.size(); i++) s += (i ? "," : "") + quote(items[i]);
    return s + "]";
}
class Parser;
}  // namespace detail

/// Quotes and escapes `s` as a JSON string, for building JSON text arguments.
inline std::string json_string(const std::string& s) { return detail::quote(s); }

// ------------------------------------------------------------------ JSON value

/// A parsed JSON value (null, bool, number, string, array or object; object keys keep their order).
/// Readers never throw: a missing field or a value of another kind reads as null / the fallback.
class Json {
public:
    /// The kind of a JSON value.
    enum class Type { Null, Bool, Number, String, Array, Object };

    /// JSON null.
    Json() = default;
    /// JSON null.
    Json(std::nullptr_t) {}
    /// A JSON boolean.
    Json(bool b) : type_(Type::Bool), bool_(b) {}
    /// A JSON integer.
    template <class T, typename std::enable_if<std::is_integral<T>::value && !std::is_same<T, bool>::value, int>::type = 0>
    Json(T v) : type_(Type::Number), num_(static_cast<double>(v)), int_(static_cast<int64_t>(v)), integer_(true) {}
    /// A JSON number.
    Json(double v) : type_(Type::Number), num_(v) {}
    /// A JSON string (a null pointer gives "").
    Json(const char* s) : type_(Type::String), str_(s ? s : "") {}
    /// A JSON string.
    Json(std::string s) : type_(Type::String), str_(std::move(s)) {}

    /// An empty JSON array (add items with push_back()).
    static Json array() {
        Json j;
        j.type_ = Type::Array;
        return j;
    }
    /// An empty JSON object (add fields with set()).
    static Json object() {
        Json j;
        j.type_ = Type::Object;
        return j;
    }
    /// Parses JSON text; throws Error("bad_json") when it is not valid JSON.
    static Json parse(const std::string& text);

    /// The kind of this value.
    Type type() const { return type_; }
    /// True for JSON null (also what a missing field reads as).
    bool is_null() const { return type_ == Type::Null; }
    /// True for true / false.
    bool is_bool() const { return type_ == Type::Bool; }
    /// True for a number.
    bool is_number() const { return type_ == Type::Number; }
    /// True for a number written without a fraction or exponent that fits in 64 bits.
    bool is_integer() const { return type_ == Type::Number && integer_; }
    /// True for a string.
    bool is_string() const { return type_ == Type::String; }
    /// True for an array.
    bool is_array() const { return type_ == Type::Array; }
    /// True for an object.
    bool is_object() const { return type_ == Type::Object; }

    /// The boolean, or `fallback` when this is not a boolean.
    bool as_bool(bool fallback = false) const { return type_ == Type::Bool ? bool_ : fallback; }
    /// The number as an integer (truncated), or `fallback` when this is not a number.
    int64_t as_int(int64_t fallback = 0) const {
        if (type_ != Type::Number) return fallback;
        if (integer_) return int_;
        if (!(num_ > -9.2e18 && num_ < 9.2e18)) return fallback;
        return static_cast<int64_t>(num_);
    }
    /// The number, or `fallback` when this is not a number.
    double as_double(double fallback = 0) const { return type_ == Type::Number ? num_ : fallback; }
    /// The string, or "" when this is not a string.
    const std::string& as_string() const { return str_; }

    /// Number of items (array) or fields (object); 0 otherwise.
    size_t size() const { return values_.size(); }
    /// The i-th item of an array (or value of an object); null when out of range.
    const Json& operator[](size_t i) const { return i < values_.size() ? values_[i] : null_value(); }
    /// A field of an object; null when missing.
    const Json& operator[](const std::string& key) const {
        const Json* v = find(key);
        return v ? *v : null_value();
    }
    /// A field of an object, or nullptr when missing.
    const Json* find(const std::string& key) const {
        if (type_ != Type::Object) return nullptr;
        for (size_t i = 0; i < keys_.size(); i++)
            if (keys_[i] == key) return &values_[i];
        return nullptr;
    }
    /// True when this is an object with the field `key`.
    bool contains(const std::string& key) const { return find(key) != nullptr; }
    /// The field names of an object, in order (empty otherwise).
    const std::vector<std::string>& keys() const { return keys_; }
    /// The items of an array, or the field values of an object in the order of keys().
    const std::vector<Json>& values() const { return values_; }

    /// Sets a field (replacing one with the same name); a non-object becomes an empty object first.
    Json& set(const std::string& key, Json value) {
        if (type_ != Type::Object) *this = object();
        for (size_t i = 0; i < keys_.size(); i++)
            if (keys_[i] == key) {
                values_[i] = std::move(value);
                return *this;
            }
        keys_.push_back(key);
        values_.push_back(std::move(value));
        return *this;
    }
    /// Appends an item; a non-array becomes an empty array first.
    Json& push_back(Json value) {
        if (type_ != Type::Array) *this = array();
        values_.push_back(std::move(value));
        return *this;
    }

    /// The value as compact JSON text.
    std::string dump() const {
        std::string out;
        dump_to(out);
        return out;
    }

private:
    friend class detail::Parser;

    static const Json& null_value() {
        static const Json n{};
        return n;
    }
    void dump_to(std::string& o) const {
        switch (type_) {
        case Type::Null: o += "null"; return;
        case Type::Bool: o += bool_ ? "true" : "false"; return;
        case Type::Number:
            if (integer_) o += std::to_string(int_);
            else if (!std::isfinite(num_)) o += "null";
            else if (std::floor(num_) == num_ && std::fabs(num_) < 1e15) o += std::to_string(static_cast<int64_t>(num_));
            else o += detail::num(num_);
            return;
        case Type::String: o += detail::quote(str_); return;
        case Type::Array:
            o += '[';
            for (size_t i = 0; i < values_.size(); i++) {
                if (i) o += ',';
                values_[i].dump_to(o);
            }
            o += ']';
            return;
        case Type::Object:
            o += '{';
            for (size_t i = 0; i < values_.size(); i++) {
                if (i) o += ',';
                o += detail::quote(keys_[i]);
                o += ':';
                values_[i].dump_to(o);
            }
            o += '}';
            return;
        }
    }

    Type type_ = Type::Null;
    bool bool_ = false;
    double num_ = 0;
    int64_t int_ = 0;
    bool integer_ = false;
    std::string str_;
    std::vector<std::string> keys_;
    std::vector<Json> values_;
};

namespace detail {
// A small strict JSON parser (RFC 8259) producing ifcnext::Json.
class Parser {
public:
    explicit Parser(const std::string& text) : s_(text) {}
    Json document() {
        Json v = value(0);
        skip();
        if (i_ != s_.size()) fail("trailing characters");
        return v;
    }

private:
    const std::string& s_;
    size_t i_ = 0;

    [[noreturn]] void fail(const char* what) const {
        throw Error("bad_json", std::string(what) + " at offset " + std::to_string(i_));
    }
    void skip() {
        while (i_ < s_.size() && (s_[i_] == ' ' || s_[i_] == '\t' || s_[i_] == '\n' || s_[i_] == '\r')) i_++;
    }
    bool eat(char c) {
        skip();
        if (i_ < s_.size() && s_[i_] == c) {
            i_++;
            return true;
        }
        return false;
    }
    void expect(char c) {
        if (!eat(c)) fail("unexpected character");
    }
    bool word(const char* w) {
        size_t n = std::strlen(w);
        if (s_.compare(i_, n, w) == 0) {
            i_ += n;
            return true;
        }
        return false;
    }
    static bool digit(char c) { return c >= '0' && c <= '9'; }

    Json value(int depth) {
        if (depth > 512) fail("JSON nested too deeply");
        skip();
        if (i_ >= s_.size()) fail("unexpected end of JSON");
        char c = s_[i_];
        if (c == '{') {
            i_++;
            Json o = Json::object();
            if (eat('}')) return o;
            do {
                skip();
                if (i_ >= s_.size() || s_[i_] != '"') fail("expected a string key");
                o.keys_.push_back(parse_string());
                expect(':');
                o.values_.push_back(value(depth + 1));
            } while (eat(','));
            expect('}');
            return o;
        }
        if (c == '[') {
            i_++;
            Json a = Json::array();
            if (eat(']')) return a;
            do {
                a.values_.push_back(value(depth + 1));
            } while (eat(','));
            expect(']');
            return a;
        }
        if (c == '"') return Json(parse_string());
        if (word("true")) return Json(true);
        if (word("false")) return Json(false);
        if (word("null")) return Json();
        return number();
    }

    Json number() {
        size_t b = i_;
        bool integral = true;
        if (i_ < s_.size() && s_[i_] == '-') i_++;
        size_t d = i_;
        while (i_ < s_.size() && digit(s_[i_])) i_++;
        if (i_ == d) fail("invalid value");
        if (i_ < s_.size() && s_[i_] == '.') {
            integral = false;
            i_++;
            size_t f = i_;
            while (i_ < s_.size() && digit(s_[i_])) i_++;
            if (i_ == f) fail("invalid number");
        }
        if (i_ < s_.size() && (s_[i_] == 'e' || s_[i_] == 'E')) {
            integral = false;
            i_++;
            if (i_ < s_.size() && (s_[i_] == '+' || s_[i_] == '-')) i_++;
            size_t e = i_;
            while (i_ < s_.size() && digit(s_[i_])) i_++;
            if (i_ == e) fail("invalid number");
        }
        std::string lexeme = s_.substr(b, i_ - b);
        if (integral) {
            errno = 0;
            long long v = std::strtoll(lexeme.c_str(), nullptr, 10);
            if (errno != ERANGE) return Json(static_cast<int64_t>(v));
        }
        return Json(detail::parse_double(lexeme));
    }

    uint32_t hex4() {
        if (i_ + 4 > s_.size()) fail("invalid \\u escape");
        uint32_t v = 0;
        for (int k = 0; k < 4; k++) {
            char c = s_[i_++];
            v <<= 4;
            if (c >= '0' && c <= '9') v |= static_cast<uint32_t>(c - '0');
            else if (c >= 'a' && c <= 'f') v |= static_cast<uint32_t>(c - 'a' + 10);
            else if (c >= 'A' && c <= 'F') v |= static_cast<uint32_t>(c - 'A' + 10);
            else fail("invalid \\u escape");
        }
        return v;
    }

    static void utf8(std::string& out, uint32_t cp) {
        if (cp < 0x80) {
            out += static_cast<char>(cp);
        } else if (cp < 0x800) {
            out += static_cast<char>(0xC0 | (cp >> 6));
            out += static_cast<char>(0x80 | (cp & 0x3F));
        } else if (cp < 0x10000) {
            out += static_cast<char>(0xE0 | (cp >> 12));
            out += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
            out += static_cast<char>(0x80 | (cp & 0x3F));
        } else {
            out += static_cast<char>(0xF0 | (cp >> 18));
            out += static_cast<char>(0x80 | ((cp >> 12) & 0x3F));
            out += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
            out += static_cast<char>(0x80 | (cp & 0x3F));
        }
    }

    std::string parse_string() {
        i_++;  // opening quote
        std::string out;
        for (;;) {
            if (i_ >= s_.size()) fail("unterminated string");
            char c = s_[i_++];
            if (c == '"') return out;
            if (c != '\\') {
                out += c;
                continue;
            }
            if (i_ >= s_.size()) fail("unterminated string");
            char e = s_[i_++];
            switch (e) {
            case '"':
            case '\\':
            case '/': out += e; break;
            case 'b': out += '\b'; break;
            case 'f': out += '\f'; break;
            case 'n': out += '\n'; break;
            case 'r': out += '\r'; break;
            case 't': out += '\t'; break;
            case 'u': {
                uint32_t cp = hex4();
                if (cp >= 0xD800 && cp <= 0xDBFF && i_ + 1 < s_.size() && s_[i_] == '\\' && s_[i_ + 1] == 'u') {
                    size_t save = i_;
                    i_ += 2;
                    uint32_t lo = hex4();
                    if (lo >= 0xDC00 && lo <= 0xDFFF) cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                    else i_ = save;
                }
                utf8(out, cp);
                break;
            }
            default: fail("invalid escape");
            }
        }
    }
};
}  // namespace detail

inline Json Json::parse(const std::string& text) { return detail::Parser(text).document(); }

// ------------------------------------------------------------------ typed replies

/// Base of the typed replies. A reply IS its JSON text (it derives from std::string, so code that
/// searches or prints the text keeps working); `json` holds the parsed value and `reply["field"]`
/// reads one field (a missing field is null).
class JsonView : public std::string {
public:
    /// An empty reply (null).
    JsonView() = default;
    /// Wraps reply text (parsed once; "" gives null).
    explicit JsonView(std::string text) : std::string(std::move(text)), json(parse_text(*this)) {}
    /// Wraps a parsed value (the text is its compact form).
    explicit JsonView(Json value) : std::string(value.dump()), json(std::move(value)) {}

    /// The parsed reply.
    Json json;

    using std::string::operator[];
    /// A field of the reply; null when missing.
    const Json& operator[](const std::string& key) const { return json[key]; }
    /// True when the reply has the field `key`.
    bool has(const std::string& key) const { return json.contains(key); }
    /// The reply as JSON text.
    const std::string& text() const { return *this; }

protected:
    /// A string field, or "".
    std::string str_field(const std::string& key) const { return json[key].as_string(); }
    /// A string field, or nullopt when missing, null or not a string.
    std::optional<std::string> opt_str(const std::string& key) const {
        const Json* v = json.find(key);
        if (v && v->is_string()) return v->as_string();
        return std::nullopt;
    }
    /// An integer field, or 0.
    int64_t int_field(const std::string& key) const { return json[key].as_int(); }
    /// An integer field, or nullopt.
    std::optional<int64_t> opt_int(const std::string& key) const {
        const Json* v = json.find(key);
        if (v && v->is_number()) return v->as_int();
        return std::nullopt;
    }
    /// A boolean field, or false.
    bool bool_field(const std::string& key) const { return json[key].as_bool(); }
    /// An array of strings (null as "", other values as JSON text), or empty.
    std::vector<std::string> strings(const std::string& key) const {
        std::vector<std::string> out;
        for (const Json& x : json[key].values()) out.push_back(x.is_string() || x.is_null() ? x.as_string() : x.dump());
        return out;
    }
    /// An object of integers as a map.
    static std::map<std::string, int64_t> counts(const Json& o) {
        std::map<std::string, int64_t> out;
        if (o.is_object())
            for (size_t i = 0; i < o.size(); i++) out[o.keys()[i]] = o.values()[i].as_int();
        return out;
    }

private:
    static Json parse_text(const std::string& t) { return t.empty() ? Json() : Json::parse(t); }
};

/// Reply of Model::info().
class ModelInfo : public JsonView {
public:
    using JsonView::JsonView;
    /// "IFC2X3", "IFC4", "IFC4X3", ...
    std::string schema() const { return str_field("schema"); }
    /// Number of entities (STEP instances).
    int64_t entities() const { return int_field("entities"); }
    /// File size in bytes.
    int64_t bytes() const { return int_field("bytes"); }
    /// Duplicate entity ids found in the file (0 for a valid file).
    int64_t duplicates() const { return int_field("duplicates"); }
    /// Entity count per IFC type, upper-case (e.g. "IFCWALL").
    std::map<std::string, int64_t> types() const { return counts(json["types"]); }
};

/// A raw STEP entity: id, type and attribute values (references are strings like "#12").
class EntityRecord : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id (#12 is 12).
    int64_t id() const { return int_field("id"); }
    /// IFC type, upper-case (e.g. "IFCWALL").
    std::string type() const { return str_field("type"); }
    /// Attribute values in schema order (a JSON array); references are strings like "#12".
    const Json& args() const { return json["args"]; }
};

/// One element from Model::elements(). Fields that were not selected, or have no value, are nullopt.
class ElementRecord : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id.
    std::optional<int64_t> id() const { return opt_int("id"); }
    /// IFC GlobalId (22 characters).
    std::optional<std::string> guid() const { return opt_str("guid"); }
    /// IFC type, upper-case (e.g. "IFCWALL").
    std::optional<std::string> type() const { return opt_str("type"); }
    /// The element's Name.
    std::optional<std::string> name() const { return opt_str("name"); }
    /// The storey the element is on.
    std::optional<std::string> storey() const { return opt_str("storey"); }
    /// The spatial element that directly contains it (storey, space, ...).
    std::optional<std::string> container() const { return opt_str("container"); }

    /// Property sets and quantity sets: set name -> property name -> value (empty when "props" was not selected).
    std::map<std::string, std::map<std::string, Json>> props() const {
        std::map<std::string, std::map<std::string, Json>> sets;
        const Json& p = json["props"];
        if (!p.is_object()) return sets;
        for (size_t i = 0; i < p.size(); i++) {
            std::map<std::string, Json>& d = sets[p.keys()[i]];
            const Json& s = p.values()[i];
            if (s.is_object())
                for (size_t k = 0; k < s.size(); k++) d[s.keys()[k]] = s.values()[k];
        }
        return sets;
    }

    /// One property from "props", e.g. property("Pset_WallCommon", "IsExternal"); nullopt when absent.
    std::optional<Json> property(const std::string& pset, const std::string& name) const {
        const Json* v = json["props"][pset].find(name);
        if (v) return *v;
        return std::nullopt;
    }

    /// Any returned field by name, e.g. a selected "Pset_WallCommon.IsExternal"; nullopt when absent.
    std::optional<Json> value(const std::string& field) const {
        const Json* v = json.find(field);
        if (v) return *v;
        return std::nullopt;
    }
};

/// One group of a GroupResult.
class GroupRow : public JsonView {
public:
    using JsonView::JsonView;
    /// The group's values of the GroupResult::by() fields ("" when an element has none).
    std::vector<std::string> keys() const { return strings("keys"); }
    /// Number of elements in the group.
    int64_t count() const { return int_field("count"); }
    /// Sums of the GroupResult::sum() properties (empty when nothing is summed).
    std::vector<double> sums() const {
        std::vector<double> out;
        for (const Json& x : json["sums"].values()) out.push_back(x.as_double());
        return out;
    }
};

/// Reply of Model::units(): the project's units and those of the asked property fields.
class UnitsResult : public JsonView {
public:
    using JsonView::JsonView;
    /// Unit type to symbol, e.g. "LENGTHUNIT" to "mm".
    std::map<std::string, std::string> project() const { return symbols("project"); }
    /// Each asked field that has a unit, to its symbol.
    std::map<std::string, std::string> fields() const { return symbols("fields"); }

private:
    std::map<std::string, std::string> symbols(const std::string& key) const {
        std::map<std::string, std::string> out;
        const Json& o = json[key];
        if (!o.is_object()) return out;
        for (size_t i = 0; i < o.keys().size(); i++) out[o.keys()[i]] = o.values()[i].as_string();
        return out;
    }
};

/// Reply of Model::group().
class GroupResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The grouping fields.
    std::vector<std::string> by() const { return strings("by"); }
    /// The summed properties, in the order of GroupRow::sums() (empty when none).
    std::vector<std::string> sum() const { return strings("sum"); }
    /// One row per group.
    std::vector<GroupRow> rows() const {
        std::vector<GroupRow> out;
        for (const Json& r : json["rows"].values()) out.emplace_back(r);
        return out;
    }
};

/// One node of Model::tree(): a project, site, building, storey, space or element.
class TreeNode : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id (#12 is 12).
    int64_t id() const { return int_field("id"); }
    /// IFC type, upper-case (e.g. "IFCBUILDINGSTOREY").
    std::string type() const { return str_field("type"); }
    /// The Name attribute ("" when unset).
    std::string name() const { return str_field("name"); }
    /// IFC GlobalId ("" when absent).
    std::string guid() const { return str_field("guid"); }
    /// What the node aggregates, nests or contains, sorted by id (empty for a leaf).
    std::vector<TreeNode> children() const {
        std::vector<TreeNode> out;
        for (const Json& c : json["children"].values()) out.emplace_back(c);
        return out;
    }
};

/// One element of a Clash.
class ClashItem : public JsonView {
public:
    using JsonView::JsonView;
    /// The model name.
    std::string model() const { return str_field("model"); }
    /// STEP id.
    int64_t id() const { return int_field("id"); }
    /// IFC GlobalId.
    std::string guid() const { return str_field("guid"); }
    /// IFC type, upper-case (e.g. "IFCWALL").
    std::string type() const { return str_field("type"); }
    /// The element's Name ("" when none).
    std::string name() const { return str_field("name"); }
    /// The storey the element is on ("" when none).
    std::string storey() const { return str_field("storey"); }
};

/// An element of a ClashReport whose geometry could not be meshed.
class ClashError : public JsonView {
public:
    using JsonView::JsonView;
    /// The model name.
    std::string model() const { return str_field("model"); }
    /// STEP id.
    int64_t id() const { return int_field("id"); }
    /// What went wrong.
    std::string error() const { return str_field("error"); }
};

/// One clash of a ClashTestResult: two elements that clash.
class Clash : public JsonView {
public:
    using JsonView::JsonView;
    /// Identifies the pair across runs: "guidA|guidB".
    std::string key() const { return str_field("key"); }
    /// The first element.
    ClashItem a() const { return ClashItem(json["a"]); }
    /// The second element.
    ClashItem b() const { return ClashItem(json["b"]); }
    /// Distance in metres: negative = overlap depth, positive = gap (clearance).
    double distance() const { return json["distance"].as_double(); }
    /// A point of the clash, {x, y, z}.
    std::vector<double> point() const {
        std::vector<double> out;
        for (const Json& x : json["point"].values()) out.push_back(x.as_double());
        return out;
    }
    /// The clash region, {{min x, y, z}, {max x, y, z}}.
    std::vector<std::vector<double>> box() const {
        std::vector<std::vector<double>> out;
        for (const Json& corner : json["box"].values()) {
            std::vector<double> c;
            for (const Json& x : corner.values()) c.push_back(x.as_double());
            out.push_back(c);
        }
        return out;
    }
};

/// The result of one test of a ClashReport.
class ClashTestResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The test as it was run (the request, normalized).
    const Json& test() const { return json["test"]; }
    /// Number of clashes found.
    int64_t count() const { return int_field("count"); }
    /// Number of clashes in clashes() (capped by the test's "limit").
    int64_t listed() const { return int_field("listed"); }
    /// Number of element pairs whose boxes overlap.
    int64_t candidates() const { return int_field("candidates"); }
    /// Number of element pairs checked exactly.
    int64_t checked() const { return int_field("checked"); }
    /// Time the test took, in milliseconds.
    double ms() const { return json["ms"].as_double(); }
    /// The clashes listed.
    std::vector<Clash> clashes() const {
        std::vector<Clash> out;
        for (const Json& c : json["clashes"].values()) out.emplace_back(c);
        return out;
    }
};

/// Reply of Model::clash() and ifcnext::clash().
class ClashReport : public JsonView {
public:
    using JsonView::JsonView;
    /// Unit of distances and coordinates ("m").
    std::string units() const { return str_field("units"); }
    /// The model names, in order.
    std::vector<std::string> models() const { return strings("models"); }
    /// Number of elements meshed.
    int64_t elements() const { return int_field("elements"); }
    /// Number of triangles meshed.
    int64_t triangles() const { return int_field("triangles"); }
    /// Time spent meshing, in milliseconds.
    double mesh_ms() const { return json["mesh_ms"].as_double(); }
    /// Elements whose geometry could not be meshed.
    std::vector<ClashError> errors() const {
        std::vector<ClashError> out;
        for (const Json& e : json["errors"].values()) out.emplace_back(e);
        return out;
    }
    /// One result per test, in request order.
    std::vector<ClashTestResult> tests() const {
        std::vector<ClashTestResult> out;
        for (const Json& t : json["tests"].values()) out.emplace_back(t);
        return out;
    }
};

/// A table of a ConvertReport (a sheet in Excel, a record type in XER).
class ConvertTable : public JsonView {
public:
    using JsonView::JsonView;
    /// elements, properties, tree, model (Excel continuation sheets: "elements 2").
    std::string name() const { return str_field("name"); }
    /// Rows written (header not counted).
    int64_t rows() const { return int_field("rows"); }
    /// Columns.
    int64_t columns() const { return int_field("columns"); }
};

/// What a 3D conversion wrote (ConvertReport::geometry()).
class ConvertGeometry : public JsonView {
public:
    using JsonView::JsonView;
    /// Products written.
    int64_t products() const { return int_field("products"); }
    /// Triangles written.
    int64_t triangles() const { return int_field("triangles"); }
    /// Products whose geometry failed (json["errors"]: [{id, error}]).
    int64_t failed() const { return int_field("failed"); }
    /// Geometry warnings (parts skipped, fallbacks used).
    int64_t warnings() const { return int_field("warnings"); }
};

/// Reply of Model::convert(), Model::convert_bytes() and ifcnext::convert().
class ConvertReport : public JsonView {
public:
    using JsonView::JsonView;
    /// The format written (csv, xlsx, sqlite, parquet, glb, ...).
    std::string format() const { return str_field("format"); }
    /// Files written, main file first (empty for Model::convert_bytes()).
    std::vector<std::string> files() const { return strings("files"); }
    /// Bytes written, all files together.
    int64_t bytes() const { return int_field("bytes"); }
    /// Data and schedule formats: each table written.
    std::vector<ConvertTable> tables() const {
        std::vector<ConvertTable> out;
        for (const Json& t : json["tables"].values()) out.emplace_back(t);
        return out;
    }
    /// 3D formats only.
    std::optional<ConvertGeometry> geometry() const {
        const Json& g = json["geometry"];
        if (g.is_object()) return ConvertGeometry(g);
        return std::nullopt;
    }
    /// Things worth knowing that did not stop the conversion (a cell cut to Excel's limit, ...).
    std::vector<std::string> warnings() const { return strings("warnings"); }
    /// Wall-clock seconds.
    double seconds() const { return json["seconds"].as_double(); }
};

/// A format of ifcnext::convert_formats().
class ConvertFormat : public JsonView {
public:
    using JsonView::JsonView;
    /// Its name, as the "format" option takes it.
    std::string name() const { return str_field("name"); }
    /// File extensions, without the dot.
    std::vector<std::string> extensions() const { return strings("extensions"); }
    /// "data", "schedule" or "geometry".
    std::string kind() const { return str_field("kind"); }
    /// Whether one file holds several tables.
    bool multi_table() const { return bool_field("multi_table"); }
    /// Whether Model::convert_bytes() can make it.
    bool in_memory() const { return bool_field("bytes"); }
    /// For people.
    std::string description() const { return str_field("description"); }
};

/// An element that did not pass a rule (RuleResult::failures()).
class ValidationFailure : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id.
    int64_t id() const { return int_field("id"); }
    /// GlobalId.
    std::string guid() const { return str_field("guid"); }
    /// Entity type, upper case (IFCDOOR).
    std::string type() const { return str_field("type"); }
    /// Name.
    std::string name() const { return str_field("name"); }
    /// "fail" (the check is false), "missing" (it read no value) or "error".
    std::string result() const { return str_field("result"); }
    /// The rule's message for this element.
    std::string message() const { return str_field("message"); }
    /// The fields the check read, and their values on this element (an object; null with "values": false).
    const Json& values() const { return json["values"]; }
};

/// The outcome of one rule of a ValidationReport.
class RuleResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The rule's id (R01, R02, ... unless given).
    std::string id() const { return str_field("id"); }
    /// The rule's name.
    std::string name() const { return str_field("name"); }
    /// "error", "warning" or "info".
    std::string severity() const { return str_field("severity"); }
    /// "passed", "failed", "error", "empty" (no element in scope) or "not_applicable".
    std::string status() const { return str_field("status"); }
    /// Elements of the rule's types and where.
    int64_t scope() const { return int_field("scope"); }
    /// Elements where its "if" holds.
    int64_t applicable() const { return int_field("applicable"); }
    /// Elements that passed.
    int64_t passed() const { return int_field("passed"); }
    /// Elements whose check is false.
    int64_t failed() const { return int_field("failed"); }
    /// Elements whose check read no value.
    int64_t missing() const { return int_field("missing"); }
    /// Elements whose check could not be evaluated.
    int64_t errors() const { return int_field("errors"); }
    /// The first failures (all are counted).
    std::vector<ValidationFailure> failures() const {
        std::vector<ValidationFailure> out;
        for (const Json& f : json["failures"].values()) out.emplace_back(f);
        return out;
    }
    /// More failures than listed.
    bool truncated() const { return bool_field("truncated"); }
    /// Fields no element in scope has: often a misspelt property.
    std::vector<std::string> fields_without_value() const { return strings("fields_without_value"); }
};

/// Reply of Model::validate() and ifcnext::validate().
class ValidationReport : public JsonView {
public:
    using JsonView::JsonView;
    /// The rule set's name.
    std::string name() const { return str_field("name"); }
    /// The model's schema.
    std::string schema() const { return str_field("schema"); }
    /// No rule of severity "error" failed.
    bool ok() const { return bool_field("ok"); }
    /// Elements in the model.
    int64_t elements() const { return int_field("elements"); }
    /// Time spent, in milliseconds.
    double ms() const { return json["ms"].as_double(); }
    /// Counts over all rules (rules, rules_passed, rules_failed, issues, per severity, ...).
    const Json& summary() const { return json["summary"]; }
    /// One result per rule, in order.
    std::vector<RuleResult> rules() const {
        std::vector<RuleResult> out;
        for (const Json& r : json["rules"].values()) out.emplace_back(r);
        return out;
    }
    /// With options "format": "csv" or "text", the report in that format ("" for "json").
    std::string formatted() const { return str_field("text"); }
};

/// One value of Model::evaluate().
class EvaluatedValue : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id; 0 for a model formula.
    int64_t id() const { return int_field("id"); }
    /// Entity type, upper case.
    std::string type() const { return str_field("type"); }
    /// Name.
    std::string name() const { return str_field("name"); }
    /// The value (null for a missing value or an error).
    const Json& value() const { return json["value"]; }
    /// Why the formula has no value on this element, or nullopt.
    std::optional<std::string> error() const { return opt_str("error"); }
};

/// Why a formula does not compile (FormulaCheck::problem()).
class FormulaProblem : public JsonView {
public:
    using JsonView::JsonView;
    /// What is wrong.
    std::string message() const { return str_field("message"); }
    /// Line, from 1.
    int64_t line() const { return int_field("line"); }
    /// Column, from 1.
    int64_t column() const { return int_field("column"); }
    /// The line with a caret under the mistake.
    std::string snippet() const { return str_field("snippet"); }
};

/// Reply of ifcnext::check_formula().
class FormulaCheck : public JsonView {
public:
    using JsonView::JsonView;
    /// The formula compiles.
    bool ok() const { return bool_field("ok"); }
    /// The fields it reads.
    std::vector<std::string> fields() const { return strings("fields"); }
    /// Why it does not compile, or nullopt.
    std::optional<FormulaProblem> problem() const {
        const Json& p = json["problem"];
        if (p.is_object()) return FormulaProblem(p);
        return std::nullopt;
    }
    /// With no formula: every function name.
    std::vector<std::string> functions() const { return strings("functions"); }
};

/// The bytes of Model::convert_bytes() and their report.
struct ConvertedBytes {
    /// The converted file.
    std::vector<uint8_t> data;
    /// What was written.
    ConvertReport report;
};

/// An element (door, window, ...) that was written: its id and GlobalId.
class ElementRef : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id.
    int64_t id() const { return int_field("id"); }
    /// IFC GlobalId, when the reply has one.
    std::optional<std::string> guid() const { return opt_str("guid"); }
};

/// An opening that was cut (a wall opening, or the reply of Building::opening()): its id and filling.
class OpeningRef : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id of the IfcOpeningElement.
    int64_t id() const { return int_field("id"); }
    /// The door or window placed in the opening, if any.
    std::optional<ElementRef> fill() const {
        const Json& f = json["fill"];
        if (f.is_object()) return ElementRef(f);
        return std::nullopt;
    }
};

/// Reply of the element operations (element, wall, slab, space, column, beam, box).
class ElementResult : public JsonView {
public:
    using JsonView::JsonView;
    /// STEP id.
    int64_t id() const { return int_field("id"); }
    /// IFC GlobalId, when the reply has one.
    std::optional<std::string> guid() const { return opt_str("guid"); }
    /// The wall's openings, in request order, each with its door or window in OpeningRef::fill() (empty otherwise).
    std::vector<OpeningRef> openings() const {
        std::vector<OpeningRef> out;
        for (const Json& x : json["openings"].values()) out.emplace_back(x);
        return out;
    }
};

/// Counts of what a writer wrote, and its warnings (Writer::finish()).
class WriteSummary : public JsonView {
public:
    using JsonView::JsonView;
    /// All entities written.
    int64_t entities() const { return int_field("entities"); }
    /// Building elements (walls, doors, slabs, ...).
    int64_t elements() const { return int_field("elements"); }
    /// Spaces.
    int64_t spaces() const { return int_field("spaces"); }
    /// Storeys.
    int64_t storeys() const { return int_field("storeys"); }
    /// Element types.
    int64_t types() const { return int_field("types"); }
    /// Materials.
    int64_t materials() const { return int_field("materials"); }
    /// Geometry items (meshes, extrusions).
    int64_t items() const { return int_field("items"); }
    /// Triangles in meshes.
    int64_t triangles() const { return int_field("triangles"); }
    /// Property and quantity sets.
    int64_t psets() const { return int_field("psets"); }
    /// Openings.
    int64_t openings() const { return int_field("openings"); }
    /// Things that were written differently from the request (e.g. an unknown class).
    std::vector<std::string> warnings() const { return strings("warnings"); }
};

/// Reply of ifcnext::create().
class CreateResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The file written.
    std::string path() const { return str_field("path"); }
    /// The reply of each operation, in order (a JSON array).
    const Json& results() const { return json["results"]; }
    /// What was written.
    WriteSummary summary() const { return WriteSummary(json["summary"]); }
};

/// Reply of Editor::set_attribute() / set_attributes().
class AttributeResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The entity changed.
    int64_t id() const { return int_field("id"); }
    /// Attribute name -> its 0-based index in the entity.
    std::map<std::string, int64_t> set() const { return counts(json["set"]); }
};

/// Reply of Editor::set_property(), set_properties(), set_quantity() and set_quantities().
class PropertySetResult : public JsonView {
public:
    /// An empty reply.
    PropertySetResult() = default;
    /// Wraps reply text; `set_key` is the field holding the set id ("pset" or "qto").
    PropertySetResult(std::string text, std::string set_key) : JsonView(std::move(text)), set_key_(std::move(set_key)) {}
    /// The element.
    int64_t element() const { return int_field("element"); }
    /// The property set (or element quantity) that holds the value (JSON field "pset" or "qto").
    int64_t set_id() const { return int_field(set_key_); }
    /// True when the set was created by this call.
    bool created() const { return bool_field("created"); }

private:
    std::string set_key_ = "pset";
};

/// Reply of Editor::delete_elements().
class DeleteResult : public JsonView {
public:
    using JsonView::JsonView;
    /// Elements deleted, including openings, fillings and parts.
    std::vector<int64_t> deleted() const {
        std::vector<int64_t> out;
        for (const Json& x : json["deleted"].values()) out.push_back(x.as_int());
        return out;
    }
    /// Relationships removed because they became empty.
    int64_t relationships() const { return int_field("relationships"); }
    /// Property sets removed with the elements.
    int64_t property_sets() const { return int_field("property_sets"); }
    /// Relationships updated to drop the deleted elements.
    int64_t updated() const { return int_field("updated"); }
};

/// Reply of Editor::status().
class EditorStatus : public JsonView {
public:
    using JsonView::JsonView;
    /// The opened file.
    std::string path() const { return str_field("path"); }
    /// "IFC2X3", "IFC4", ...
    std::string schema() const { return str_field("schema"); }
    /// Entities in the edited model.
    int64_t entities() const { return int_field("entities"); }
    /// Entities added.
    int64_t added() const { return int_field("added"); }
    /// Entities changed.
    int64_t changed() const { return int_field("changed"); }
    /// Entities deleted.
    int64_t deleted() const { return int_field("deleted"); }
    /// The id the next new entity gets.
    int64_t next_id() const { return int_field("next_id"); }
    /// Warnings so far.
    std::vector<std::string> warnings() const { return strings("warnings"); }
};

/// Reply of Editor::save(), and EditResult::saved().
class SaveResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The file written ("" in EditResult::saved(), see EditResult::path()).
    std::string path() const { return str_field("path"); }
    /// Size of the file written.
    int64_t bytes() const { return int_field("bytes"); }
    /// Entities in the file.
    int64_t entities() const { return int_field("entities"); }
    /// Entities added.
    int64_t added() const { return int_field("added"); }
    /// Entities changed.
    int64_t changed() const { return int_field("changed"); }
    /// Entities deleted.
    int64_t deleted() const { return int_field("deleted"); }
    /// Warnings (empty when the reply has none).
    std::vector<std::string> warnings() const { return strings("warnings"); }
};

/// Reply of ifcnext::edit().
class EditResult : public JsonView {
public:
    using JsonView::JsonView;
    /// The file written.
    std::string path() const { return str_field("path"); }
    /// The reply of each operation, in order (a JSON array).
    const Json& results() const { return json["results"]; }
    /// What was saved.
    SaveResult saved() const { return SaveResult(json["saved"]); }
};

/// Reply of ifcnext::version().
class VersionInfo : public JsonView {
public:
    using JsonView::JsonView;
    /// C ABI version (1).
    int abi() const { return static_cast<int>(int_field("abi")); }
    /// Library version, e.g. "0.1.0".
    std::string version() const { return str_field("version"); }
    /// Objects that can be opened: open, open.stream, writer.new, editor.open.
    std::vector<std::string> objects() const { return strings("objects"); }
    /// Operations on a Model.
    std::vector<std::string> model_ops() const { return strings("model_ops"); }
    /// Operations on a Writer.
    std::vector<std::string> writer_ops() const { return strings("writer_ops"); }
    /// Operations on an Editor.
    std::vector<std::string> editor_ops() const { return strings("editor_ops"); }
    /// Stateless operations (version, create, edit, merge, clash, convert, validate, validate_check, log, diagnostics).
    std::vector<std::string> static_ops() const { return strings("static_ops"); }
};

/// One record of the library's log (ifcnext::log_records(), DiagnosticsReport::recent()).
class LogRecord : public JsonView {
public:
    using JsonView::JsonView;
    /// Sequence number: 1 for the first record of the process, then +1.
    int64_t seq() const { return int_field("seq"); }
    /// UTC time, e.g. "2026-12-11T09:30:00.123Z" (nullopt: no clock).
    std::optional<std::string> time() const { return opt_str("time"); }
    /// "error", "warn", "info", "debug" or "trace".
    std::string level() const { return str_field("level"); }
    /// The module that logged it ("ifcnext::op", "ifcnext::model", ...).
    std::string target() const { return str_field("target"); }
    /// The operation running when it was logged, e.g. "open" (nullopt: none).
    std::optional<std::string> op() const { return opt_str("op"); }
    /// The message (never file contents, credentials or URL query strings).
    std::string message() const { return str_field("message"); }
};

/// Reply of ifcnext::set_log() and ifcnext::stop_log_file(): where log records go.
class LogConfig : public JsonView {
public:
    using JsonView::JsonView;
    /// The level: off, error, warn, info, debug or trace.
    std::string level() const { return str_field("level"); }
    /// The file records are appended to (nullopt: none).
    std::optional<std::string> file() const { return opt_str("file"); }
    /// Whether records are printed on stderr (JSON field "stderr").
    bool to_stderr() const { return bool_field("stderr"); }
    /// Records kept in memory (the last 500).
    int64_t capacity() const { return int_field("capacity"); }
    /// Sequence number of the last record (0: none yet); pass it to ifcnext::log_records() to follow the log.
    int64_t seq() const { return int_field("seq"); }
};

/// The log configuration in a DiagnosticsReport.
class LogSettings : public JsonView {
public:
    using JsonView::JsonView;
    /// The level: off, error, warn, info, debug or trace.
    std::string level() const { return str_field("level"); }
    /// The file records are appended to (nullopt: none).
    std::optional<std::string> file() const { return opt_str("file"); }
    /// Whether records are printed on stderr (JSON field "stderr").
    bool to_stderr() const { return bool_field("stderr"); }
    /// Whether the library's own logger is installed (false: the host application's logger was first).
    bool installed() const { return bool_field("installed"); }
};

/// The platform the library was built for.
class TargetInfo : public JsonView {
public:
    using JsonView::JsonView;
    /// "windows", "linux", "macos", ...
    std::string os() const { return str_field("os"); }
    /// "x86_64", "aarch64", ...
    std::string arch() const { return str_field("arch"); }
    /// "windows" or "unix".
    std::string family() const { return str_field("family"); }
    /// 64 or 32.
    int pointer_width() const { return static_cast<int>(int_field("pointer_width")); }
};

/// Reply of ifcnext::diagnostics(): the report to attach to a bug report (it contains no model
/// contents or secrets).
class DiagnosticsReport : public JsonView {
public:
    using JsonView::JsonView;
    /// Library version, e.g. "0.1.0".
    std::string version() const { return str_field("version"); }
    /// C ABI version (1).
    int abi() const { return static_cast<int>(int_field("abi")); }
    /// The front end the library runs in ("c-abi" for this binding).
    std::string host() const { return str_field("host"); }
    /// The platform the library was built for.
    TargetInfo target() const { return TargetInfo(json["target"]); }
    /// "debug" or "release".
    std::string build() const { return str_field("build"); }
    /// Worker threads.
    int64_t threads() const { return int_field("threads"); }
    /// The log configuration.
    LogSettings log() const { return LogSettings(json["log"]); }
    /// Names (never values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables.
    std::vector<std::string> env() const { return strings("env"); }
    /// The last log records, oldest first.
    std::vector<LogRecord> recent() const {
        std::vector<LogRecord> out;
        for (const Json& r : json["recent"].values()) out.emplace_back(r);
        return out;
    }
    /// The last error logged, or nullopt.
    std::optional<LogRecord> last_error() const {
        const Json* e = json.find("last_error");
        if (e && e->is_object()) return LogRecord(*e);
        return std::nullopt;
    }
};

// ------------------------------------------------------------------ typed options

namespace detail {
inline Json to_value(const Json& v) { return v; }
inline Json to_value(const std::string& v) { return Json(v); }
inline Json to_value(bool v) { return Json(v); }
inline Json to_value(double v) { return Json(v); }
inline Json to_value(int64_t v) { return Json(v); }
template <class T, std::size_t N>
Json to_value(const std::array<T, N>& a);
template <class T>
Json to_value(const std::vector<T>& v);
template <class T>
Json to_value(const std::map<std::string, T>& m);
template <class T, std::size_t N>
Json to_value(const std::array<T, N>& a) {
    Json out = Json::array();
    for (const auto& x : a) out.push_back(to_value(x));
    return out;
}
template <class T>
Json to_value(const std::vector<T>& v) {
    Json out = Json::array();
    for (const auto& x : v) out.push_back(to_value(x));
    return out;
}
template <class T>
Json to_value(const std::map<std::string, T>& m) {
    Json out = Json::object();
    for (const auto& kv : m) out.set(kv.first, to_value(kv.second));
    return out;
}
// Sets o[key] when v has a value.
template <class T>
void put(Json& o, const char* key, const std::optional<T>& v) {
    if (v) o.set(key, to_value(*v));
}
inline void put_extra(Json& o, const std::map<std::string, Json>& extra) {
    for (const auto& kv : extra) o.set(kv.first, kv.second);
}
}  // namespace detail

/// Options of the Writer constructor and ifcnext::create(). Unset fields are left out;
/// `extra` adds any other request field by its JSON name.
struct WriterOptions {
    /// IfcProject name.
    std::optional<std::string> project;
    /// IfcSite name.
    std::optional<std::string> site;
    /// IfcBuilding name.
    std::optional<std::string> building;
    /// Author in the file header and owner history.
    std::optional<std::string> author;
    /// Organization in the file header and owner history.
    std::optional<std::string> organization;
    /// Application name in the owner history.
    std::optional<std::string> application;
    /// Application version.
    std::optional<std::string> application_version;
    /// File timestamp (Unix seconds); now when unset.
    std::optional<int64_t> timestamp;
    /// Seed for reproducible GlobalIds.
    std::optional<int64_t> seed;
    /// Stable key that gives the project the same GlobalId on every export.
    std::optional<std::string> project_key;
    /// More request fields by JSON name (e.g. "schema", "units", "overwrite").
    std::map<std::string, Json> extra;

    /// The options as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        detail::put(o, "project", project);
        detail::put(o, "site", site);
        detail::put(o, "building", building);
        detail::put(o, "author", author);
        detail::put(o, "organization", organization);
        detail::put(o, "application", application);
        detail::put(o, "application_version", application_version);
        detail::put(o, "timestamp", timestamp);
        detail::put(o, "seed", seed);
        detail::put(o, "project_key", project_key);
        detail::put_extra(o, extra);
        return o;
    }
};

/// Fields every element accepts (Building::element() and the building operations). Unset fields
/// are left out; `extra` adds any other request field by its JSON name.
struct ElementFields {
    /// Name (for a space: its number).
    std::optional<std::string> name;
    /// Description.
    std::optional<std::string> description;
    /// ObjectType.
    std::optional<std::string> object_type;
    /// Tag (e.g. a host id or mark).
    std::optional<std::string> tag;
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    std::optional<std::string> predefined_type;
    /// LongName (spaces).
    std::optional<std::string> long_name;
    /// GlobalId to use (22-char IFC form or a UUID).
    std::optional<std::string> guid;
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    std::optional<std::string> key;
    /// Storey name or id; the last storey added when unset.
    std::optional<Json> storey;
    /// Material name or id.
    std::optional<Json> material;
    /// Element type name or id (from Building::type()).
    std::optional<Json> type;
    /// Colour: "#RRGGBB" or "#RRGGBBAA".
    std::optional<std::string> color;
    /// Placement: {"origin":[x,y,z],"x_axis":[..],"z_axis":[..]} or a 16-number matrix.
    std::optional<Json> placement;
    /// Geometry items from Building::mesh() / Building::extrusion().
    std::optional<std::vector<int64_t>> items;
    /// Inline extrusions: {"profile","depth","position"?,"direction"?,"color"?}.
    std::optional<std::vector<Json>> extrusions;
    /// OverallHeight (doors, windows).
    std::optional<double> overall_height;
    /// OverallWidth (doors, windows).
    std::optional<double> overall_width;
    /// Attributes only this class has, by name, e.g. {{"NominalDiameter", 0.016}}.
    std::optional<std::map<std::string, Json>> attributes;
    /// Property sets: set name -> property name -> value, e.g. {{"Pset_WallCommon", {{"FireRating", "REI60"}}}}.
    std::optional<std::map<std::string, std::map<std::string, Json>>> psets;
    /// Quantity sets: set name -> quantity name -> value (type from the name, or {"type":"volume","value":2.4}).
    std::optional<std::map<std::string, std::map<std::string, Json>>> quantities;
    /// More request fields by JSON name (for options without a field here).
    std::map<std::string, Json> extra;

    /// The fields as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        write_fields(o);
        detail::put_extra(o, extra);
        return o;
    }
    /// Adds the element fields (not `extra`) to `o`; used by the derived options.
    void write_fields(Json& o) const {
        detail::put(o, "name", name);
        detail::put(o, "description", description);
        detail::put(o, "object_type", object_type);
        detail::put(o, "tag", tag);
        detail::put(o, "predefined_type", predefined_type);
        detail::put(o, "long_name", long_name);
        detail::put(o, "guid", guid);
        detail::put(o, "key", key);
        detail::put(o, "storey", storey);
        detail::put(o, "material", material);
        detail::put(o, "type", type);
        detail::put(o, "color", color);
        detail::put(o, "placement", placement);
        detail::put(o, "items", items);
        detail::put(o, "extrusions", extrusions);
        detail::put(o, "overall_height", overall_height);
        detail::put(o, "overall_width", overall_width);
        detail::put(o, "attributes", attributes);
        detail::put(o, "psets", psets);
        detail::put(o, "quantities", quantities);
    }
};

/// A door, window or bare opening in a wall (WallOptions::openings), e.g. {1000, 900, 2100}.
struct WallOpening {
    /// Distance along the wall from its start to the near edge of the opening.
    double offset = 0;
    /// Opening width.
    double width = 0;
    /// Opening height.
    double height = 0;
    /// Sill height above the wall base: 0 (default) makes a door, more makes a window.
    std::optional<double> sill;
    /// "door", "window" or "opening" (a bare hole); overrides the choice from `sill`.
    std::optional<std::string> kind;
    /// Name of the opening's door or window.
    std::optional<std::string> name;
    /// false for a bare hole, or element fields for the door / window (e.g. ElementFields{...}.to_json()).
    std::optional<Json> fill;
    /// More request fields by JSON name.
    std::map<std::string, Json> extra;

    /// The opening as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        o.set("offset", Json(offset));
        o.set("width", Json(width));
        o.set("height", Json(height));
        detail::put(o, "sill", sill);
        detail::put(o, "kind", kind);
        detail::put(o, "name", name);
        detail::put(o, "fill", fill);
        detail::put_extra(o, extra);
        return o;
    }
};

/// Options of Building::wall().
struct WallOptions : ElementFields {
    /// Base height above the storey.
    std::optional<double> base;
    /// Pset_WallCommon.IsExternal.
    std::optional<bool> external;
    /// Pset_WallCommon.LoadBearing.
    std::optional<bool> load_bearing;
    /// Extend the wall beyond its start point (e.g. half a thickness to close a corner).
    std::optional<double> extend_start;
    /// Extend the wall beyond its end point.
    std::optional<double> extend_end;
    /// Doors and windows, e.g. {{1000, 900, 2100}, {3500, 1200, 1200, 900}}.
    std::optional<std::vector<WallOpening>> openings;

    /// The options as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        write_fields(o);
        detail::put(o, "base", base);
        detail::put(o, "external", external);
        detail::put(o, "load_bearing", load_bearing);
        detail::put(o, "extend_start", extend_start);
        detail::put(o, "extend_end", extend_end);
        if (openings) {
            Json a = Json::array();
            for (const WallOpening& op : *openings) a.push_back(op.to_json());
            o.set("openings", std::move(a));
        }
        detail::put_extra(o, extra);
        return o;
    }
};

/// Options of Building::slab(): `rect` or `outline`.
struct SlabOptions : ElementFields {
    /// Rectangle [x0, y0, x1, y1].
    std::optional<std::array<double, 4>> rect;
    /// Outline [[x, y], ...] (instead of `rect`).
    std::optional<std::vector<std::array<double, 2>>> outline;
    /// Height of the top face above the storey (default 0).
    std::optional<double> elevation;
    /// Holes, each an outline [[x, y], ...].
    std::optional<std::vector<std::vector<std::array<double, 2>>>> holes;
    /// IFC class (JSON "class"): "IfcSlab" (default), "IfcRoof", "IfcCovering", ...
    std::optional<std::string> ifc_class;

    /// The options as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        write_fields(o);
        detail::put(o, "rect", rect);
        detail::put(o, "outline", outline);
        detail::put(o, "elevation", elevation);
        detail::put(o, "holes", holes);
        detail::put(o, "class", ifc_class);
        detail::put_extra(o, extra);
        return o;
    }
};

/// Options of Building::space(): `rect` or `outline`. ElementFields::name is the room number,
/// ElementFields::long_name the room name.
struct SpaceOptions : ElementFields {
    /// Rectangle [x0, y0, x1, y1].
    std::optional<std::array<double, 4>> rect;
    /// Outline [[x, y], ...] (instead of `rect`).
    std::optional<std::vector<std::array<double, 2>>> outline;
    /// Base height above the storey.
    std::optional<double> base;

    /// The options as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        write_fields(o);
        detail::put(o, "rect", rect);
        detail::put(o, "outline", outline);
        detail::put(o, "base", base);
        detail::put_extra(o, extra);
        return o;
    }
};

/// Options of Building::column(): `width` and `depth`, or `diameter`.
struct ColumnOptions : ElementFields {
    /// Section width (rectangular column).
    std::optional<double> width;
    /// Section depth (rectangular column).
    std::optional<double> depth;
    /// Diameter (round column).
    std::optional<double> diameter;
    /// Rotation in degrees.
    std::optional<double> rotation;
    /// Base height above the storey.
    std::optional<double> base;

    /// The options as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        write_fields(o);
        detail::put(o, "width", width);
        detail::put(o, "depth", depth);
        detail::put(o, "diameter", diameter);
        detail::put(o, "rotation", rotation);
        detail::put(o, "base", base);
        detail::put_extra(o, extra);
        return o;
    }
};

/// Options of Building::beam().
struct BeamOptions : ElementFields {
    /// Where the axis runs in the section: "center" (default), "top" or "bottom".
    std::optional<std::string> justify;

    /// The options as the JSON object the library receives.
    Json to_json() const {
        Json o = Json::object();
        write_fields(o);
        detail::put(o, "justify", justify);
        detail::put_extra(o, extra);
        return o;
    }
};

// ------------------------------------------------------------------ handles

/// One raw record of a stream: JSON text plus the binary side buffer.
struct Result {
    /// The JSON text.
    std::string json;
    /// The binary side buffer (empty for most operations).
    std::vector<uint8_t> bin;
};

namespace detail {
/// A native pointer shared by threads (the model of .NET's SafeHandle): every call holds a
/// Use while it runs; close() only marks it closed, and the native release runs when the
/// last Use ends, so closing on one thread never frees the object under a call on another.
template <class T>
class Native {
public:
    Native(T* p, void (*release)(T*)) : p_(p), release_(release) {}
    ~Native() {
        if (p_) release_(p_);
    }
    Native(const Native&) = delete;
    Native& operator=(const Native&) = delete;

    /// One call in flight: the pointer stays valid until the Use is destroyed.
    class Use {
    public:
        Use(Native* n, T* p) : n_(n), p_(p) {}
        ~Use() {
            if (n_) n_->done();
        }
        Use(Use&& o) noexcept : n_(o.n_), p_(o.p_) { o.n_ = nullptr; }
        Use(const Use&) = delete;
        Use& operator=(const Use&) = delete;
        Use& operator=(Use&&) = delete;
        /// The pointer (null once closed).
        T* get() const { return p_; }
        /// False once closed.
        explicit operator bool() const { return n_ != nullptr; }

    private:
        Native* n_;
        T* p_;
    };

    /// Starts a call; an empty Use once closed.
    Use use() {
        std::lock_guard<std::mutex> l(m_);
        if (closed_ || !p_) return Use(nullptr, nullptr);
        busy_++;
        return Use(this, p_);
    }

    /// Marks it closed; releases it now unless a call is in flight. Idempotent.
    void close() {
        T* p = nullptr;
        {
            std::lock_guard<std::mutex> l(m_);
            if (closed_) return;
            closed_ = true;
            if (busy_ == 0) std::swap(p, p_);
        }
        if (p) release_(p);
    }

    /// Whether close() was called.
    bool closed() const {
        std::lock_guard<std::mutex> l(m_);
        return closed_ || !p_;
    }

private:
    void done() {
        T* p = nullptr;
        {
            std::lock_guard<std::mutex> l(m_);
            if (--busy_ == 0 && closed_) std::swap(p, p_);
        }
        if (p) release_(p);
    }

    mutable std::mutex m_;
    T* p_;
    void (*release_)(T*);
    size_t busy_ = 0;
    bool closed_ = false;
};
}  // namespace detail

/// A lazy sequence of raw JSON records; use with range-for. close() may be called from
/// another thread (the reading thread then sees the end).
class Stream {
public:
    /// Takes ownership of an ABI stream.
    explicit Stream(struct ifcnext_stream* s) : s_(new detail::Native<struct ifcnext_stream>(s, &ifcnext_stream_close)) {}

    /// Next record into `out`; false at the end (or once closed). Throws on error.
    bool next(Result& out) {
        if (!s_) return false;
        detail::Buf j, b;
        int32_t st;
        {
            auto u = s_->use();
            if (!u) return false;
            st = ifcnext_next(u.get(), &j.b, &b.b);
        }
        if (st == IFCNEXT_END) {
            s_->close();
            return false;
        }
        detail::check(st, j.str());
        out.json = j.str();
        out.bin = b.vec();
        return true;
    }

    /// Stops the stream early and releases it; safe to call twice, and from another thread.
    void close() {
        if (s_) s_->close();
    }

    /// Input iterator over the records (JSON text).
    class iterator {
    public:
        iterator() = default;
        /// Starts reading `s`.
        explicit iterator(Stream* s) : s_(s) { ++*this; }
        /// The current record's JSON text.
        const std::string& operator*() const { return cur_.json; }
        /// The current record with its binary buffer.
        const Result& record() const { return cur_; }
        /// Reads the next record.
        iterator& operator++() {
            if (!s_->next(cur_)) s_ = nullptr;
            return *this;
        }
        /// True until the end.
        bool operator!=(const iterator& o) const { return s_ != o.s_; }

    private:
        Stream* s_ = nullptr;
        Result cur_;
    };
    /// Iterator to the first record.
    iterator begin() { return iterator(this); }
    /// The end iterator.
    iterator end() { return iterator(); }

private:
    std::unique_ptr<detail::Native<struct ifcnext_stream>> s_;
};

/// A lazy sequence of typed records (ElementRecord, EntityRecord); use with range-for.
/// Each record is also its JSON text, so `for (const std::string& rec : ...)` still works.
template <class T>
class Records {
public:
    /// Wraps a raw stream.
    explicit Records(Stream s) : s_(std::move(s)) {}

    /// Input iterator over the records.
    class iterator {
    public:
        iterator() = default;
        /// Starts reading `s`.
        explicit iterator(Stream* s) : s_(s) { ++*this; }
        /// The current record.
        const T& operator*() const { return cur_; }
        /// The current record.
        const T* operator->() const { return &cur_; }
        /// Reads the next record.
        iterator& operator++() {
            Result r;
            if (s_ && s_->next(r)) cur_ = T(std::move(r.json));
            else s_ = nullptr;
            return *this;
        }
        /// True at the same position.
        bool operator==(const iterator& o) const { return s_ == o.s_; }
        /// True until the end.
        bool operator!=(const iterator& o) const { return s_ != o.s_; }

    private:
        Stream* s_ = nullptr;
        T cur_;
    };
    /// Iterator to the first record.
    iterator begin() { return iterator(&s_); }
    /// The end iterator.
    iterator end() { return iterator(); }
    /// The underlying raw stream.
    Stream& raw() { return s_; }

private:
    Stream s_;
};

/// Any ABI object (a model, a writer, ...). Move-only; closed on destruction. Its methods
/// may be called from several threads, and close() may run while other calls are in flight
/// (the object is released when the last of them returns; later calls throw "closed").
class Handle {
public:
    /// Opens an ABI object from a JSON request such as {"op":"open","path":"model.ifc"}.
    explicit Handle(const std::string& request) {
        ifcnext_handle* h = nullptr;
        detail::Buf j;
        int32_t st = ifcnext_new(request.c_str(), &h, &j.b);
        detail::check(st, j.str());
        h_.reset(new detail::Native<ifcnext_handle>(h, &ifcnext_close));
        description_ = j.str();
    }

    /// Runs one operation (a JSON request); returns the JSON reply plus the binary side buffer.
    Result call_raw(const std::string& request, const uint8_t* in = nullptr, size_t in_len = 0) const {
        detail::Buf j, b;
        int32_t st;
        {
            auto u = live();
            st = ifcnext_call(u.get(), request.c_str(), in, in_len, &j.b, &b.b);
        }
        detail::check(st, j.str());
        return {j.str(), b.vec()};
    }
    /// Runs one operation (a JSON request such as {"op":"info"}); returns the JSON reply text.
    std::string call(const std::string& request) const { return call_raw(request).json; }

    /// Runs a streaming operation; the request is validated now (errors throw here).
    Stream stream(const std::string& request, const uint8_t* in = nullptr, size_t in_len = 0) const {
        struct ifcnext_stream* s = nullptr;
        detail::Buf j;
        int32_t st;
        {
            auto u = live();
            st = ifcnext_stream(u.get(), request.c_str(), in, in_len, &s, &j.b);
        }
        detail::check(st, j.str());
        return Stream(s);
    }

    /// The JSON the library returned when the object was opened (kind, schema, ...).
    const std::string& description() const { return description_; }
    /// Closes the object now (also done by the destructor); safe to call twice, and while
    /// other threads are in a call.
    void close() {
        if (h_) h_->close();
    }
    /// Whether close() was called (or the handle was moved from).
    bool closed() const { return !h_ || h_->closed(); }

protected:
    void set_description(std::string d) { description_ = std::move(d); }

private:
    // a NULL handle would run the request as a stateless operation: closed is an error
    detail::Native<ifcnext_handle>::Use live() const {
        if (!h_) throw Error("closed", "handle is closed");
        auto u = h_->use();
        if (!u) throw Error("closed", "handle is closed");
        return u;
    }

    std::unique_ptr<detail::Native<ifcnext_handle>> h_;
    std::string description_;
};

/// A read-only IFC model (STEP, .ifc), memory-mapped. It can also be read from memory or
/// from any stream (S3, Azure Blob, HTTP, ...): open_bytes, open_stream and ModelLoader.
class Model : public Handle {
public:
    /// Opens an IFC file (.ifc, or .ifc.gz); throws Error when it cannot be read.
    explicit Model(const std::string& path) : Handle("{\"op\":\"open\",\"path\":" + detail::quote(path) + "}") {}

    /// Opens an IFC model held in memory (plain or gzip), with no file on disk.
    /// @param name What description()'s "path" shows, e.g. the object's URL.
    static Model open_bytes(const void* data, size_t len, const std::string& name = "");
    /// Opens an IFC model held in memory (plain or gzip).
    static Model open_bytes(const std::vector<uint8_t>& data, const std::string& name = "") {
        return open_bytes(data.data(), data.size(), name);
    }
    /// Opens an IFC model from a stream (plain or gzip), read 1 MB at a time: an std::ifstream,
    /// the AWS SDK's GetObject body, ... For callback-style downloads (libcurl, Azure's
    /// BodyStream) use ModelLoader.
    /// @param size Bytes expected (e.g. Content-Length), so memory is reserved once; -1 if unknown.
    static Model open_stream(std::istream& in, int64_t size = -1, const std::string& name = "");

    /// Schema, entity count, file size and the number of entities of each IFC type.
    ModelInfo info() const { return ModelInfo(call(R"({"op":"info"})")); }

    /// Counts elements; answered from the index when there are no filters.
    /// @param types_json IFC classes as a JSON array text such as R"(["IfcWall","IfcDoor"])"; "" for all.
    /// @param where_json Filters (all must match) as a JSON array text, e.g.
    ///        R"(["Pset_WallCommon.IsExternal=true","storey=Level 1"])"; "" for none.
    int64_t count(const std::string& types_json = "", const std::string& where_json = "") const {
        std::string r = "{\"op\":\"count\"";
        if (!types_json.empty()) r += ",\"types\":" + types_json;
        if (!where_json.empty()) r += ",\"where\":" + where_json;
        auto js = call(r + "}");
        return std::stoll(js.substr(js.find(':') + 1));
    }

    /// Raw entity records by STEP id (#12 is 12) as a JSON array text; a missing id gives null.
    /// See get_entity() for a typed record.
    std::string get(const std::vector<uint64_t>& ids) const {
        std::string r = R"({"op":"get","ids":[)";
        for (size_t i = 0; i < ids.size(); i++) r += (i ? "," : "") + std::to_string(ids[i]);
        return call(r + "]}");
    }

    /// One entity by STEP id (#12 is 12), or nullopt when there is none.
    std::optional<EntityRecord> get_entity(uint64_t id) const {
        Json r = Json::parse(get({id}));
        const Json& e = r[size_t{0}];
        if (!e.is_object()) return std::nullopt;
        return EntityRecord(e);
    }

    /// Elements (products with a GlobalId) as a lazy sequence; the request is validated now.
    /// @param types_json IFC classes as a JSON array text, e.g. R"(["IfcWall"])"; "" for all.
    /// @param where_json Filters as a JSON array text, as for count(); "" for none.
    /// @param select_json Fields to return as a JSON array text: id, guid, type, name, storey, container,
    ///        props, or one property as "Pset.Name" (read it with ElementRecord::value()); "" for the default.
    /// @param limit Stop after this many records.
    Records<ElementRecord> elements(const std::string& types_json = "", const std::string& where_json = "",
                                    const std::string& select_json = "", std::optional<int64_t> limit = std::nullopt) const {
        std::string r = "{\"op\":\"elements\"";
        if (!types_json.empty()) r += ",\"types\":" + types_json;
        if (!where_json.empty()) r += ",\"where\":" + where_json;
        if (!select_json.empty()) r += ",\"select\":" + select_json;
        if (limit) r += ",\"limit\":" + std::to_string(*limit);
        return Records<ElementRecord>(stream(r + "}"));
    }

    /// Every entity of one IFC type (or all), as a lazy sequence of raw records.
    /// @param type An IFC type such as "IfcCartesianPoint"; "" for every entity.
    Records<EntityRecord> entities(const std::string& type = "") const {
        std::string r = "{\"op\":\"entities\"";
        if (!type.empty()) r += ",\"type\":" + detail::quote(type);
        return Records<EntityRecord>(stream(r + "}"));
    }

    /// Counts (and sums) elements grouped by fields, like SQL GROUP BY.
    /// @param by Grouping fields: storey, type, name, or a property "Pset.Name".
    /// @param types IFC classes to include; empty for all.
    /// @param where Filters, as for count(); empty for none.
    /// @param sum Numeric properties to add up per group, e.g. "Qto_WallBaseQuantities.NetVolume".
    GroupResult group(const std::vector<std::string>& by, const std::vector<std::string>& types = {},
                      const std::vector<std::string>& where = {}, const std::vector<std::string>& sum = {}) const {
        std::string r = "{\"op\":\"group\",\"by\":" + detail::string_array(by);
        if (!types.empty()) r += ",\"types\":" + detail::string_array(types);
        if (!where.empty()) r += ",\"where\":" + detail::string_array(where);
        if (!sum.empty()) r += ",\"sum\":" + detail::string_array(sum);
        return GroupResult(call(r + "}"));
    }

    /// The spatial structure: project, site, building, storeys, spaces and the elements in them.
    /// One root per IfcProject; each object appears once.
    std::vector<TreeNode> tree() const {
        JsonView reply(call("{\"op\":\"tree\"}"));
        std::vector<TreeNode> out;
        for (const Json& n : reply.json.values()) out.emplace_back(n);
        return out;
    }

    /// The project's units, and the unit of each property field that has one (the unit named on
    /// the property, else the project's unit of the value's kind).
    /// @param fields "Pset.Property" names, as for elements() select; empty for none.
    UnitsResult units(const std::vector<std::string>& fields = {}) const {
        return UnitsResult(call("{\"op\":\"units\",\"fields\":" + detail::string_array(fields) + "}"));
    }

    /// Runs clash tests on this model alone (ifcnext::clash() checks several files together).
    /// @param tests The tests as a JSON array text, e.g. R"([{"kind":"hard"},{"kind":"clearance","tolerance":0.05}])";
    ///        each is {"kind": "hard"|"clearance"|"duplicate", "tolerance"?, "a"?, "b"?, "ignore"?, "limit"?, "name"?}.
    /// @param name The model's name in the report; "" for the file name without .ifc.
    ClashReport clash(const std::string& tests, const std::string& name = "") const {
        std::string r = "{\"op\":\"clash\",\"tests\":" + tests;
        if (!name.empty()) r += ",\"name\":" + detail::quote(name);
        return ClashReport(call(r + "}"));
    }

    /// Converts this model to another format, written to `output` (its extension gives the format
    /// unless options has "format"): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb),
    /// a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
    /// @param output The file to write.
    /// @param options JSON object text: format, overwrite, types, where, tables, wide, select, properties,
    ///        activities, exclude, openings, segments, y_up, center, split_mb, embed,
    ///        for_excel (see docs/ABI.md, "convert").
    ConvertReport convert(const std::string& output, const std::string& options = "{}") const {
        return ConvertReport(call(detail::merge_last("{\"op\":\"convert\"", options, ",\"output\":" + detail::quote(output))));
    }

    /// Converts this model to bytes in memory (every format but obj and duckdb).
    /// @param format csv, tsv, json, ndjson, xlsx, sqlite, parquet, xer, stl, glb, gltf or usd.
    /// @param options As for convert(), without "output".
    ConvertedBytes convert_bytes(const std::string& format, const std::string& options = "{}") const {
        // "output": null: bytes, even if options has an output
        Result r = call_raw(detail::merge_last("{\"op\":\"convert\"", options, ",\"format\":" + detail::quote(format) + ",\"output\":null"));
        return ConvertedBytes{std::move(r.bin), ConvertReport(r.json)};
    }

    /// Checks this model's data against rules: formulas over an element's attributes, properties and
    /// relations, with regular expressions. A missing value is null, and a check that reads null counts
    /// as "missing", not as passed.
    /// @param rules JSON text (a list of rules: "TYPES: FORMULA" strings or {types, where, if, check, message,
    ///        severity, id, name} objects; or a rule set {"name", "rules"}), an IDS file, a CSV check table, or one formula per line.
    /// @param options JSON object text: max_failures, values, ids, only, severity, format ("json", "csv" or
    ///        "text"; then the report has only ok() and formatted()).
    /// @throws Error "bad_request" for a rule that does not compile (the message shows where).
    ValidationReport validate(const std::string& rules, const std::string& options = "{}") const {
        return ValidationReport(call(detail::merge_last("{\"op\":\"validate\"", options, ",\"rules\":" + detail::quote(rules))));
    }

    /// The value of a formula on each element of `types` / `where` (or once, with id 0, for a model formula).
    /// @param limit At most this many values (default 100).
    std::vector<EvaluatedValue> evaluate(const std::string& formula, const std::vector<std::string>& types = {},
                                         const std::vector<std::string>& where = {}, std::optional<int64_t> limit = std::nullopt) const {
        std::string r = "{\"op\":\"evaluate\",\"formula\":" + detail::quote(formula) + ",\"types\":" + detail::string_array(types) +
                        ",\"where\":" + detail::string_array(where);
        if (limit) r += ",\"limit\":" + std::to_string(*limit);
        JsonView reply(call(r + "}"));
        std::vector<EvaluatedValue> out;
        for (const Json& v : reply["values"].values()) out.emplace_back(v);
        return out;
    }
private:
    friend class ModelLoader;
    struct Loading {};
    Model(Loading, const std::string& request) : Handle(request) {}
};

/// Builds a Model from pieces pushed as they arrive (plain or gzip): from a download callback
/// (libcurl's write function, Azure's BodyStream::Read, ...), a socket, a pipe. Only the
/// engine keeps the bytes; each piece can be reused once append() returns.
///
///   ifcnext::ModelLoader loader(content_length, "s3://models/tower.ifc");
///   while ((n = read_some(buf, sizeof buf)) > 0) loader.append(buf, n);
///   ifcnext::Model m = loader.finish();
class ModelLoader {
public:
    /// @param size Bytes expected (e.g. Content-Length), so memory is reserved once; -1 if unknown.
    /// @param name What the model's description() "path" shows, e.g. the object's URL.
    explicit ModelLoader(int64_t size = -1, const std::string& name = "")
        : m_(Model(Model::Loading{}, request(size, name))) {}

    /// Adds the next piece of the file.
    void append(const void* data, size_t len) {
        if (!m_) throw Error("closed", "the loader has finished");
        if (len) m_->call_raw(R"({"op":"append"})", static_cast<const uint8_t*>(data), len);
    }

    /// Indexes the whole file and returns the model; the loader cannot be used after this.
    Model finish() {
        if (!m_) throw Error("closed", "the loader has finished");
        Model m = std::move(*m_);
        m_.reset();
        m.set_description(m.call(R"({"op":"finish"})"));
        return m;
    }

private:
    static std::string request(int64_t size, const std::string& name) {
        std::string r = "{\"op\":\"open.stream\"";
        if (size >= 0) r += ",\"size\":" + std::to_string(size);
        if (!name.empty()) r += ",\"name\":" + detail::quote(name);
        return r + "}";
    }
    std::optional<Model> m_;
};

inline Model Model::open_bytes(const void* data, size_t len, const std::string& name) {
    ModelLoader l(static_cast<int64_t>(len), name);
    l.append(data, len);
    return l.finish();
}

inline Model Model::open_stream(std::istream& in, int64_t size, const std::string& name) {
    ModelLoader l(size, name);
    std::vector<char> buf(1 << 20);
    while (in) {
        in.read(buf.data(), static_cast<std::streamsize>(buf.size()));
        l.append(buf.data(), static_cast<size_t>(in.gcount()));
    }
    if (in.bad()) throw Error("io", "reading the stream failed");
    return l.finish();
}

/// The building operations shared by Writer and Editor. `fields` are extra request fields as JSON
/// object text (name, material, type, color, psets, quantities, key, openings, ...), see docs/ABI.md
/// (Writer); the overloads taking WallOptions, SlabOptions, ... are the typed form. Lengths are in
/// `units`; heights (base, elevation, sill, z of beam/box) are relative to the storey; building
/// operations use the last storey unless "storey" names another.
class Building : public Handle {
public:
    /// Any writer operation: {"op":name, ...fields}; returns the JSON reply.
    std::string op(const std::string& name, const std::string& fields = "{}") const {
        return call(detail::merge("{\"op\":" + detail::quote(name), fields));
    }

    /// A storey (IfcBuildingStorey); the same name returns the existing one.
    /// @param name Storey name, e.g. "Level 1".
    /// @param elevation Elevation of its floor.
    /// @param fields Extra fields as JSON object text: long_name, guid, key, psets.
    /// @return The storey id.
    int64_t storey(const std::string& name, double elevation = 0, const std::string& fields = "{}") const {
        return detail::integer(call(detail::merge("{\"op\":\"storey\",\"name\":" + detail::quote(name) + ",\"elevation\":" + detail::num(elevation), fields)), "id");
    }
    /// A material; the same name returns the existing one.
    /// @param name Material name, e.g. "Concrete".
    /// @param color "#RRGGBB" or "#RRGGBBAA"; "" for none.
    /// @param fields Extra fields as JSON object text: category.
    /// @return The material id.
    int64_t material(const std::string& name, const std::string& color = "", const std::string& fields = "{}") const {
        std::string h = "{\"op\":\"material\",\"name\":" + detail::quote(name);
        if (!color.empty()) h += ",\"color\":" + detail::quote(color);
        return detail::integer(call(detail::merge(h, fields)), "id");
    }
    /// An element type (IfcWallType, IfcDoorType, ...) that elements can reference by id or name.
    /// @param ifc_class "IfcWall" or "IfcWallType".
    /// @param name Type name.
    /// @param fields Extra fields as JSON object text: predefined_type, element_type, tag, material, psets, guid, key.
    /// @return The type id.
    int64_t type(const std::string& ifc_class, const std::string& name, const std::string& fields = "{}") const {
        return detail::integer(call(detail::merge("{\"op\":\"type\",\"class\":" + detail::quote(ifc_class) + ",\"name\":" + detail::quote(name), fields)), "id");
    }
    /// A triangle mesh that elements can use as geometry (ElementFields::items), sent as binary input.
    /// @param positions Flat x,y,z coordinates.
    /// @param indices 0-based triangle indices, three per triangle.
    /// @param fields Extra fields as JSON object text: color.
    /// @return The geometry item id.
    int64_t mesh(const std::vector<double>& positions, const std::vector<uint32_t>& indices, const std::string& fields = "{}") const {
        std::vector<uint8_t> bin(positions.size() * 8 + indices.size() * 4);
        for (size_t i = 0; i < positions.size(); i++) le(&bin[i * 8], positions[i]);
        for (size_t i = 0; i < indices.size(); i++) le32(&bin[positions.size() * 8 + i * 4], indices[i]);
        auto r = call_raw(detail::merge("{\"op\":\"mesh\",\"vertices\":" + std::to_string(positions.size() / 3) + ",\"triangles\":" + std::to_string(indices.size() / 3), fields), bin.data(), bin.size());
        return detail::integer(r.json, "item");
    }
    /// An extruded profile that elements can use as geometry.
    /// @param profile JSON text such as R"({"type":"rectangle","x":1,"y":0.2})", {"type":"circle","radius":0.2}
    ///        or {"type":"polygon","points":[[0,0],...]}.
    /// @param depth Extrusion length.
    /// @param fields Extra fields as JSON object text: position, direction, color.
    /// @return The geometry item id.
    int64_t extrusion(const std::string& profile, double depth, const std::string& fields = "{}") const {
        return detail::integer(call(detail::merge("{\"op\":\"extrusion\",\"profile\":" + profile + ",\"depth\":" + detail::num(depth), fields)), "item");
    }
    /// Any element in world coordinates (items, extrusions, placement, openings, ...).
    /// @param ifc_class IFC class, e.g. "IfcWall", "IfcFurniture"; unknown classes become IfcBuildingElementProxy with a warning.
    /// @param fields Request fields as JSON object text.
    ElementResult element(const std::string& ifc_class, const std::string& fields = "{}") const {
        return ElementResult(call(detail::merge("{\"op\":\"element\",\"class\":" + detail::quote(ifc_class), fields)));
    }
    /// Any element in world coordinates, with typed fields.
    ElementResult element(const std::string& ifc_class, const ElementFields& fields) const {
        return element(ifc_class, fields.to_json().dump());
    }
    /// Cuts an opening into `host`; "fill" (in `fields`) is an element id or an element request.
    /// @return The opening id and its filling, if any.
    OpeningRef opening(int64_t host, const std::string& fields) const {
        return OpeningRef(call(detail::merge("{\"op\":\"opening\",\"host\":" + std::to_string(host), fields)));
    }
    /// A property set or element quantity on an element (id), storey name, "project", "site" or "building".
    /// @param fields JSON object text: {"properties":{...}} or {"quantities":{...}}.
    /// @return The JSON reply {"id"} (null id when the set was empty).
    std::string pset(int64_t element, const std::string& name, const std::string& fields) const {
        return call(detail::merge("{\"op\":\"pset\",\"element\":" + std::to_string(element) + ",\"name\":" + detail::quote(name), fields));
    }
    /// A straight wall from `start` to `end`, with doors and windows, base quantities and Pset_WallCommon.
    /// @param start Plan point [x, y].
    /// @param end Plan point [x, y].
    /// @param thickness Wall thickness.
    /// @param height Wall height.
    /// @param fields JSON object text: openings [{offset,width,height,sill?,kind?,name?,fill?}], external, base, material, ...
    ElementResult wall(std::array<double, 2> start, std::array<double, 2> end, double thickness, double height, const std::string& fields = "{}") const {
        return ElementResult(call(detail::merge("{\"op\":\"wall\",\"start\":" + detail::arr(start) + ",\"end\":" + detail::arr(end) + ",\"thickness\":" + detail::num(thickness) + ",\"height\":" + detail::num(height), fields)));
    }
    /// A straight wall with typed options (see WallOptions).
    ElementResult wall(std::array<double, 2> start, std::array<double, 2> end, double thickness, double height, const WallOptions& options) const {
        return wall(start, end, thickness, height, options.to_json().dump());
    }
    /// A slab (or IfcRoof, IfcCovering, ...) from a rectangle or outline; its top is at "elevation".
    /// @param thickness Slab thickness.
    /// @param fields JSON object text: rect [x0,y0,x1,y1] or outline [[x,y],...], elevation, holes, class.
    ElementResult slab(double thickness, const std::string& fields) const {
        return ElementResult(call(detail::merge("{\"op\":\"slab\",\"thickness\":" + detail::num(thickness), fields)));
    }
    /// A slab with typed options (see SlabOptions).
    ElementResult slab(double thickness, const SlabOptions& options) const { return slab(thickness, options.to_json().dump()); }
    /// A space (room, IfcSpace) from a rectangle or outline.
    /// @param height Space height.
    /// @param fields JSON object text: rect or outline, name (room number), long_name, base.
    ElementResult space(double height, const std::string& fields) const {
        return ElementResult(call(detail::merge("{\"op\":\"space\",\"height\":" + detail::num(height), fields)));
    }
    /// A space with typed options (see SpaceOptions).
    ElementResult space(double height, const SpaceOptions& options) const { return space(height, options.to_json().dump()); }
    /// A column at a plan point: rectangular (width, depth) or round (diameter).
    /// @param at Plan point [x, y].
    /// @param height Column height.
    /// @param fields JSON object text: width / depth, or diameter; rotation (degrees); base.
    ElementResult column(std::array<double, 2> at, double height, const std::string& fields) const {
        return ElementResult(call(detail::merge("{\"op\":\"column\",\"at\":" + detail::arr(at) + ",\"height\":" + detail::num(height), fields)));
    }
    /// A column with typed options (see ColumnOptions).
    ElementResult column(std::array<double, 2> at, double height, const ColumnOptions& options) const {
        return column(at, height, options.to_json().dump());
    }
    /// A beam between two 3D points (z relative to the storey).
    /// @param start [x, y, z].
    /// @param end [x, y, z].
    /// @param width Section width.
    /// @param height Section height.
    /// @param fields JSON object text: justify (center, top, bottom) and element fields.
    ElementResult beam(std::array<double, 3> start, std::array<double, 3> end, double width, double height, const std::string& fields = "{}") const {
        return ElementResult(call(detail::merge("{\"op\":\"beam\",\"start\":" + detail::arr(start) + ",\"end\":" + detail::arr(end) + ",\"width\":" + detail::num(width) + ",\"height\":" + detail::num(height), fields)));
    }
    /// A beam with typed options (see BeamOptions).
    ElementResult beam(std::array<double, 3> start, std::array<double, 3> end, double width, double height, const BeamOptions& options) const {
        return beam(start, end, width, height, options.to_json().dump());
    }
    /// A box-shaped element (furniture, equipment, ...) from its min and max corners.
    /// @param ifc_class IFC class, e.g. "IfcFurniture", "IfcSanitaryTerminal".
    /// @param min [x, y, z].
    /// @param max [x, y, z].
    /// @param fields Element fields as JSON object text.
    ElementResult box(const std::string& ifc_class, std::array<double, 3> min, std::array<double, 3> max, const std::string& fields = "{}") const {
        return ElementResult(call(detail::merge("{\"op\":\"box\",\"class\":" + detail::quote(ifc_class) + ",\"min\":" + detail::arr(min) + ",\"max\":" + detail::arr(max), fields)));
    }
    /// A box-shaped element with typed element fields.
    ElementResult box(const std::string& ifc_class, std::array<double, 3> min, std::array<double, 3> max, const ElementFields& fields) const {
        return box(ifc_class, min, max, fields.to_json().dump());
    }

protected:
    /// Opens the ABI object.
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

/// Creates an IFC file. Every method writes at once; finish() (or the destructor) completes the file.
/// A destructor that runs while an exception unwinds the stack does not finish it: the writer is
/// released and no file appears at the path (as after abort()).
class Writer : public Building {
public:
    /// Starts a new IFC file.
    /// @param path Output .ifc path.
    /// @param options JSON object text, e.g. R"({"schema":"IFC4","units":"mm","project":"Flat"})".
    explicit Writer(const std::string& path, const std::string& options = "{}")
        : Building(detail::merge("{\"op\":\"writer.new\",\"path\":" + detail::quote(path), options)) {}
    /// Starts a new IFC file with typed options.
    /// @param path Output .ifc path.
    /// @param options Project, author, seed, ...
    /// @param schema "IFC4", "IFC2X3" or "IFC4X3"; "" for the default (IFC4).
    /// @param units Length unit of every coordinate: m, cm, mm, ft, in; "" for the default (m).
    Writer(const std::string& path, const WriterOptions& options, const std::string& schema = "", const std::string& units = "")
        : Writer(path, request_fields(options, schema, units)) {}
    /// Moves the writer (the moved-from one no longer finishes the file).
    Writer(Writer&& o) noexcept
        : Building(std::move(o)), finished_(o.finished_), released_(o.released_), uncaught_(o.uncaught_), summary_(std::move(o.summary_)) {
        o.finished_ = true;
    }
    Writer& operator=(Writer&&) = delete;
    /// Finishes the file if finish(), close() or abort() was not called, unless the destructor
    /// runs during stack unwinding (an exception is leaving the writer's scope): then the writer
    /// is only released and no (partial) file appears. A destructor cannot throw, so a failure to
    /// finish here is lost: call finish() or close() to see it.
    ~Writer() {
        if (!finished_ && !released_ && std::uncaught_exceptions() <= uncaught_) {
            try { finish(); } catch (...) {}  // the native close below releases the writer either way
        }
    }

    /// Releases the writer without finishing it: no file appears at the path (unless finish()
    /// already succeeded). Later operations throw Error("closed").
    void abort() {
        released_ = true;
        Handle::close();
    }

    /// Completes the file; returns the summary (counts and warnings). Later operations fail.
    /// Throws Error when the file cannot be completed (e.g. code "io").
    WriteSummary finish() {
        if (!finished_) {
            WriteSummary s(call(R"({"op":"finish"})"));
            if (s.json["error"].is_object())
                throw Error(s.json["error"]["code"].is_string() ? s.json["error"]["code"].as_string() : "error",
                            s.json["error"]["message"].as_string());
            summary_ = std::move(s);
            finished_ = true;
        }
        return summary_;
    }

    /// Finishes the file (if not done yet) and releases the writer. Throws Error when the file
    /// cannot be completed; the writer is released either way.
    void close() {
        if (!finished_) {
            try {
                finish();
            } catch (...) {
                finished_ = true;  // released: the destructor must not try again
                Handle::close();
                throw;
            }
        }
        Handle::close();
    }

private:
    static std::string request_fields(const WriterOptions& options, const std::string& schema, const std::string& units) {
        Json o = options.to_json();
        if (!schema.empty()) o.set("schema", Json(schema));
        if (!units.empty()) o.set("units", Json(units));
        return o.dump();
    }

    bool finished_ = false;
    bool released_ = false;
    int uncaught_ = std::uncaught_exceptions();  // exceptions in flight when the writer was made
    WriteSummary summary_;
};

/// Edits an existing IFC file: change attributes, properties and quantities, delete elements, add
/// new ones with the building operations (storey-local coordinates, in the file's units). Nothing
/// is written until save(); with no path, save() replaces the file in place (atomically). Elements
/// are entity ids; the string overloads take a GlobalId. Values are JSON text
/// (R"("Floor")", "true", "3.5", "null" to clear).
class Editor : public Building {
public:
    /// Opens an IFC file for editing (nothing is loaded into memory).
    explicit Editor(const std::string& path) : Building("{\"op\":\"editor.open\",\"path\":" + detail::quote(path) + "}") {}

    /// Sets one attribute of an entity.
    /// @param id Entity id.
    /// @param attribute Name, Description, ObjectType, Tag, LongName, PredefinedType, ...
    /// @param value_json New value as JSON text; "null" clears it.
    AttributeResult set_attribute(int64_t id, const std::string& attribute, const std::string& value_json) const {
        return AttributeResult(call("{\"op\":\"set_attribute\",\"id\":" + std::to_string(id) + ",\"attribute\":" + detail::quote(attribute) + ",\"value\":" + value_json + "}"));
    }
    /// Sets several attributes of an entity at once.
    /// @param attributes_json JSON object text, e.g. R"({"Name":"W1","Description":null})".
    AttributeResult set_attributes(int64_t id, const std::string& attributes_json) const {
        return AttributeResult(call("{\"op\":\"set_attribute\",\"id\":" + std::to_string(id) + ",\"attributes\":" + attributes_json + "}"));
    }
    /// Changes or adds a property (the set is created when missing); "null" removes it.
    /// @param element Element id.
    /// @param pset Property set name, e.g. "Pset_WallCommon".
    /// @param name Property name, e.g. "FireRating".
    /// @param value_json Value as JSON text: R"("REI60")", "true", "2.5" or R"({"type":"IfcLabel","value":"x"})".
    PropertySetResult set_property(int64_t element, const std::string& pset, const std::string& name, const std::string& value_json) const {
        return PropertySetResult(set_property(std::to_string(element), pset, name, value_json, 0), "pset");
    }
    /// Changes or adds a property of the element with this GlobalId.
    PropertySetResult set_property(const std::string& global_id, const std::string& pset, const std::string& name, const std::string& value_json) const {
        return PropertySetResult(set_property(detail::quote(global_id), pset, name, value_json, 0), "pset");
    }
    /// Changes or adds several properties of one set.
    /// @param properties_json JSON object text, e.g. R"({"IsExternal":true,"FireRating":"EI60"})".
    PropertySetResult set_properties(int64_t element, const std::string& pset, const std::string& properties_json) const {
        return PropertySetResult(call("{\"op\":\"set_property\",\"element\":" + std::to_string(element) + ",\"pset\":" + detail::quote(pset) + ",\"properties\":" + properties_json + "}"), "pset");
    }
    /// Changes or adds a quantity (the element quantity set is created when missing).
    /// @param element Element id.
    /// @param qto Quantity set name, e.g. "Qto_WallBaseQuantities".
    /// @param name Quantity name, e.g. "NetVolume".
    /// @param value The value.
    /// @param kind "" (from the existing quantity or the name), "length", "area", "volume", "count", "weight" or "time".
    PropertySetResult set_quantity(int64_t element, const std::string& qto, const std::string& name, double value, const std::string& kind = "") const {
        std::string r = "{\"op\":\"set_quantity\",\"element\":" + std::to_string(element) + ",\"qto\":" + detail::quote(qto) + ",\"name\":" + detail::quote(name) + ",\"value\":" + detail::num(value);
        if (!kind.empty()) r += ",\"kind\":" + detail::quote(kind);
        return PropertySetResult(call(r + "}"), "qto");
    }
    /// Changes or adds several quantities of one set.
    /// @param quantities_json JSON object text: {"NetArea":12.5} or {"Count":{"type":"count","value":3}}.
    PropertySetResult set_quantities(int64_t element, const std::string& qto, const std::string& quantities_json) const {
        return PropertySetResult(call("{\"op\":\"set_quantity\",\"element\":" + std::to_string(element) + ",\"qto\":" + detail::quote(qto) + ",\"quantities\":" + quantities_json + "}"), "qto");
    }
    /// Deletes the elements with what only they use (openings, fillings, placements, geometry,
    /// relationships) and cleans up the relationships and property sets that pointed at them.
    DeleteResult delete_elements(const std::vector<int64_t>& ids) const {
        return DeleteResult(call("{\"op\":\"delete_element\",\"ids\":" + id_list(ids) + "}"));
    }
    /// The current (edited) raw records as a JSON array text; deleted or missing ids are null.
    std::string get(const std::vector<int64_t>& ids) const {
        return call("{\"op\":\"get\",\"ids\":" + id_list(ids) + "}");
    }
    /// One entity as edited, or nullopt when it does not exist or was deleted.
    std::optional<EntityRecord> get_entity(int64_t id) const {
        Json r = Json::parse(get({id}));
        const Json& e = r[size_t{0}];
        if (!e.is_object()) return std::nullopt;
        return EntityRecord(e);
    }
    /// What has changed so far (added, changed, deleted entities).
    EditorStatus status() const { return EditorStatus(call(R"({"op":"status"})")); }
    /// Writes the edits: to `path` ("" = the opened file, atomically) unless it exists and
    /// `overwrite` is false (error "exists").
    SaveResult save(const std::string& path = "", bool overwrite = false) const {
        std::string r = "{\"op\":\"save\"";
        if (!path.empty()) r += ",\"path\":" + detail::quote(path);
        if (overwrite) r += ",\"overwrite\":true";
        return SaveResult(call(r + "}"));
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

/// A stateless operation as a JSON request, e.g. call_static(R"({"op":"version"})"); returns the JSON reply text.
inline std::string call_static(const std::string& request) {
    detail::Buf j, b;
    int32_t st = ifcnext_call(nullptr, request.c_str(), nullptr, 0, &j.b, &b.b);
    detail::check(st, j.str());
    return j.str();
}

/// ABI and library version, and every operation this library offers.
inline VersionInfo version() { return VersionInfo(call_static(R"({"op":"version"})")); }

/// Changes where the library's log records go, for the whole process; with no argument it only
/// reports. An argument left nullopt keeps its value; stop_log_file() stops writing to a file.
/// The environment variables IFCNEXT_LOG and IFCNEXT_LOG_FILE set the same at start-up.
/// @param level off, error, warn, info, debug or trace.
/// @param file A file to append the records to.
/// @param to_stderr Print the records on stderr.
/// @throws Error bad_request for a bad level; io when the file cannot be opened (nothing changes).
inline LogConfig set_log(const std::optional<std::string>& level = std::nullopt, const std::optional<std::string>& file = std::nullopt,
                         std::optional<bool> to_stderr = std::nullopt) {
    std::string r = "{\"op\":\"log\"";
    if (level) r += ",\"level\":" + detail::quote(*level);
    if (file) r += ",\"file\":" + detail::quote(*file);
    if (to_stderr) r += std::string(",\"stderr\":") + (*to_stderr ? "true" : "false");
    return LogConfig(call_static(r + "}"));
}

/// Stops writing log records to a file (the level and stderr output are unchanged).
inline LogConfig stop_log_file() { return LogConfig(call_static(R"({"op":"log","file":null})")); }

/// The log records after sequence number `since`, oldest first (the last 500 are kept). To follow
/// the log, pass the seq() of the last record seen (or LogConfig::seq()); 0 returns every record kept.
inline std::vector<LogRecord> log_records(int64_t since = 0) {
    JsonView reply(call_static("{\"op\":\"log\",\"since\":" + std::to_string(since) + "}"));
    std::vector<LogRecord> out;
    for (const Json& r : reply["records"].values()) out.emplace_back(r);
    return out;
}

/// The diagnostics report: version, platform, build, log configuration, names of the environment
/// variables set, the last `recent` log records (nullopt: 200; at most 500) and the last error.
/// Attach it to bug reports: it contains no model contents or secrets.
inline DiagnosticsReport diagnostics(std::optional<int64_t> recent = std::nullopt) {
    if (!recent) return DiagnosticsReport(call_static(R"({"op":"diagnostics"})"));
    return DiagnosticsReport(call_static("{\"op\":\"diagnostics\",\"recent\":" + std::to_string(*recent) + "}"));
}

/// Writes a whole IFC file in one call; the file appears only if every operation succeeded.
/// @param path Output .ifc path.
/// @param ops The operations as a JSON array text (see docs/ABI.md, Writer).
/// @param options Writer options as JSON object text (schema, units, project, overwrite, ...).
inline CreateResult create(const std::string& path, const std::string& ops, const std::string& options = "{}") {
    return CreateResult(call_static(detail::merge("{\"op\":\"create\",\"path\":" + detail::quote(path) + ",\"ops\":" + ops, options)));
}

/// Writes a whole IFC file in one call, with typed writer options.
/// @param path Output .ifc path.
/// @param ops The operations as a JSON array text.
/// @param options Project, author, seed, ... (schema, units, overwrite via WriterOptions::extra).
inline CreateResult create(const std::string& path, const std::string& ops, const WriterOptions& options) {
    return create(path, ops, options.to_json().dump());
}

/// Edits an IFC file in one call: `ops` (a JSON array text of editor operations) run in order and
/// are saved to `output` ("" = in place, atomically) only if every op succeeded.
inline EditResult edit(const std::string& path, const std::string& ops, const std::string& output = "", bool overwrite = false) {
    std::string r = "{\"op\":\"edit\",\"path\":" + detail::quote(path) + ",\"ops\":" + ops;
    if (!output.empty()) r += ",\"output\":" + detail::quote(output);
    if (overwrite) r += ",\"overwrite\":true";
    return EditResult(call_static(r + "}"));
}

/// Opens IFC files and runs clash tests on them together (Model::clash() checks one open model).
/// Two models with the same name are a bad_request: give names when a file is passed twice.
/// @param models The models as a JSON array text of paths or {"path", "name"} objects,
///        e.g. R"(["arch.ifc", {"path": "mep.ifc", "name": "mep"}])".
/// @param tests The tests as a JSON array text, e.g. R"([{"kind":"clearance","tolerance":0.05}])".
inline ClashReport clash(const std::string& models, const std::string& tests) {
    return ClashReport(call_static("{\"op\":\"clash\",\"models\":" + models + ",\"tests\":" + tests + "}"));
}

/// Converts the IFC file `path` to `output` without keeping it open (see Model::convert()).
/// @param options JSON object text, as for Model::convert().
inline ConvertReport convert(const std::string& path, const std::string& output, const std::string& options = "{}") {
    return ConvertReport(call_static(detail::merge_last("{\"op\":\"convert\"", options, ",\"path\":" + detail::quote(path) + ",\"output\":" + detail::quote(output))));
}

/// Checks the IFC file `path` against rules without keeping it open (see Model::validate()).
inline ValidationReport validate(const std::string& path, const std::string& rules, const std::string& options = "{}") {
    return ValidationReport(call_static(detail::merge_last("{\"op\":\"validate\"", options, ",\"path\":" + detail::quote(path) + ",\"rules\":" + detail::quote(rules))));
}

/// Compiles a validation formula without a model: ok() and the fields() it reads, or the problem();
/// with no formula, every function name (functions()).
inline FormulaCheck check_formula(const std::optional<std::string>& formula = std::nullopt) {
    if (!formula) return FormulaCheck(call_static(R"({"op":"validate_check"})"));
    return FormulaCheck(call_static("{\"op\":\"validate_check\",\"formula\":" + detail::quote(*formula) + "}"));
}

/// The formats ifcnext::convert() writes.
inline std::vector<ConvertFormat> convert_formats() {
    JsonView r(call_static(R"({"op":"convert","formats":true})"));
    std::vector<ConvertFormat> out;
    for (const Json& f : r["formats"].values()) out.emplace_back(f);
    return out;
}

/// Throws Error("abi") when the loaded library has another ABI version than this header.
inline void check_abi() {
    if (ifcnext_abi_version() != IFCNEXT_ABI_VERSION) throw Error("abi", "library ABI version mismatch");
}

}  // namespace ifcnext
