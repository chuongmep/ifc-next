// ifcnext for Java via the Foreign Function & Memory API (java.lang.foreign, final in JDK 22).
//
//   try (var m = Ifcnext.open("model.ifc")) {
//       String info = m.info();                       // JSON text
//       for (String rec : m.elements(List.of("IfcWall"), null, List.of("id", "name"))) ...
//   }
//
// Writing (Ifcnext.Writer; fields are Map<String, ?>, encoded with Ifcnext.json):
//
//   try (var w = new Ifcnext.Writer("flat.ifc", "mm")) {
//       w.storey("Level 1", 0);
//       w.wall(new double[]{0, 0}, new double[]{6000, 0}, 200, 3000, Map.of("external", true));
//       w.slab(200, new double[]{0, 0, 6000, 4000});
//   }                                                 // close() finishes the file
//
// or in one call: Ifcnext.create("flat.ifc", List.of(Map.of("op", "storey", "name", "L1"), ...), null).
//
// Editing (Ifcnext.Editor; nothing is written until save, which defaults to in place):
//
//   try (var e = new Ifcnext.Editor("flat.ifc")) {
//       e.setProperty(slabId, "Pset_SlabCommon", "IsExternal", true);
//       e.setAttribute(slabId, "Name", "Floor");
//       e.delete(wallId);
//       e.save("flat-edited.ifc");
//   }
//
// or in one call: Ifcnext.edit("flat.ifc", List.of(Map.of("op", "set_property", ...)), null, false).
//
// Run with --enable-native-access=ALL-UNNAMED. Library: IFCNEXT_LIB, or ifcnext on
// java.library.path / the loader path. JSON is returned as String so you can use any
// JSON library (Jackson, Gson, org.json, ...). Every feature is a JSON op:
// handle.call(requestJson) / handle.stream(requestJson).
//
// JDK 8-21: use JNA instead (see README.md); the calls map one-to-one.
package dev.ifcnext;

import java.lang.foreign.*;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.NoSuchElementException;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import static java.lang.foreign.ValueLayout.*;

public final class Ifcnext {
    public static final int ABI_VERSION = 1;
    static final int OK = 0, END = 1, PANIC = -2;

    /** An operation failed; {@code code} is the ABI error code (bad_request, io, ifc, ...). */
    public static final class IfcException extends RuntimeException {
        public final String code;
        public final String detail;

        IfcException(String code, String detail) {
            super(code + ": " + detail);
            this.code = code;
            this.detail = detail;
        }
    }

    /** JSON text plus the binary side buffer. */
    public record Result(String json, byte[] bin) {}

    // ---- native layer -------------------------------------------------------

    /** The library packed in the jar at /native/<os>-<arch>/, copied to a temp file; null if absent. */
    static Path extractBundled() {
        String os = System.getProperty("os.name").toLowerCase();
        String osn = os.contains("win") ? "win" : os.contains("mac") ? "osx" : "linux";
        String a = System.getProperty("os.arch").toLowerCase();
        String arch = a.equals("aarch64") || a.equals("arm64") ? "arm64" : "x64";
        String file = System.mapLibraryName("ifcnext");
        try (var in = Ifcnext.class.getResourceAsStream("/native/" + osn + "-" + arch + "/" + file)) {
            if (in == null) return null;
            Path dir = java.nio.file.Files.createTempDirectory("ifcnext");
            Path p = dir.resolve(file);
            java.nio.file.Files.copy(in, p);
            p.toFile().deleteOnExit();
            dir.toFile().deleteOnExit();
            return p;
        } catch (java.io.IOException e) {
            return null;
        }
    }
    static final StructLayout BYTES = MemoryLayout.structLayout(ADDRESS.withName("ptr"), JAVA_LONG.withName("len"));
    static final MethodHandle ABI, NEW, CALL, STREAM, NEXT, STREAM_CLOSE, CLOSE, FREE;

    static {
        Linker linker = Linker.nativeLinker();
        String env = System.getenv("IFCNEXT_LIB");
        Path bundled = env != null && !env.isEmpty() ? null : extractBundled();
        SymbolLookup lib = env != null && !env.isEmpty()
                ? SymbolLookup.libraryLookup(Path.of(env), Arena.global())
                : bundled != null
                ? SymbolLookup.libraryLookup(bundled, Arena.global())
                : SymbolLookup.libraryLookup(System.mapLibraryName("ifcnext"), Arena.global());
        java.util.function.BiFunction<String, FunctionDescriptor, MethodHandle> f =
                (name, d) -> linker.downcallHandle(lib.find(name).orElseThrow(), d);
        ABI = f.apply("ifcnext_abi_version", FunctionDescriptor.of(JAVA_INT));
        NEW = f.apply("ifcnext_new", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS));
        CALL = f.apply("ifcnext_call", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS));
        STREAM = f.apply("ifcnext_stream", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS));
        NEXT = f.apply("ifcnext_next", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS));
        STREAM_CLOSE = f.apply("ifcnext_stream_close", FunctionDescriptor.ofVoid(ADDRESS));
        CLOSE = f.apply("ifcnext_close", FunctionDescriptor.ofVoid(ADDRESS));
        FREE = f.apply("ifcnext_free", FunctionDescriptor.ofVoid(BYTES));
        int v;
        try {
            v = (int) ABI.invokeExact();
        } catch (Throwable t) {
            throw new ExceptionInInitializerError(t);
        }
        if (v != ABI_VERSION) throw new IllegalStateException("ifcnext ABI " + v + " loaded, binding expects " + ABI_VERSION);
    }

    /** Copy an ifcnext_bytes (at {@code slot}) into the heap and free it. */
    static byte[] take(MemorySegment slot) throws Throwable {
        MemorySegment ptr = slot.get(ADDRESS, 0);
        long len = slot.get(JAVA_LONG, 8);
        byte[] out = len == 0 || ptr.equals(MemorySegment.NULL) ? new byte[0] : ptr.reinterpret(len).toArray(JAVA_BYTE);
        FREE.invoke(slot);
        return out;
    }

    static final Pattern CODE = Pattern.compile("\"code\":\"((?:[^\"\\\\]|\\\\.)*)\"");
    static final Pattern MESSAGE = Pattern.compile("\"message\":\"((?:[^\"\\\\]|\\\\.)*)\"");

    static String check(int status, byte[] json) {
        String s = new String(json, StandardCharsets.UTF_8);
        if (status < 0) {
            Matcher c = CODE.matcher(s), m = MESSAGE.matcher(s);
            throw new IfcException(c.find() ? c.group(1) : (status == PANIC ? "panic" : "error"),
                    m.find() ? m.group(1).replace("\\\"", "\"").replace("\\\\", "\\") : "status " + status);
        }
        return s;
    }

    static RuntimeException rethrow(Throwable t) {
        if (t instanceof RuntimeException r) return r;
        if (t instanceof Error e) throw e;
        return new RuntimeException(t);
    }

    /** Quote a Java string as JSON. */
    public static String quote(String s) {
        StringBuilder b = new StringBuilder("\"");
        for (char ch : s.toCharArray()) {
            switch (ch) {
                case '"' -> b.append("\\\"");
                case '\\' -> b.append("\\\\");
                default -> {
                    if (ch < 0x20) b.append(String.format("\\u%04x", (int) ch));
                    else b.append(ch);
                }
            }
        }
        return b.append('"').toString();
    }

    static String array(List<?> xs) {
        StringBuilder b = new StringBuilder("[");
        for (int i = 0; i < xs.size(); i++) {
            if (i > 0) b.append(',');
            Object x = xs.get(i);
            b.append(x instanceof Number ? x.toString() : quote(String.valueOf(x)));
        }
        return b.append(']').toString();
    }

    /** Pre-encoded JSON text, embedded as is by {@link #json(Object)}. */
    public record RawJson(String json) {}

    /**
     * Encode a value as JSON: null, String, Number, Boolean, Map (keys as strings),
     * Iterable, arrays (object and primitive), {@link RawJson}; anything else as its string.
     */
    public static String json(Object v) {
        StringBuilder b = new StringBuilder();
        writeJson(b, v);
        return b.toString();
    }

    static void writeJson(StringBuilder b, Object v) {
        if (v == null) {
            b.append("null");
        } else if (v instanceof RawJson r) {
            b.append(r.json());
        } else if (v instanceof String s) {
            b.append(quote(s));
        } else if (v instanceof Boolean) {
            b.append(v);
        } else if (v instanceof Double || v instanceof Float) {
            double d = ((Number) v).doubleValue();
            if (Double.isNaN(d) || Double.isInfinite(d)) throw new IllegalArgumentException("not a JSON number: " + d);
            if (d == Math.rint(d) && Math.abs(d) < 1e15) b.append((long) d);
            else b.append(d);
        } else if (v instanceof Number) {
            b.append(v);
        } else if (v instanceof Map<?, ?> m) {
            b.append('{');
            boolean first = true;
            for (Map.Entry<?, ?> e : m.entrySet()) {
                if (!first) b.append(',');
                first = false;
                b.append(quote(String.valueOf(e.getKey()))).append(':');
                writeJson(b, e.getValue());
            }
            b.append('}');
        } else if (v instanceof Iterable<?> it) {
            b.append('[');
            boolean first = true;
            for (Object x : it) {
                if (!first) b.append(',');
                first = false;
                writeJson(b, x);
            }
            b.append(']');
        } else if (v.getClass().isArray()) {
            b.append('[');
            int n = java.lang.reflect.Array.getLength(v);
            for (int i = 0; i < n; i++) {
                if (i > 0) b.append(',');
                writeJson(b, java.lang.reflect.Array.get(v, i));
            }
            b.append(']');
        } else {
            b.append(quote(v.toString()));
        }
    }

    /** The first integer field {@code key} in a JSON text (e.g. "id", "elements"); throws if absent. */
    public static long jsonLong(String json, String key) {
        Matcher m = Pattern.compile("\"" + Pattern.quote(key) + "\"\\s*:\\s*(-?\\d+)").matcher(json);
        if (!m.find()) throw new IfcException("bad_response", "no \"" + key + "\" in " + json);
        return Long.parseLong(m.group(1));
    }

    /** The request {"op": op, ...fields} as JSON text; null-valued fields are dropped. */
    static String request(String op, Map<String, ?> fields) {
        Map<String, Object> r = new LinkedHashMap<>();
        r.put("op", op);
        if (fields != null) {
            for (Map.Entry<String, ?> e : fields.entrySet()) {
                if (e.getValue() != null) r.put(e.getKey(), e.getValue());
            }
        }
        r.put("op", op);
        return json(r);
    }

    /** A mutable field map: named arguments first, then the caller's extra fields (which win). */
    static Map<String, Object> fields(Map<String, ?> extra, Object... kv) {
        Map<String, Object> m = new LinkedHashMap<>();
        for (int i = 0; i + 1 < kv.length; i += 2) {
            if (kv[i + 1] != null) m.put((String) kv[i], kv[i + 1]);
        }
        if (extra != null) m.putAll(extra);
        return m;
    }

    // ---- objects ------------------------------------------------------------

    /** Any ABI object (model, writer, ...): generic call / stream on JSON requests. */
    public static class Handle implements AutoCloseable {
        private MemorySegment h;
        public final String description;

        protected Handle(String request) {
            try (Arena a = Arena.ofConfined()) {
                MemorySegment out = a.allocate(ADDRESS), j = a.allocate(BYTES);
                int st = (int) NEW.invoke(a.allocateFrom(request), out, j);
                description = check(st, take(j));
                h = out.get(ADDRESS, 0);
            } catch (Throwable t) {
                throw rethrow(t);
            }
        }

        MemorySegment live() {
            if (h == null) throw new IfcException("closed", "handle is closed");
            return h;
        }

        public boolean isClosed() {
            return h == null;
        }

        public Result callRaw(String request, byte[] input) {
            return Ifcnext.callRaw(live(), request, input);
        }

        public String call(String request) {
            return callRaw(request, null).json();
        }

        /** A streaming operation; errors in the request are thrown here, eagerly. */
        public Records stream(String request) {
            try (Arena a = Arena.ofConfined()) {
                MemorySegment out = a.allocate(ADDRESS), j = a.allocate(BYTES);
                int st = (int) STREAM.invoke(live(), a.allocateFrom(request), MemorySegment.NULL, 0L, out, j);
                check(st, take(j));
                return new Records(out.get(ADDRESS, 0));
            } catch (Throwable t) {
                throw rethrow(t);
            }
        }

        @Override
        public void close() {
            if (h != null) {
                try {
                    CLOSE.invoke(h);
                } catch (Throwable t) {
                    throw rethrow(t);
                }
                h = null;
            }
        }
    }

    static Result callRaw(MemorySegment h, String request, byte[] input) {
        try (Arena a = Arena.ofConfined()) {
            MemorySegment j = a.allocate(BYTES), b = a.allocate(BYTES);
            MemorySegment in = input == null || input.length == 0 ? MemorySegment.NULL : a.allocateFrom(JAVA_BYTE, input);
            int st = (int) CALL.invoke(h, a.allocateFrom(request), in, input == null ? 0L : (long) input.length, j, b);
            byte[] json = take(j), bin = take(b);
            return new Result(check(st, json), bin);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    /** A lazy sequence of JSON records. Closes itself at the end; close() early to stop. */
    public static final class Records implements Iterable<String>, Iterator<String>, AutoCloseable {
        private MemorySegment s;
        private String next;

        Records(MemorySegment s) {
            this.s = s;
        }

        @Override
        public Iterator<String> iterator() {
            return this;
        }

        @Override
        public boolean hasNext() {
            if (next != null) return true;
            if (s == null) return false;
            try (Arena a = Arena.ofConfined()) {
                MemorySegment j = a.allocate(BYTES), b = a.allocate(BYTES);
                int st = (int) NEXT.invoke(s, j, b);
                byte[] json = take(j);
                take(b);
                if (st == END) {
                    close();
                    return false;
                }
                try {
                    next = check(st, json);
                } catch (IfcException e) {
                    close();
                    throw e;
                }
                return true;
            } catch (Throwable t) {
                throw rethrow(t);
            }
        }

        @Override
        public String next() {
            if (!hasNext()) throw new NoSuchElementException();
            String r = next;
            next = null;
            return r;
        }

        @Override
        public void close() {
            if (s != null) {
                try {
                    STREAM_CLOSE.invoke(s);
                } catch (Throwable t) {
                    throw rethrow(t);
                }
                s = null;
            }
        }
    }

    /** A read-only IFC model. */
    public static final class Model extends Handle {
        Model(String path) {
            super("{\"op\":\"open\",\"path\":" + quote(path) + "}");
        }

        public String info() {
            return call("{\"op\":\"info\"}");
        }

        static final Pattern COUNT = Pattern.compile("\"count\":(\\d+)");

        public long count(List<String> types, List<String> where) {
            String js = call(query("count", types, where, null, null));
            Matcher m = COUNT.matcher(js);
            if (!m.find()) throw new IfcException("bad_response", js);
            return Long.parseLong(m.group(1));
        }

        /** JSON array of entity records (null for missing ids). */
        public String get(long... ids) {
            StringBuilder b = new StringBuilder("{\"op\":\"get\",\"ids\":[");
            for (int i = 0; i < ids.length; i++) b.append(i > 0 ? "," : "").append(ids[i]);
            return call(b.append("]}").toString());
        }

        public Records elements(List<String> types, List<String> where, List<String> select) {
            return stream(query("elements", types, where, select, null));
        }

        public Records elements(List<String> types, List<String> where, List<String> select, int limit) {
            return stream(query("elements", types, where, select, limit));
        }

        public Records entities(String type) {
            return stream(type == null ? "{\"op\":\"entities\"}" : "{\"op\":\"entities\",\"type\":" + quote(type) + "}");
        }

        static String query(String op, List<String> types, List<String> where, List<String> select, Integer limit) {
            StringBuilder b = new StringBuilder("{\"op\":").append(quote(op));
            if (types != null) b.append(",\"types\":").append(array(types));
            if (where != null) b.append(",\"where\":").append(array(where));
            if (select != null) b.append(",\"select\":").append(array(select));
            if (limit != null) b.append(",\"limit\":").append(limit);
            return b.append('}').toString();
        }
    }

    public static Model open(String path) {
        return new Model(path);
    }

    /**
     * The building operations shared by {@link Writer} and {@link Editor}.
     *
     * <p>Lengths are in the file's units; heights (base, elevation, sill, z of beam/box) are
     * relative to the storey; building operations use the last storey unless the field "storey"
     * names another. {@code fields} are extra request fields (name, material, type, color, psets,
     * quantities, key, ...; see docs/ABI.md "Writer"); null values are dropped. Methods with an
     * id reply return the id; element-like operations return the JSON reply ({id, guid, openings?}).
     */
    public abstract static class Building extends Handle {
        protected Building(String request) {
            super(request);
        }

        /** Any writer operation; returns the JSON reply. */
        public String call(String op, Map<String, ?> fields) {
            return call(request(op, fields));
        }

        public long storey(String name, double elevation, Map<String, ?> fields) {
            return jsonLong(call("storey", fields(fields, "name", name, "elevation", elevation)), "id");
        }

        public long storey(String name, double elevation) {
            return storey(name, elevation, null);
        }

        /** {@code color}: [r,g,b] or [r,g,b,a] (0..1), or null. */
        public long material(String name, Object color, Map<String, ?> fields) {
            return jsonLong(call("material", fields(fields, "name", name, "color", color)), "id");
        }

        public long material(String name) {
            return material(name, null, null);
        }

        /** An element type, e.g. type("IfcWallType", "WT-200", null). */
        public long type(String ifcClass, String name, Map<String, ?> fields) {
            return jsonLong(call("type", fields(fields, "class", ifcClass, "name", name)), "id");
        }

        /** A triangle mesh (flat x,y,z list and 0-based triangle indices); returns the geometry item. */
        public long mesh(double[] positions, int[] indices, Object color) {
            return jsonLong(call("mesh", fields(null, "positions", positions, "indices", indices, "color", color)), "item");
        }

        public long mesh(double[] positions, int[] indices) {
            return mesh(positions, indices, null);
        }

        /** An extruded profile; {@code fields}: position, direction, color. Returns the geometry item. */
        public long extrusion(Map<String, ?> profile, double depth, Map<String, ?> fields) {
            return jsonLong(call("extrusion", fields(fields, "profile", profile, "depth", depth)), "item");
        }

        public long extrusion(Map<String, ?> profile, double depth) {
            return extrusion(profile, depth, null);
        }

        /** Any element in world coordinates (items, extrusions, meshes, placement, openings, ...). */
        public String element(String ifcClass, Map<String, ?> fields) {
            return call("element", fields(fields, "class", ifcClass));
        }

        /** Cut an opening into {@code host} (geometry as for element); field "fill": an element id or request. */
        public String opening(long host, Map<String, ?> fields) {
            return call("opening", fields(fields, "host", host));
        }

        /** A property set ({@code properties}) or quantity set ({@code quantities}); returns its id. */
        public long pset(long element, String name, Map<String, ?> properties, Map<String, ?> quantities) {
            return jsonLong(call("pset", fields(null, "element", element, "name", name,
                    "properties", properties, "quantities", quantities)), "id");
        }

        /** A straight wall; field "openings": [{offset, width, height, sill?, kind?, name?, fill?}] adds doors and windows. */
        public String wall(double[] start, double[] end, double thickness, double height, Map<String, ?> fields) {
            return call("wall", fields(fields, "start", start, "end", end, "thickness", thickness, "height", height));
        }

        public String wall(double[] start, double[] end, double thickness, double height) {
            return wall(start, end, thickness, height, null);
        }

        /** A slab from {@code rect} [x0,y0,x1,y1] (or field "outline": [[x,y],...]); top at "elevation"; field "class" for IfcRoof, ... */
        public String slab(double thickness, double[] rect, Map<String, ?> fields) {
            return call("slab", fields(fields, "thickness", thickness, "rect", rect));
        }

        public String slab(double thickness, double[] rect) {
            return slab(thickness, rect, null);
        }

        /** A space from {@code rect} [x0,y0,x1,y1] (or field "outline"). */
        public String space(double height, double[] rect, Map<String, ?> fields) {
            return call("space", fields(fields, "height", height, "rect", rect));
        }

        public String space(double height, double[] rect) {
            return space(height, rect, null);
        }

        /** A column at [x,y]; fields "width"/"depth" (rectangle) or "diameter"; "rotation" in degrees. */
        public String column(double[] at, double height, Map<String, ?> fields) {
            return call("column", fields(fields, "at", at, "height", height));
        }

        /** A beam between two [x,y,z] points; field "justify". */
        public String beam(double[] start, double[] end, double width, double height, Map<String, ?> fields) {
            return call("beam", fields(fields, "start", start, "end", end, "width", width, "height", height));
        }

        public String beam(double[] start, double[] end, double width, double height) {
            return beam(start, end, width, height, null);
        }

        /** A box-shaped element (furniture, equipment, ...) from its min and max corners. */
        public String box(String ifcClass, double[] min, double[] max, Map<String, ?> fields) {
            return call("box", fields(fields, "class", ifcClass, "min", min, "max", max));
        }

        public String box(String ifcClass, double[] min, double[] max) {
            return box(ifcClass, min, max, null);
        }

    }

    /**
     * Creates an IFC file ({"op":"writer.new"}). Every method writes at once; {@link #finish()}
     * (or close(), e.g. leaving try-with-resources) completes the file.
     */
    public static final class Writer extends Building {
        private String summary;

        public Writer(String path, String schema, String units, Map<String, ?> options) {
            super(request("writer.new", fields(options, "path", path, "schema", schema, "units", units)));
        }

        public Writer(String path, String units) {
            this(path, "IFC4", units, null);
        }

        public Writer(String path) {
            this(path, "IFC4", "m", null);
        }

        /**
         * Complete the file; returns the summary JSON {entities, elements, spaces, storeys, types,
         * materials, items, triangles, psets, openings, warnings}. Cached: later calls return it again.
         */
        public String finish() {
            if (summary == null) summary = call("finish", null);
            return summary;
        }

        /** Finishes the file if not finished yet (errors ignored: closing completes it anyway), then frees the handle. */
        @Override
        public void close() {
            if (!isClosed() && summary == null) {
                try {
                    finish();
                } catch (IfcException ignored) {
                    // the native close still completes the file
                }
            }
            super.close();
        }
    }

    public static Writer writer(String path, String schema, String units, Map<String, ?> options) {
        return new Writer(path, schema, units, options);
    }

    public static Writer writer(String path) {
        return new Writer(path);
    }

    /**
     * Write a whole IFC file in one call: writer options (schema, units, project, ...) plus a list
     * of operations ({"op":"wall",...}). Returns {"summary", "results", "path"} as JSON. The file
     * appears only when every operation succeeded; otherwise throws IfcException (bad_request,
     * message "ops[i] (op): ...").
     */
    public static String create(String path, List<?> ops, Map<String, ?> options) {
        Map<String, Object> f = fields(options, "path", path);
        f.put("ops", ops);
        return call(request("create", f));
    }

    public static String create(String path, List<?> ops) {
        return create(path, ops, null);
    }

    /**
     * Edits an existing IFC file ({"op":"editor.open"}): change attributes, properties and
     * quantities, delete elements, add new ones with the building operations (storey-local
     * coordinates, in the file's units). Nothing is written until {@link #save}. Elements are
     * entity ids ({@code Long}) or GlobalIds ({@code String}); a null value clears an attribute or
     * removes a property. Replies are JSON text.
     */
    public static final class Editor extends Building {
        public Editor(String path) {
            super(request("editor.open", fields(null, "path", path)));
        }

        /** One attribute (Name, Description, ObjectType, Tag, PredefinedType, ... or an index). */
        public String setAttribute(long id, String attribute, Object value) {
            Map<String, Object> a = new LinkedHashMap<>();
            a.put(attribute, value);
            return setAttributes(id, a);
        }

        public String setAttributes(long id, Map<String, ?> attributes) {
            return call("set_attribute", fields(null, "id", id, "attributes", attributes));
        }

        /** One property of {@code element} in {@code pset} (the set is created when missing). */
        public String setProperty(Object element, String pset, String name, Object value) {
            Map<String, Object> p = new LinkedHashMap<>();
            p.put(name, value);
            return setProperties(element, pset, p);
        }

        public String setProperties(Object element, String pset, Map<String, ?> properties) {
            return call("set_property", fields(null, "element", element, "pset", pset, "properties", properties));
        }

        /** One quantity; {@code kind} (length, area, volume, count, weight, time) may be null to infer it from the name. */
        public String setQuantity(Object element, String qto, String name, double value, String kind) {
            return call("set_quantity", fields(null, "element", element, "qto", qto, "name", name, "value", value, "kind", kind));
        }

        public String setQuantity(Object element, String qto, String name, double value) {
            return setQuantity(element, qto, name, value, null);
        }

        /** {@code quantities}: {name: number or {"type", "value"}}. */
        public String setQuantities(Object element, String qto, Map<String, ?> quantities) {
            return call("set_quantity", fields(null, "element", element, "qto", qto, "quantities", quantities));
        }

        /**
         * Delete elements (ids or GlobalIds) with what only they use (openings, fillings, placements,
         * geometry, relationships); returns {"deleted":[ids],"relationships","property_sets","updated"}.
         */
        public String delete(Object... ids) {
            return call("delete_element", fields(null, "ids", List.of(ids)));
        }

        /** The current (edited) records as a JSON array; deleted ids are null. */
        public String get(long... ids) {
            return call("get", fields(null, "ids", ids));
        }

        /** {"path","schema","entities","changed","added","deleted","next_id"}. */
        public String status() {
            return call("status", null);
        }

        /**
         * Write the edits to {@code path} (null: the opened file, replaced atomically). An existing
         * path is an "exists" error unless {@code overwrite}.
         */
        public String save(String path, boolean overwrite) {
            return call("save", fields(null, "path", path, "overwrite", overwrite ? Boolean.TRUE : null));
        }

        public String save(String path) {
            return save(path, false);
        }

        public String save() {
            return save(null, false);
        }
    }

    public static Editor editor(String path) {
        return new Editor(path);
    }

    /**
     * Edit an IFC file in one call: the operations ({"op":"set_property",...} or any building
     * operation) run in order and are saved to {@code output} (null: in place) only when every
     * one succeeded; otherwise throws IfcException ("ops[i] (op): ..."). Returns {"path","saved","results"}.
     */
    public static String edit(String path, List<?> ops, String output, boolean overwrite) {
        Map<String, Object> f = fields(null, "path", path, "output", output, "overwrite", overwrite ? Boolean.TRUE : null);
        f.put("ops", ops);
        return call(request("edit", f));
    }

    public static String edit(String path, List<?> ops) {
        return edit(path, ops, null, false);
    }

    /** A stateless operation, e.g. call("{\"op\":\"version\"}"). */
    public static String call(String request) {
        return callRaw(MemorySegment.NULL, request, null).json();
    }

    public static String version() {
        return call("{\"op\":\"version\"}");
    }

    private Ifcnext() {}
}
