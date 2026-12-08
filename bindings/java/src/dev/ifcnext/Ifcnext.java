// ifcnext for Java via the Foreign Function & Memory API (java.lang.foreign, final in JDK 22).
//
//   try (var m = Ifcnext.open("model.ifc")) {
//       String info = m.info();                       // JSON text
//       for (String rec : m.elements(List.of("IfcWall"), null, List.of("id", "name"))) ...
//   }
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
import java.util.List;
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

    /** A stateless operation, e.g. call("{\"op\":\"version\"}"). */
    public static String call(String request) {
        return callRaw(MemorySegment.NULL, request, null).json();
    }

    public static String version() {
        return call("{\"op\":\"version\"}");
    }

    private Ifcnext() {}
}
