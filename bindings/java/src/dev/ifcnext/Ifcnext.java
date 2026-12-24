// ifcnext for Java via the Foreign Function & Memory API (java.lang.foreign, final in JDK 22).
//
//   try (var m = Ifcnext.open("model.ifc")) {
//       Ifcnext.ModelInfo info = m.info();            // typed reply; info.json() is the JSON text
//       for (Ifcnext.ElementRecord e : m.elements(List.of("IfcWall"), null, List.of("id", "name")))
//           System.out.println(e.id() + " " + e.name());
//   }
//
// Writing (Ifcnext.Writer; fields are Map<String, ?> or the typed options, which are maps too):
//
//   try (var w = new Ifcnext.Writer("flat.ifc", "mm")) {
//       w.storey("Level 1", 0);
//       w.wall(new double[]{0, 0}, new double[]{6000, 0}, 200, 3000, new Ifcnext.WallOptions().external(true));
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
// Close models, writers, editors and cursors with try-with-resources (as above): a cursor left
// early by `break` keeps its native stream open until closed; anything you forget is freed by a
// java.lang.ref.Cleaner at some later GC. Writer.close() throws when finishing the file fails.
//
// Run with --enable-native-access=ALL-UNNAMED. Library: IFCNEXT_LIB (a path), else the one packed
// in the jar for this platform (/native/<rid>/, extracted once to <tmp>/ifcnext-<version>-<hash>/;
// musl Linux uses linux-musl-<arch> and fails clearly without it). Replies are typed views ({@link Ifcnext.JsonView}) that keep
// the JSON text (json(), toString()) for any JSON library (Jackson, Gson, org.json, ...). Every
// feature is a JSON op: handle.call(requestJson) / handle.stream(requestJson) return the raw text.
//
// JDK 8-21: use JNA instead (see README.md); the calls map one-to-one.
package dev.ifcnext;

import java.lang.foreign.*;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.NoSuchElementException;
import java.util.function.Function;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import static java.lang.foreign.ValueLayout.*;

/**
 * ifcnext: read, write and edit IFC files through the ifcnext native library (JDK 22+ FFM).
 *
 * <p>Start with {@link #open(String)} (a read-only {@link Model}), {@link Writer} (a new file),
 * {@link Editor} (change an existing file), or the one-call {@link #create} and {@link #edit}.
 * Replies are typed views over the JSON reply ({@link JsonView}); request options can be plain
 * maps or the typed option builders ({@link ElementFields}, {@link WallOptions}, ...).
 */
public final class Ifcnext {
    /** The C ABI version this binding was written for. */
    public static final int ABI_VERSION = 1;
    static final int OK = 0, END = 1, PANIC = -2;

    /** An operation failed; {@code code} is the ABI error code (bad_request, io, ifc, ...). */
    public static final class IfcException extends RuntimeException {
        /** Machine-readable error code: bad_request, io, ifc, exists, closed, panic, ... */
        public final String code;
        /** Human-readable message. */
        public final String detail;

        IfcException(String code, String detail) {
            super(code + ": " + detail);
            this.code = code;
            this.detail = detail;
        }
    }

    /**
     * JSON text plus the binary side buffer.
     *
     * @param json the JSON reply
     * @param bin  the binary side buffer (empty when the operation has none)
     */
    public record Result(String json, byte[] bin) {}

    // ---- native layer -------------------------------------------------------

    /** Whether this Linux uses musl libc (Alpine, ...): the glibc build must not be loaded there. */
    static boolean isMusl() {
        // The libc mapped into this process decides (a glibc system may also have musl installed).
        try {
            for (String line : java.nio.file.Files.readAllLines(Path.of("/proc/self/maps"))) {
                if (line.contains("/ld-musl-") || line.contains("/libc.musl-")) return true;
                if (line.contains("/libc.so.6") || line.contains("/ld-linux")) return false;
            }
        } catch (java.io.IOException | RuntimeException ignored) {
            // no /proc: fall back to the dynamic loader on disk
        }
        String[] names = new java.io.File("/lib").list();
        boolean glibc = new java.io.File("/lib64/ld-linux-x86-64.so.2").exists()
                || new java.io.File("/lib/ld-linux-aarch64.so.1").exists();
        if (names != null && !glibc) for (String n : names) if (n.startsWith("ld-musl-")) return true;
        return false;
    }

    /** The jar's native folder for this platform: win-x64, linux-arm64, linux-musl-x64, osx-arm64, ... */
    static String rid() {
        String os = System.getProperty("os.name").toLowerCase();
        String osn = os.contains("win") ? "win" : os.contains("mac") ? "osx" : isMusl() ? "linux-musl" : "linux";
        String a = System.getProperty("os.arch").toLowerCase();
        String arch = a.equals("aarch64") || a.equals("arm64") ? "arm64" : "x64";
        return osn + "-" + arch;
    }

    static String sha256(byte[] data) {
        try {
            byte[] d = java.security.MessageDigest.getInstance("SHA-256").digest(data);
            StringBuilder b = new StringBuilder();
            for (byte x : d) b.append(String.format("%02x", x));
            return b.toString();
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Whether {@code p} is a regular file holding exactly {@code data} (same size and SHA-256). */
    static boolean sameFile(Path p, byte[] data, String hash) {
        try {
            return java.nio.file.Files.isRegularFile(p) && java.nio.file.Files.size(p) == data.length
                    && sha256(java.nio.file.Files.readAllBytes(p)).equals(hash);
        } catch (java.io.IOException e) {
            return false;
        }
    }

    /**
     * Whether {@code dir} is a usable private directory: a real directory (not a link) owned by the
     * current user and, where POSIX permissions exist, not accessible to group or others. Created
     * owner-only when missing. On a shared /tmp another user could otherwise pre-create the
     * predictable directory and swap the library between the hash check and the load.
     */
    static boolean privateDir(Path dir) {
        var nofollow = java.nio.file.LinkOption.NOFOLLOW_LINKS;
        try {
            boolean posix = dir.getFileSystem().supportedFileAttributeViews().contains("posix");
            if (!java.nio.file.Files.exists(dir, nofollow)) {
                try {
                    if (posix)
                        java.nio.file.Files.createDirectory(dir, java.nio.file.attribute.PosixFilePermissions.asFileAttribute(
                                java.nio.file.attribute.PosixFilePermissions.fromString("rwx------")));
                    else
                        java.nio.file.Files.createDirectory(dir);
                } catch (java.nio.file.FileAlreadyExistsException raced) {
                    // made meanwhile (by us in another process, or by someone else): checked below
                }
            }
            if (!java.nio.file.Files.isDirectory(dir, nofollow)) return false;
            if (!java.nio.file.Files.getOwner(dir, nofollow).equals(currentUser())) return false;
            if (posix) {
                var perms = java.nio.file.Files.getPosixFilePermissions(dir, nofollow);
                for (var bad : java.util.EnumSet.of(
                        java.nio.file.attribute.PosixFilePermission.GROUP_READ, java.nio.file.attribute.PosixFilePermission.GROUP_WRITE,
                        java.nio.file.attribute.PosixFilePermission.GROUP_EXECUTE, java.nio.file.attribute.PosixFilePermission.OTHERS_READ,
                        java.nio.file.attribute.PosixFilePermission.OTHERS_WRITE, java.nio.file.attribute.PosixFilePermission.OTHERS_EXECUTE))
                    if (perms.contains(bad)) return false;
            }
            return true;
        } catch (java.io.IOException | UnsupportedOperationException | SecurityException e) {
            return false;
        }
    }

    /** The owner this process gives to new files (the current user). */
    static java.nio.file.attribute.UserPrincipal currentUser() throws java.io.IOException {
        Path probe = java.nio.file.Files.createTempFile("ifcnext-owner", ".tmp");
        try {
            return java.nio.file.Files.getOwner(probe);
        } finally {
            java.nio.file.Files.deleteIfExists(probe);
        }
    }

    /**
     * The library packed in the jar at /native/&lt;rid&gt;/, copied once to a stable path keyed by
     * version and content hash ({@code <tmp>/ifcnext-<version>-<hash>/ifcnext.dll}); reused when it
     * already holds the same bytes, otherwise written to a temporary file and renamed into place.
     * The stable directory is used only when it is private to the current user (see
     * {@link #privateDir}); otherwise the library goes to a fresh {@code Files.createTempDirectory}.
     * Null when the jar has no library for this platform.
     */
    static Path extractBundled(String rid) {
        String file = System.mapLibraryName("ifcnext");
        byte[] data;
        try (var in = Ifcnext.class.getResourceAsStream("/native/" + rid + "/" + file)) {
            if (in == null) return null;
            data = in.readAllBytes();
        } catch (java.io.IOException e) {
            throw new IllegalStateException("ifcnext: cannot read the packaged native library: " + e, e);
        }
        String hash = sha256(data);
        Package pkg = Ifcnext.class.getPackage();
        String ver = pkg != null && pkg.getImplementationVersion() != null ? pkg.getImplementationVersion() : "dev";
        ver = ver.replaceAll("[^A-Za-z0-9._-]", "_");
        Path dir = Path.of(System.getProperty("java.io.tmpdir"), "ifcnext-" + ver + "-" + hash.substring(0, 16));
        if (!privateDir(dir)) {
            // not ours (or not private): never load from it; use a fresh owner-only directory
            try {
                dir = java.nio.file.Files.createTempDirectory("ifcnext-" + ver + "-");
                dir.toFile().deleteOnExit();
            } catch (java.io.IOException e) {
                throw new IllegalStateException("ifcnext: cannot create a directory for the native library: " + e, e);
            }
        }
        Path p = dir.resolve(file);
        if (sameFile(p, data, hash)) return p;
        Path tmp = null;
        try {
            java.nio.file.Files.createDirectories(dir);
            tmp = java.nio.file.Files.createTempFile(dir, file, ".tmp");
            java.nio.file.Files.write(tmp, data);
            try {
                java.nio.file.Files.move(tmp, p, java.nio.file.StandardCopyOption.ATOMIC_MOVE);
            } catch (java.io.IOException e) {
                // another process may have put (and loaded) the same file meanwhile
                if (!sameFile(p, data, hash))
                    java.nio.file.Files.move(tmp, p, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
            }
        } catch (java.io.IOException e) {
            if (!sameFile(p, data, hash))
                throw new IllegalStateException("ifcnext: cannot extract the native library to " + p + ": " + e, e);
        } finally {
            if (tmp != null) {
                try {
                    java.nio.file.Files.deleteIfExists(tmp);
                } catch (java.io.IOException ignored) {
                    // left behind; harmless
                }
            }
        }
        if (!sameFile(p, data, hash)) throw new IllegalStateException("ifcnext: extracted native library " + p + " does not match the jar");
        return p;
    }

    /**
     * The native library: IFCNEXT_LIB if set, else the one packaged in the jar for this platform.
     * Never searched by name (that would include the current directory on Windows).
     */
    static Path libraryPath() {
        String env = System.getenv("IFCNEXT_LIB");
        if (env != null && !env.isEmpty()) return Path.of(env);
        String rid = rid();
        Path bundled = extractBundled(rid);
        if (bundled != null) return bundled;
        if (rid.startsWith("linux-musl"))
            throw new IllegalStateException("ifcnext: musl libc detected, but this jar has no native library for "
                    + rid + " (the glibc build cannot be used); set IFCNEXT_LIB to a musl build of "
                    + System.mapLibraryName("ifcnext"));
        throw new IllegalStateException("ifcnext: no native library for " + rid + " in this jar; set IFCNEXT_LIB to the path of "
                + System.mapLibraryName("ifcnext"));
    }

    static final StructLayout BYTES = MemoryLayout.structLayout(ADDRESS.withName("ptr"), JAVA_LONG.withName("len"));
    static final MethodHandle ABI, NEW, CALL, STREAM, NEXT, STREAM_CLOSE, CLOSE, FREE;
    /** Frees native objects whose Java owner was garbage-collected without close(). */
    static final java.lang.ref.Cleaner CLEANER = java.lang.ref.Cleaner.create();

    static {
        Linker linker = Linker.nativeLinker();
        SymbolLookup lib = SymbolLookup.libraryLookup(libraryPath(), Arena.global());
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
        try {
            MemorySegment ptr = slot.get(ADDRESS, 0);
            long len = slot.get(JAVA_LONG, 8);
            if (len == 0 || ptr.equals(MemorySegment.NULL)) return new byte[0];
            if (len < 0 || len > Integer.MAX_VALUE - 8)
                throw new IfcException("too_large", "reply of " + Long.toUnsignedString(len) + " bytes does not fit in a Java array");
            return ptr.reinterpret(len).toArray(JAVA_BYTE);
        } finally {
            FREE.invoke(slot); // always freed, also when the copy fails
        }
    }

    static final Pattern CODE = Pattern.compile("\"code\":\"((?:[^\"\\\\]|\\\\.)*)\"");
    static final Pattern MESSAGE = Pattern.compile("\"message\":\"((?:[^\"\\\\]|\\\\.)*)\"");

    /** Decodes the escapes of a JSON string body (\\n, \\", \\u00e9, surrogate pairs, ...). */
    static String unescape(String s) {
        if (s.indexOf('\\') < 0) return s;
        StringBuilder b = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c != '\\' || i + 1 >= s.length()) {
                b.append(c);
                continue;
            }
            char e = s.charAt(++i);
            switch (e) {
                case 'n' -> b.append('\n');
                case 't' -> b.append('\t');
                case 'r' -> b.append('\r');
                case 'b' -> b.append('\b');
                case 'f' -> b.append('\f');
                case 'u' -> {
                    if (i + 4 < s.length()) {
                        try {
                            b.append((char) Integer.parseInt(s.substring(i + 1, i + 5), 16)); // pairs combine in UTF-16
                            i += 4;
                        } catch (NumberFormatException bad) {
                            b.append('u');
                        }
                    } else {
                        b.append('u');
                    }
                }
                default -> b.append(e); // \" \\ \/
            }
        }
        return b.toString();
    }

    static String check(int status, byte[] json) {
        String s = new String(json, StandardCharsets.UTF_8);
        if (status < 0) {
            Matcher c = CODE.matcher(s), m = MESSAGE.matcher(s);
            throw new IfcException(c.find() ? unescape(c.group(1)) : (status == PANIC ? "panic" : "error"),
                    m.find() ? unescape(m.group(1)) : "status " + status);
        }
        return s;
    }

    static RuntimeException rethrow(Throwable t) {
        if (t instanceof RuntimeException r) return r;
        if (t instanceof Error e) throw e;
        return new RuntimeException(t);
    }

    /**
     * Quote a Java string as JSON.
     *
     * @param s the string
     * @return the JSON string literal, with quotes
     */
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

    /**
     * Pre-encoded JSON text, embedded as is by {@link #json(Object)}.
     *
     * @param json the JSON text
     */
    public record RawJson(String json) {}

    /**
     * Encode a value as JSON: null, String, Number, Boolean, Map (keys as strings),
     * Iterable, arrays (object and primitive), {@link RawJson}, {@link JsonView}; anything else as its string.
     *
     * @param v the value
     * @return the JSON text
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
        } else if (v instanceof JsonView jv) {
            b.append(jv.json());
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

    /**
     * Parse JSON text into plain Java values: null, Boolean, Long (integers that fit), Double,
     * String, {@code List<Object>} and {@code Map<String, Object>} (field order kept).
     *
     * @param text JSON text
     * @return the value
     * @throws IfcException ("bad_response") when the text is not JSON
     */
    public static Object parse(String text) {
        JsonParser p = new JsonParser(text);
        p.ws();
        Object v = p.value();
        p.ws();
        if (p.i != text.length()) throw p.error("trailing characters");
        return v;
    }

    /** A small recursive-descent JSON reader (the binding has no dependencies). */
    static final class JsonParser {
        final String s;
        int i;

        JsonParser(String s) {
            this.s = s;
        }

        IfcException error(String what) {
            return new IfcException("bad_response", what + " at offset " + i + " of a JSON reply");
        }

        void ws() {
            while (i < s.length()) {
                char c = s.charAt(i);
                if (c == ' ' || c == '\t' || c == '\n' || c == '\r') i++;
                else break;
            }
        }

        char peek() {
            if (i >= s.length()) throw error("unexpected end");
            return s.charAt(i);
        }

        char next() {
            char c = peek();
            i++;
            return c;
        }

        void expect(char c) {
            if (next() != c) throw error("expected '" + c + "'");
        }

        Object value() {
            char c = peek();
            return switch (c) {
                case '{' -> object();
                case '[' -> list();
                case '"' -> string();
                case 't' -> literal("true", Boolean.TRUE);
                case 'f' -> literal("false", Boolean.FALSE);
                case 'n' -> literal("null", null);
                default -> number();
            };
        }

        Object literal(String word, Object v) {
            if (!s.startsWith(word, i)) throw error("unexpected character");
            i += word.length();
            return v;
        }

        Map<String, Object> object() {
            Map<String, Object> m = new LinkedHashMap<>();
            expect('{');
            ws();
            if (peek() == '}') {
                i++;
                return m;
            }
            while (true) {
                ws();
                if (peek() != '"') throw error("expected a field name");
                String k = string();
                ws();
                expect(':');
                ws();
                m.put(k, value());
                ws();
                char c = next();
                if (c == '}') return m;
                if (c != ',') throw error("expected ',' or '}'");
            }
        }

        List<Object> list() {
            List<Object> a = new ArrayList<>();
            expect('[');
            ws();
            if (peek() == ']') {
                i++;
                return a;
            }
            while (true) {
                ws();
                a.add(value());
                ws();
                char c = next();
                if (c == ']') return a;
                if (c != ',') throw error("expected ',' or ']'");
            }
        }

        String string() {
            expect('"');
            StringBuilder b = new StringBuilder();
            while (true) {
                char c = next();
                if (c == '"') return b.toString();
                if (c != '\\') {
                    b.append(c);
                    continue;
                }
                char e = next();
                switch (e) {
                    case '"' -> b.append('"');
                    case '\\' -> b.append('\\');
                    case '/' -> b.append('/');
                    case 'b' -> b.append('\b');
                    case 'f' -> b.append('\f');
                    case 'n' -> b.append('\n');
                    case 'r' -> b.append('\r');
                    case 't' -> b.append('\t');
                    case 'u' -> {
                        if (i + 4 > s.length()) throw error("bad \\u escape");
                        try {
                            b.append((char) Integer.parseInt(s.substring(i, i + 4), 16));
                        } catch (NumberFormatException x) {
                            throw error("bad \\u escape");
                        }
                        i += 4;
                    }
                    default -> throw error("bad escape");
                }
            }
        }

        Object number() {
            int start = i;
            boolean integer = true;
            if (i < s.length() && s.charAt(i) == '-') i++;
            while (i < s.length()) {
                char c = s.charAt(i);
                if (c >= '0' && c <= '9') {
                    i++;
                } else if (c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-') {
                    integer = false;
                    i++;
                } else {
                    break;
                }
            }
            String t = s.substring(start, i);
            if (t.isEmpty() || t.equals("-")) throw error("unexpected character");
            if (integer) {
                try {
                    return Long.parseLong(t);
                } catch (NumberFormatException tooBig) {
                    // falls through to a double
                }
            }
            try {
                return Double.parseDouble(t);
            } catch (NumberFormatException x) {
                throw error("bad number");
            }
        }
    }

    /**
     * The first integer field {@code key} in a JSON text (e.g. "id", "elements"); throws if absent.
     *
     * @param json JSON text
     * @param key  field name
     * @return the integer value
     */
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

    /**
     * A native pointer plus the function that releases it; the Cleaner action of a handle or a
     * stream. It holds no reference to its Java owner, so the owner can become unreachable.
     * Runs at most once (Cleaner.Cleanable.clean is idempotent).
     */
    static final class NativeRef implements Runnable {
        // A native pointer shared by threads (the model of .NET's SafeHandle): every call
        // holds it between acquire() and done(); run() (close) only marks it closed, and
        // the native release runs when the last call in flight is done, so close() on one
        // thread never frees the object under a call on another.
        private final MethodHandle release;
        private MemorySegment ptr; // guarded by this
        private int busy;
        private boolean closed;

        NativeRef(MemorySegment ptr, MethodHandle release) {
            this.ptr = ptr;
            this.release = release;
        }

        /** The pointer, or null once closed. */
        synchronized MemorySegment get() {
            return closed ? null : ptr;
        }

        /** The pointer for one call (pair with {@link #done()}), or null once closed. */
        synchronized MemorySegment acquire() {
            if (closed || ptr == null) return null;
            busy++;
            return ptr;
        }

        void done() {
            MemorySegment p;
            synchronized (this) {
                busy--;
                if (!closed || busy > 0 || ptr == null) return;
                p = ptr;
                ptr = null;
            }
            free(p);
        }

        @Override
        public void run() {
            MemorySegment p;
            synchronized (this) {
                if (closed) return;
                closed = true;
                if (busy > 0) return; // the last call in flight frees it
                p = ptr;
                ptr = null;
            }
            free(p);
        }

        private void free(MemorySegment p) {
            if (p == null || p.equals(MemorySegment.NULL)) return;
            try {
                release.invoke(p);
            } catch (Throwable t) {
                throw rethrow(t);
            }
        }
    }

    /**
     * Any ABI object (model, writer, ...): generic call / stream on JSON requests.
     *
     * <p>Close it, best with try-with-resources ({@code try (var m = Ifcnext.open(path)) { ... }}).
     * A handle that is garbage-collected without {@link #close()} is still freed (by a
     * {@link java.lang.ref.Cleaner}), but only at some later GC, and a writer's errors are then lost.
     */
    public static class Handle implements AutoCloseable {
        private final NativeRef ref;
        private final java.lang.ref.Cleaner.Cleanable cleanable;
        /** The JSON reply of the open request (e.g. {"kind":"editor",...}); for a model read from
         *  bytes, the reply of its last step (see {@link Ifcnext#openStream}). */
        public volatile String description;

        /**
         * Opens an ABI object.
         *
         * @param request the JSON request, e.g. {"op":"open","path":...}
         */
        protected Handle(String request) {
            try (Arena a = Arena.ofConfined()) {
                MemorySegment out = a.allocate(ADDRESS), j = a.allocate(BYTES);
                int st = (int) NEW.invoke(a.allocateFrom(request), out, j);
                byte[] json = take(j);
                MemorySegment h = out.get(ADDRESS, 0);
                if (st < 0 && !h.equals(MemorySegment.NULL)) CLOSE.invoke(h);
                description = check(st, json);
                ref = new NativeRef(h, CLOSE);
                cleanable = CLEANER.register(this, ref);
            } catch (Throwable t) {
                throw rethrow(t);
            }
        }

        /** The pointer for one call: pair with {@code ref.done()} in a finally block. */
        MemorySegment acquire() {
            MemorySegment h = ref.acquire();
            if (h == null) throw new IfcException("closed", "handle is closed");
            return h;
        }

        /**
         * Whether {@link #close()} was called.
         *
         * @return true once closed
         */
        public boolean isClosed() {
            return ref.get() == null;
        }

        /**
         * Any operation by JSON request, with an optional binary input; returns the JSON and binary replies.
         *
         * @param request JSON request
         * @param input   binary input, or null
         * @return the reply
         */
        public Result callRaw(String request, byte[] input) {
            MemorySegment h = acquire();
            try {
                return Ifcnext.callRaw(h, request, input);
            } finally {
                ref.done(); // a close() meanwhile frees the object now
                java.lang.ref.Reference.reachabilityFence(this); // no Cleaner run during the call
            }
        }

        /**
         * Any operation by JSON request; returns the JSON reply text.
         *
         * @param request JSON request, e.g. {"op":"info"}
         * @return the JSON reply
         */
        public String call(String request) {
            return callRaw(request, null).json();
        }

        /**
         * A streaming operation; errors in the request are thrown here, eagerly.
         *
         * @param request JSON request, e.g. {"op":"elements"}
         * @return the JSON records (close them, e.g. with try-with-resources, if you stop early)
         */
        public Records stream(String request) {
            MemorySegment h = acquire();
            try (Arena a = Arena.ofConfined()) {
                MemorySegment out = a.allocate(ADDRESS), j = a.allocate(BYTES);
                int st = (int) STREAM.invoke(h, a.allocateFrom(request), MemorySegment.NULL, 0L, out, j);
                byte[] json = take(j);
                MemorySegment s = out.get(ADDRESS, 0);
                if (st < 0 && !s.equals(MemorySegment.NULL)) STREAM_CLOSE.invoke(s);
                check(st, json);
                return new Records(s, this);
            } catch (Throwable t) {
                throw rethrow(t);
            } finally {
                ref.done();
                java.lang.ref.Reference.reachabilityFence(this);
            }
        }

        /** Frees the native object. Idempotent: later calls do nothing (no double free). Safe while
         *  other threads are in a call: the object is freed when the last of them returns, and
         *  later calls throw "closed". */
        @Override
        public void close() {
            cleanable.clean();
        }
    }

    static Result callRaw(MemorySegment h, String request, byte[] input) {
        try (Arena a = Arena.ofConfined()) {
            MemorySegment j = a.allocate(BYTES), b = a.allocate(BYTES);
            MemorySegment in = input == null || input.length == 0 ? MemorySegment.NULL : a.allocateFrom(JAVA_BYTE, input);
            int st = (int) CALL.invoke(h, a.allocateFrom(request), in, input == null ? 0L : (long) input.length, j, b);
            byte[] json, bin;
            try {
                json = take(j);
            } finally {
                // freed also when the JSON reply is too large for a Java array
                bin = take(b);
            }
            return new Result(check(st, json), bin);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    /**
     * A lazy sequence of JSON records (text). Closes itself at the end or on an error; close() early
     * to stop, best with try-with-resources so that a {@code break} does not keep the native stream
     * open: {@code try (var rs = h.stream(req)) { for (String r : rs) { ... } }}. A stream that is
     * garbage-collected without close() is freed by a {@link java.lang.ref.Cleaner}, at some later GC.
     */
    public static final class Records implements Iterable<String>, Iterator<String>, AutoCloseable {
        private final NativeRef ref;
        private final java.lang.ref.Cleaner.Cleanable cleanable;
        /** The handle the stream reads; kept reachable (not collected) while the stream is. */
        @SuppressWarnings("unused")
        private final Handle owner;
        private String next;

        Records(MemorySegment s, Handle owner) {
            this.ref = new NativeRef(s, STREAM_CLOSE);
            this.cleanable = CLEANER.register(this, ref);
            this.owner = owner;
        }

        /** This sequence (it can be iterated once). */
        @Override
        public Iterator<String> iterator() {
            return this;
        }

        /** Whether another record follows; fetches it from the native stream. */
        @Override
        public synchronized boolean hasNext() {
            if (next != null) return true;
            MemorySegment s = ref.acquire();
            if (s == null) return false; // closed (here or on another thread): the end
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
            } finally {
                ref.done();
                java.lang.ref.Reference.reachabilityFence(this); // no Cleaner run during the call
            }
        }

        /** The next record's JSON text. */
        @Override
        public synchronized String next() {
            if (!hasNext()) throw new NoSuchElementException();
            String r = next;
            next = null;
            return r;
        }

        /**
         * Whether the native stream was released (closed, exhausted, or failed).
         *
         * @return true once closed
         */
        public boolean isClosed() {
            return ref.get() == null;
        }

        /** Stops the stream early and frees it. Idempotent: later calls do nothing (no double free). */
        @Override
        public void close() {
            cleanable.clean();
        }
    }

    /**
     * A lazy sequence of typed records ({@link ElementRecord}, {@link EntityRecord}) over
     * {@link Records}. Iterate it once. The native stream is freed when the cursor is exhausted
     * (or a record fails), when you close it, or, if you forget, when the cursor is
     * garbage-collected (a {@link java.lang.ref.Cleaner} frees it, at some later GC). When a loop
     * may stop early ({@code break}, {@code return}, an exception), use try-with-resources:
     *
     * <pre>{@code
     * try (var walls = m.elements(List.of("IfcWall"), null, null)) {
     *     for (var w : walls) { if (found(w)) break; }    // the stream is closed here
     * }
     * }</pre>
     *
     * @param <T> the record type
     */
    public static final class Cursor<T> implements Iterable<T>, Iterator<T>, AutoCloseable {
        /** Registered with the Cleaner: freed when unreachable, closed when exhausted. */
        private final Records records;
        private final Function<String, T> wrap;

        Cursor(Records records, Function<String, T> wrap) {
            this.records = records;
            this.wrap = wrap;
        }

        /**
         * Whether the native stream was released (closed, exhausted, or failed).
         *
         * @return true once closed
         */
        public boolean isClosed() {
            return records.isClosed();
        }

        /** This sequence (it can be iterated once). */
        @Override
        public Iterator<T> iterator() {
            return this;
        }

        /** Whether another record follows. */
        @Override
        public boolean hasNext() {
            return records.hasNext();
        }

        /** The next record. */
        @Override
        public T next() {
            return wrap.apply(records.next());
        }

        /**
         * The remaining records, read into a list (the stream is then closed).
         *
         * @return the records
         */
        public List<T> toList() {
            List<T> out = new ArrayList<>();
            while (hasNext()) out.add(next());
            return out;
        }

        /** Stops the stream early and frees it. Idempotent. */
        @Override
        public void close() {
            records.close();
        }
    }

    /** A read-only IFC model. */
    public static final class Model extends Handle {
        Model(String path) {
            super("{\"op\":\"open\",\"path\":" + quote(path) + "}");
        }

        private Model(long size, String name) {
            super("{\"op\":\"open.stream\"" + (size >= 0 ? ",\"size\":" + size : "") + (name != null ? ",\"name\":" + quote(name) : "") + "}");
        }

        private void append(byte[] piece) {
            if (piece.length > 0) callRaw("{\"op\":\"append\"}", piece);
        }

        private Model finish() {
            description = call("{\"op\":\"finish\"}");
            return this;
        }

        /**
         * Schema, entity count, file size and the number of entities of each IFC type.
         *
         * @return the model info
         */
        public ModelInfo info() {
            return new ModelInfo(call("{\"op\":\"info\"}"));
        }

        static final Pattern COUNT = Pattern.compile("\"count\":(\\d+)");

        /**
         * Counts elements; answered from the index when there are no filters.
         *
         * @param types IFC classes, e.g. ["IfcWall", "IfcDoor"] (case-insensitive, subtypes not included); null for all
         * @param where filters, all must match: "Pset_WallCommon.IsExternal=true",
         *              "Qto_WallBaseQuantities.NetVolume&gt;2.5", "storey=Level 1", "Pset_DoorCommon.FireRating?" (exists); or null
         * @return the number of matching elements
         */
        public long count(List<String> types, List<String> where) {
            String js = call(query("count", types, where, null, null));
            Matcher m = COUNT.matcher(js);
            if (!m.find()) throw new IfcException("bad_response", js);
            return Long.parseLong(m.group(1));
        }

        /**
         * Raw entity records by STEP id (#12 is 12) as a JSON array; a missing id gives a JSON null.
         * See {@link #getEntity(long)} for a typed record.
         *
         * @param ids STEP ids
         * @return the JSON array text
         */
        public String get(long... ids) {
            StringBuilder b = new StringBuilder("{\"op\":\"get\",\"ids\":[");
            for (int i = 0; i < ids.length; i++) b.append(i > 0 ? "," : "").append(ids[i]);
            return call(b.append("]}").toString());
        }

        /**
         * One entity by STEP id (#12 is 12), or null when there is none.
         *
         * @param id STEP id
         * @return the entity, or null
         */
        public EntityRecord getEntity(long id) {
            return firstEntity(get(id));
        }

        /**
         * Elements (products with a GlobalId) as a lazy sequence; nothing is held in memory.
         *
         * @param types  IFC classes, e.g. ["IfcWall"]; all elements when null
         * @param where  filters, as for {@link #count}; or null
         * @param select fields to return: id, guid, type, name, storey, container, props, or one
         *               property as "Pset.Name" (read it with {@link ElementRecord#value}); null for the defaults
         * @return the records (close early to stop)
         */
        public Cursor<ElementRecord> elements(List<String> types, List<String> where, List<String> select) {
            return new Cursor<>(stream(query("elements", types, where, select, null)), ElementRecord::new);
        }

        /**
         * Elements as a lazy sequence, at most {@code limit} of them.
         *
         * @param types  IFC classes; all elements when null
         * @param where  filters, as for {@link #count}; or null
         * @param select fields to return (see {@link #elements(List, List, List)}); or null
         * @param limit  stop after this many records
         * @return the records (close early to stop)
         */
        public Cursor<ElementRecord> elements(List<String> types, List<String> where, List<String> select, int limit) {
            return new Cursor<>(stream(query("elements", types, where, select, limit)), ElementRecord::new);
        }

        /**
         * Every entity of one IFC type (or all), as a lazy sequence of raw records.
         *
         * @param type an IFC type such as "IfcCartesianPoint"; every entity when null
         * @return the records (close early to stop)
         */
        public Cursor<EntityRecord> entities(String type) {
            return new Cursor<>(stream(type == null ? "{\"op\":\"entities\"}" : "{\"op\":\"entities\",\"type\":" + quote(type) + "}"),
                    EntityRecord::new);
        }

        /**
         * Counts (and sums) elements grouped by fields, like SQL GROUP BY.
         *
         * @param by    grouping fields: storey, type, name, or a property "Pset.Name"
         * @param types IFC classes to include; null for all
         * @param where filters, as for {@link #count}; or null
         * @param sum   numeric properties to add up per group, e.g. "Qto_WallBaseQuantities.NetVolume"; or null
         * @return the groups
         */
        public GroupResult group(List<String> by, List<String> types, List<String> where, List<String> sum) {
            return new GroupResult(call(request("group", fields(null, "by", by, "types", types, "where", where, "sum", sum))));
        }

        /**
         * Counts elements of {@code types} grouped by fields.
         *
         * @param by    grouping fields: storey, type, name, or a property "Pset.Name"
         * @param types IFC classes to include; null for all
         * @return the groups
         */
        public GroupResult group(List<String> by, List<String> types) {
            return group(by, types, null, null);
        }

        /**
         * Counts all elements grouped by fields.
         *
         * @param by grouping fields: storey, type, name, or a property "Pset.Name"
         * @return the groups
         */
        public GroupResult group(List<String> by) {
            return group(by, null, null, null);
        }

        /**
         * The spatial structure: project, site, building, storeys, spaces and the elements in them.
         *
         * @return one root per IfcProject; each object appears once
         */
        public List<TreeNode> tree() {
            List<TreeNode> roots = new ArrayList<>();
            if (parse(call("{\"op\":\"tree\"}")) instanceof List<?> l) {
                for (Object n : l) roots.add(new TreeNode(n));
            }
            return Collections.unmodifiableList(roots);
        }

        /**
         * The project's units, and the unit of each property field that has one (the unit
         * named on the property, else the project's unit of the value's kind).
         *
         * @param fields "Pset.Property" names, as for {@code elements(select)}; null for none
         * @return the units
         */
        public UnitsResult units(List<String> fields) {
            return new UnitsResult(call("{\"op\":\"units\",\"fields\":" + array(fields == null ? List.of() : fields) + "}"));
        }

        /**
         * The project's units by unit type.
         *
         * @return the units ({@link UnitsResult#fields()} is empty)
         */
        public UnitsResult units() {
            return units(null);
        }

        /**
         * Clash detection inside this model: hard clashes, clearance and duplicates
         * ({@link Ifcnext#clash(List, List)} checks several files together).
         *
         * @param tests the tests, each a map, e.g. Map.of("kind", "hard"): name, kind (hard, clearance,
         *              duplicate), tolerance (m), a/b selections (models, types, where), ignore (same,
         *              related, same_model) and limit (see docs/ABI.md)
         * @param name  the model's name in the report; null: the file name without .ifc
         * @return the report
         */
        public ClashReport clash(List<?> tests, String name) {
            return new ClashReport(call(request("clash", fields(null, "tests", tests, "name", name))));
        }

        /**
         * Clash detection inside this model, named after its file.
         *
         * @param tests the tests, each a map, e.g. Map.of("kind", "hard")
         * @return the report
         */
        public ClashReport clash(List<?> tests) {
            return clash(tests, null);
        }

        /**
         * Converts this model to another format, written to {@code output} (its extension gives the format
         * unless {@code options} has "format"): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb),
         * a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
         *
         * @param output  the file to write
         * @param options the JSON fields of docs/ABI.md, "convert" (types, where, tables, wide, select,
         *                overwrite, activities, y_up, center, ...), or null for the defaults
         * @return the report
         * @throws IfcException code "exists" when the file exists and overwrite is off; "bad_request" for a bad
         *                      option or a model the format cannot hold (XER without tasks, ...)
         */
        public ConvertReport convert(String output, Map<String, ?> options) {
            return new ConvertReport(call(request("convert", convertFields(options, "output", output))));
        }

        /**
         * Converts this model with the default options (see {@link #convert(String, Map)}).
         *
         * @param output the file to write
         * @return the report
         */
        public ConvertReport convert(String output) {
            return convert(output, null);
        }

        /**
         * Converts this model to bytes in memory (every format but obj and duckdb; a GLB is never split and a
         * glTF embeds its buffer).
         *
         * @param format  csv, tsv, json, ndjson, xlsx, sqlite, parquet, xer, stl, glb, gltf or usd
         * @param options as for {@link #convert(String, Map)}, or null
         * @return the bytes and their report
         */
        public ConvertedBytes convertBytes(String format, Map<String, ?> options) {
            Map<String, Object> f = convertFields(options, "format", format);
            f.remove("output");
            Result r = callRaw(request("convert", f), null);
            return new ConvertedBytes(r.bin(), new ConvertReport(r.json()));
        }

        /**
         * Checks this model's data against rules. A rule is a formula over an element's attributes, properties
         * and relations, with regular expressions; a missing value is null, and a check that reads null counts
         * as "missing", not as passed.
         *
         * @param rules   a list of rules (strings "TYPES: FORMULA" or maps with types, where, if, check, message,
         *                severity, id, name), a rule set map {"name", "rules"}, or text (JSON, an IDS file, a CSV check table, or one formula per line)
         * @param options the JSON fields of docs/ABI.md, "validate" (max_failures, values, ids, only, severity,
         *                format "json", "csv" or "text"), or null for the defaults
         * @return the report (with format csv or text: {@link ValidationReport#ok()} and {@link ValidationReport#text()})
         * @throws IfcException code "bad_request" for a rule that does not compile
         */
        public ValidationReport validate(Object rules, Map<String, ?> options) {
            return new ValidationReport(call(request("validate", convertFields(options, "rules", rules))));
        }

        /**
         * Checks this model's data against rules with the default options (see {@link #validate(Object, Map)}).
         *
         * @param rules a list of rules, a rule set map or text
         * @return the report
         */
        public ValidationReport validate(Object rules) {
            return validate(rules, null);
        }

        /**
         * The value of a formula on each element (or once, for a model formula); try a formula before
         * writing a rule.
         *
         * @param formula the formula, e.g. "[Host].[Name]"
         * @param types   entity types, or null for every element
         * @param where   filters (FIELD OP VALUE), or null
         * @param limit   at most this many elements, or null
         * @return one value per element: id, type, name, and value or error
         * @throws IfcException code "bad_request" for a formula that does not compile
         */
        public List<FormulaValue> evaluate(String formula, List<String> types, List<String> where, Integer limit) {
            Object reply = parse(call(request("evaluate", fields(null, "formula", formula, "types", types, "where", where, "limit", limit))));
            List<FormulaValue> out = new ArrayList<>();
            if (reply instanceof Map<?, ?> m && m.get("values") instanceof List<?> l) {
                for (Object x : l) out.add(new FormulaValue(x));
            }
            return Collections.unmodifiableList(out);
        }

        /**
         * The value of a formula on each element of {@code types}.
         *
         * @param formula the formula
         * @param types   entity types, or null for every element
         * @return one value per element
         */
        public List<FormulaValue> evaluate(String formula, List<String> types) {
            return evaluate(formula, types, null, null);
        }

        /**
         * The value of a formula on every element (or once, for a model formula).
         *
         * @param formula the formula
         * @return one value per element
         */
        public List<FormulaValue> evaluate(String formula) {
            return evaluate(formula, null, null, null);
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

    /** The first record of a "get" reply (a JSON array), or null. */
    static EntityRecord firstEntity(String getReply) {
        Object v = parse(getReply);
        if (v instanceof List<?> l && !l.isEmpty() && l.get(0) instanceof Map<?, ?> r) return new EntityRecord(r);
        return null;
    }

    /**
     * Opens an IFC file (STEP, .ifc). Throws {@link IfcException} when it cannot be read.
     *
     * @param path path of the .ifc file
     * @return the model (close it, e.g. with try-with-resources)
     */
    public static Model open(String path) {
        return new Model(path);
    }

    /**
     * Opens an IFC model held in memory (plain or gzip), with no file on disk.
     *
     * @param data the whole file, or the file compressed with gzip
     * @param name what the description's "path" shows (e.g. the object's URL), or null
     * @return the model (close it, e.g. with try-with-resources)
     */
    public static Model openBytes(byte[] data, String name) {
        Model m = new Model(data.length, name);
        try {
            m.append(data);
            return m.finish();
        } catch (RuntimeException e) {
            m.close();
            throw e;
        }
    }

    /**
     * Opens an IFC model held in memory (plain or gzip).
     *
     * @param data the whole file, or the file compressed with gzip
     * @return the model
     */
    public static Model openBytes(byte[] data) {
        return openBytes(data, null);
    }

    /**
     * Opens an IFC model from a stream, read 1 MB at a time (plain or gzip): a file, an HTTP
     * response body ({@code HttpClient} with {@code BodyHandlers.ofInputStream()}), an S3
     * {@code getObject} stream, an Azure {@code BlobClient.openInputStream()}, ... Only one piece
     * is held in Java memory at a time. The stream is read to its end, not closed.
     *
     * @param in   the stream
     * @param size bytes expected (e.g. Content-Length), so memory is reserved once; -1 if unknown
     * @param name what the description's "path" shows (e.g. the object's URL), or null
     * @return the model (close it, e.g. with try-with-resources)
     * @throws java.io.UncheckedIOException when reading the stream fails
     */
    public static Model openStream(java.io.InputStream in, long size, String name) {
        Model m = new Model(size, name);
        try {
            byte[] buf = new byte[1 << 20];
            for (int n; (n = in.read(buf)) > 0; ) m.append(n == buf.length ? buf : java.util.Arrays.copyOf(buf, n));
            return m.finish();
        } catch (java.io.IOException e) {
            m.close();
            throw new java.io.UncheckedIOException(e);
        } catch (RuntimeException e) {
            m.close();
            throw e;
        }
    }

    /**
     * Opens an IFC model from a stream (plain or gzip), size unknown.
     *
     * @param in the stream
     * @return the model
     */
    public static Model openStream(java.io.InputStream in) {
        return openStream(in, -1, null);
    }

    /**
     * The building operations shared by {@link Writer} and {@link Editor}.
     *
     * <p>Lengths are in the file's units; heights (base, elevation, sill, z of beam/box) are
     * relative to the storey; building operations use the last storey unless the field "storey"
     * names another. {@code fields} are extra request fields (name, material, type, color, psets,
     * quantities, key, ...; see docs/ABI.md "Writer"): a plain map or a typed option builder such as
     * {@link ElementFields}, {@link WallOptions} or {@link SlabOptions} (they are maps); null values
     * are dropped. Methods with an id reply return the id; element-like operations return an
     * {@link ElementResult}.
     */
    public abstract static class Building extends Handle {
        /**
         * Opens the ABI object.
         *
         * @param request the JSON request
         */
        protected Building(String request) {
            super(request);
        }

        /**
         * Any writer operation; returns the JSON reply.
         *
         * @param op     operation name, e.g. "wall"
         * @param fields request fields, or null
         * @return the JSON reply text
         */
        public String call(String op, Map<String, ?> fields) {
            return call(request(op, fields));
        }

        /**
         * A building storey; later operations go to it.
         *
         * @param name      storey name
         * @param elevation elevation in file units
         * @param fields    extra fields, or null
         * @return the storey id
         */
        public long storey(String name, double elevation, Map<String, ?> fields) {
            return jsonLong(call("storey", fields(fields, "name", name, "elevation", elevation)), "id");
        }

        /**
         * A building storey; later operations go to it.
         *
         * @param name      storey name
         * @param elevation elevation in file units
         * @return the storey id
         */
        public long storey(String name, double elevation) {
            return storey(name, elevation, null);
        }

        /**
         * A material (reuse it by name or id in the field "material").
         *
         * @param name   material name
         * @param color  [r,g,b] or [r,g,b,a] (0..1), or null
         * @param fields extra fields, or null
         * @return the material id
         */
        public long material(String name, Object color, Map<String, ?> fields) {
            return jsonLong(call("material", fields(fields, "name", name, "color", color)), "id");
        }

        /**
         * A material without a colour.
         *
         * @param name material name
         * @return the material id
         */
        public long material(String name) {
            return material(name, null, null);
        }

        /**
         * An element type, e.g. type("IfcWallType", "WT-200", null).
         *
         * @param ifcClass the type class, e.g. "IfcWallType"
         * @param name     type name
         * @param fields   extra fields (psets, predefined_type, ...), or null
         * @return the type id
         */
        public long type(String ifcClass, String name, Map<String, ?> fields) {
            return jsonLong(call("type", fields(fields, "class", ifcClass, "name", name)), "id");
        }

        /**
         * A triangle mesh (flat x,y,z list and 0-based triangle indices); returns the geometry item.
         *
         * @param positions flat x,y,z coordinates
         * @param indices   0-based triangle vertex indices
         * @param color     [r,g,b] or [r,g,b,a] (0..1), or null
         * @return the geometry item id (use it in the field "items")
         */
        public long mesh(double[] positions, int[] indices, Object color) {
            return jsonLong(call("mesh", fields(null, "positions", positions, "indices", indices, "color", color)), "item");
        }

        /**
         * A triangle mesh without a colour.
         *
         * @param positions flat x,y,z coordinates
         * @param indices   0-based triangle vertex indices
         * @return the geometry item id
         */
        public long mesh(double[] positions, int[] indices) {
            return mesh(positions, indices, null);
        }

        /**
         * An extruded profile; {@code fields}: position, direction, color. Returns the geometry item.
         *
         * @param profile the profile, e.g. {"rect":[w,h]} (see docs/ABI.md)
         * @param depth   extrusion depth
         * @param fields  position, direction, color; or null
         * @return the geometry item id
         */
        public long extrusion(Map<String, ?> profile, double depth, Map<String, ?> fields) {
            return jsonLong(call("extrusion", fields(fields, "profile", profile, "depth", depth)), "item");
        }

        /**
         * An extruded profile.
         *
         * @param profile the profile
         * @param depth   extrusion depth
         * @return the geometry item id
         */
        public long extrusion(Map<String, ?> profile, double depth) {
            return extrusion(profile, depth, null);
        }

        /**
         * Any element in world coordinates (items, extrusions, meshes, placement, openings, ...).
         *
         * @param ifcClass IFC class, e.g. "IfcFurniture"
         * @param fields   element fields ({@link ElementFields} or a map), or null
         * @return the element's id and GlobalId
         */
        public ElementResult element(String ifcClass, Map<String, ?> fields) {
            return new ElementResult(call("element", fields(fields, "class", ifcClass)));
        }

        /**
         * Cut an opening into {@code host} (geometry as for element); field "fill": an element id or request.
         *
         * @param host   the element to cut
         * @param fields geometry and "fill"; or null
         * @return the opening's id and its fill
         */
        public OpeningRef opening(long host, Map<String, ?> fields) {
            return new OpeningRef(call("opening", fields(fields, "host", host)));
        }

        /**
         * A property set ({@code properties}) or quantity set ({@code quantities}); returns its id.
         *
         * @param element    the element
         * @param name       set name, e.g. "Pset_WallCommon"
         * @param properties name to value, or null
         * @param quantities name to value, or null
         * @return the set id
         */
        public long pset(long element, String name, Map<String, ?> properties, Map<String, ?> quantities) {
            return jsonLong(call("pset", fields(null, "element", element, "name", name,
                    "properties", properties, "quantities", quantities)), "id");
        }

        /**
         * A straight wall; field "openings" ({@link WallOptions#opening}) adds doors and windows.
         *
         * @param start     start point [x, y]
         * @param end       end point [x, y]
         * @param thickness wall thickness
         * @param height    wall height
         * @param fields    {@link WallOptions} or a map, or null
         * @return the wall's id, GlobalId and openings
         */
        public ElementResult wall(double[] start, double[] end, double thickness, double height, Map<String, ?> fields) {
            return new ElementResult(call("wall", fields(fields, "start", start, "end", end, "thickness", thickness, "height", height)));
        }

        /**
         * A straight wall.
         *
         * @param start     start point [x, y]
         * @param end       end point [x, y]
         * @param thickness wall thickness
         * @param height    wall height
         * @return the wall's id and GlobalId
         */
        public ElementResult wall(double[] start, double[] end, double thickness, double height) {
            return wall(start, end, thickness, height, null);
        }

        /**
         * A slab from {@code rect} [x0,y0,x1,y1] (or field "outline": [[x,y],...]); top at "elevation"; field "class" for IfcRoof, ...
         *
         * @param thickness slab thickness
         * @param rect      [x0, y0, x1, y1], or null with an outline
         * @param fields    {@link SlabOptions} or a map, or null
         * @return the slab's id and GlobalId
         */
        public ElementResult slab(double thickness, double[] rect, Map<String, ?> fields) {
            return new ElementResult(call("slab", fields(fields, "thickness", thickness, "rect", rect)));
        }

        /**
         * A rectangular slab.
         *
         * @param thickness slab thickness
         * @param rect      [x0, y0, x1, y1]
         * @return the slab's id and GlobalId
         */
        public ElementResult slab(double thickness, double[] rect) {
            return slab(thickness, rect, null);
        }

        /**
         * A space from {@code rect} [x0,y0,x1,y1] (or field "outline").
         *
         * @param height space height
         * @param rect   [x0, y0, x1, y1], or null with an outline
         * @param fields {@link SpaceOptions} or a map (name = room number, long_name = room name), or null
         * @return the space's id and GlobalId
         */
        public ElementResult space(double height, double[] rect, Map<String, ?> fields) {
            return new ElementResult(call("space", fields(fields, "height", height, "rect", rect)));
        }

        /**
         * A rectangular space.
         *
         * @param height space height
         * @param rect   [x0, y0, x1, y1]
         * @return the space's id and GlobalId
         */
        public ElementResult space(double height, double[] rect) {
            return space(height, rect, null);
        }

        /**
         * A column at [x,y]; fields "width"/"depth" (rectangle) or "diameter"; "rotation" in degrees.
         *
         * @param at     position [x, y]
         * @param height column height
         * @param fields {@link ColumnOptions} or a map, or null
         * @return the column's id and GlobalId
         */
        public ElementResult column(double[] at, double height, Map<String, ?> fields) {
            return new ElementResult(call("column", fields(fields, "at", at, "height", height)));
        }

        /**
         * A beam between two [x,y,z] points; field "justify".
         *
         * @param start  start point [x, y, z]
         * @param end    end point [x, y, z]
         * @param width  section width
         * @param height section height
         * @param fields {@link BeamOptions} or a map, or null
         * @return the beam's id and GlobalId
         */
        public ElementResult beam(double[] start, double[] end, double width, double height, Map<String, ?> fields) {
            return new ElementResult(call("beam", fields(fields, "start", start, "end", end, "width", width, "height", height)));
        }

        /**
         * A beam between two [x,y,z] points.
         *
         * @param start  start point [x, y, z]
         * @param end    end point [x, y, z]
         * @param width  section width
         * @param height section height
         * @return the beam's id and GlobalId
         */
        public ElementResult beam(double[] start, double[] end, double width, double height) {
            return beam(start, end, width, height, null);
        }

        /**
         * A box-shaped element (furniture, equipment, ...) from its min and max corners.
         *
         * @param ifcClass IFC class, e.g. "IfcFurniture"
         * @param min      min corner [x, y, z]
         * @param max      max corner [x, y, z]
         * @param fields   {@link ElementFields} or a map, or null
         * @return the element's id and GlobalId
         */
        public ElementResult box(String ifcClass, double[] min, double[] max, Map<String, ?> fields) {
            return new ElementResult(call("box", fields(fields, "class", ifcClass, "min", min, "max", max)));
        }

        /**
         * A box-shaped element from its min and max corners.
         *
         * @param ifcClass IFC class
         * @param min      min corner [x, y, z]
         * @param max      max corner [x, y, z]
         * @return the element's id and GlobalId
         */
        public ElementResult box(String ifcClass, double[] min, double[] max) {
            return box(ifcClass, min, max, null);
        }

    }

    /**
     * Creates an IFC file ({"op":"writer.new"}). Every method writes at once; {@link #finish()}
     * (or close(), e.g. leaving try-with-resources) completes the file.
     */
    public static final class Writer extends Building {
        private WriteSummary summary;

        /**
         * Creates the file.
         *
         * @param path    output path
         * @param schema  "IFC4" (default), "IFC2X3" or "IFC4X3"
         * @param units   "m", "cm", "mm", "ft" or "in"
         * @param options {@link WriterOptions} or a map (project, site, author, ...), or null
         */
        public Writer(String path, String schema, String units, Map<String, ?> options) {
            super(request("writer.new", fields(options, "path", path, "schema", schema, "units", units)));
        }

        /**
         * Creates an IFC4 file.
         *
         * @param path  output path
         * @param units "m", "cm", "mm", "ft" or "in"
         */
        public Writer(String path, String units) {
            this(path, "IFC4", units, null);
        }

        /**
         * Creates an IFC4 file in metres.
         *
         * @param path output path
         */
        public Writer(String path) {
            this(path, "IFC4", "m", null);
        }

        /**
         * Complete the file; returns what was written. Cached: later calls return it again.
         *
         * @return the summary
         */
        public WriteSummary finish() {
            if (summary == null) summary = new WriteSummary(call("finish", null));
            return summary;
        }

        /**
         * Finishes the file if not finished yet, then frees the handle (always). Idempotent.
         * A writer left to the garbage collector is only freed: it is never finished, so no file is
         * written. Close it, e.g. with try-with-resources.
         *
         * @throws IfcException when finishing the file fails (the handle is freed anyway)
         */
        @Override
        public void close() {
            if (isClosed()) return;
            try {
                if (summary == null) finish();
            } finally {
                super.close();
            }
        }

        /**
         * Frees the handle without finishing the file: no file appears at the path (unless
         * {@link #finish()} already succeeded). Idempotent; later operations throw "closed".
         * try-with-resources cannot tell an exception from a normal exit, so to publish only on
         * success call {@code abort()} in a {@code catch} block before rethrowing.
         */
        public void abort() {
            if (!isClosed()) super.close();
        }
    }

    /**
     * Creates an IFC file; see {@link Writer#Writer(String, String, String, Map)}.
     *
     * @param path    output path
     * @param schema  "IFC4", "IFC2X3" or "IFC4X3"
     * @param units   "m", "cm", "mm", "ft" or "in"
     * @param options {@link WriterOptions} or a map, or null
     * @return the writer
     */
    public static Writer writer(String path, String schema, String units, Map<String, ?> options) {
        return new Writer(path, schema, units, options);
    }

    /**
     * Creates an IFC4 file in metres.
     *
     * @param path output path
     * @return the writer
     */
    public static Writer writer(String path) {
        return new Writer(path);
    }

    /**
     * Write a whole IFC file in one call: writer options (schema, units, project, ...) plus a list
     * of operations ({"op":"wall",...}). The file appears only when every operation succeeded;
     * otherwise throws IfcException (bad_request, message "ops[i] (op): ...").
     *
     * @param path    output path
     * @param ops     operations, each a map with "op"
     * @param options {@link WriterOptions} or a map (schema, units, project, ...), or null
     * @return the path, summary and per-operation replies
     */
    public static CreateResult create(String path, List<?> ops, Map<String, ?> options) {
        Map<String, Object> f = fields(options, "path", path);
        f.put("ops", ops);
        return new CreateResult(call(request("create", f)));
    }

    /**
     * Write a whole IFC file in one call, with default options.
     *
     * @param path output path
     * @param ops  operations, each a map with "op"
     * @return the path, summary and per-operation replies
     */
    public static CreateResult create(String path, List<?> ops) {
        return create(path, ops, null);
    }

    /**
     * Edits an existing IFC file ({"op":"editor.open"}): change attributes, properties and
     * quantities, delete elements, add new ones with the building operations (storey-local
     * coordinates, in the file's units). Nothing is written until {@link #save}. Elements are
     * entity ids ({@code Long}) or GlobalIds ({@code String}); a null value clears an attribute or
     * removes a property.
     */
    public static final class Editor extends Building {
        /**
         * Opens a file for editing.
         *
         * @param path the .ifc file
         */
        public Editor(String path) {
            super(request("editor.open", fields(null, "path", path)));
        }

        /**
         * One attribute (Name, Description, ObjectType, Tag, PredefinedType, ... or an index).
         *
         * @param id        entity id
         * @param attribute attribute name or index
         * @param value     new value; null clears it
         * @return the entity and the attribute indexes set
         */
        public AttributeResult setAttribute(long id, String attribute, Object value) {
            Map<String, Object> a = new LinkedHashMap<>();
            a.put(attribute, value);
            return setAttributes(id, a);
        }

        /**
         * Several attributes at once.
         *
         * @param id         entity id
         * @param attributes attribute name to value (null clears)
         * @return the entity and the attribute indexes set
         */
        public AttributeResult setAttributes(long id, Map<String, ?> attributes) {
            return new AttributeResult(call("set_attribute", fields(null, "id", id, "attributes", attributes)));
        }

        /**
         * One property of {@code element} in {@code pset} (the set is created when missing).
         *
         * @param element entity id (Long) or GlobalId (String)
         * @param pset    property set name
         * @param name    property name
         * @param value   new value; null removes the property
         * @return the element, the set and whether it was created
         */
        public PropertySetResult setProperty(Object element, String pset, String name, Object value) {
            Map<String, Object> p = new LinkedHashMap<>();
            p.put(name, value);
            return setProperties(element, pset, p);
        }

        /**
         * Several properties of one set.
         *
         * @param element    entity id (Long) or GlobalId (String)
         * @param pset       property set name
         * @param properties name to value (null removes)
         * @return the element, the set and whether it was created
         */
        public PropertySetResult setProperties(Object element, String pset, Map<String, ?> properties) {
            return new PropertySetResult(call("set_property", fields(null, "element", element, "pset", pset, "properties", properties)), "pset");
        }

        /**
         * One quantity; {@code kind} (length, area, volume, count, weight, time) may be null to infer it from the name.
         *
         * @param element entity id (Long) or GlobalId (String)
         * @param qto     quantity set name
         * @param name    quantity name
         * @param value   the value
         * @param kind    length, area, volume, count, weight, time; or null
         * @return the element, the quantity set and whether it was created
         */
        public PropertySetResult setQuantity(Object element, String qto, String name, double value, String kind) {
            return new PropertySetResult(call("set_quantity", fields(null, "element", element, "qto", qto, "name", name, "value", value, "kind", kind)), "qto");
        }

        /**
         * One quantity, its kind inferred from the name.
         *
         * @param element entity id (Long) or GlobalId (String)
         * @param qto     quantity set name
         * @param name    quantity name
         * @param value   the value
         * @return the element, the quantity set and whether it was created
         */
        public PropertySetResult setQuantity(Object element, String qto, String name, double value) {
            return setQuantity(element, qto, name, value, null);
        }

        /**
         * Several quantities of one set.
         *
         * @param element    entity id (Long) or GlobalId (String)
         * @param qto        quantity set name
         * @param quantities {name: number or {"type", "value"}}
         * @return the element, the quantity set and whether it was created
         */
        public PropertySetResult setQuantities(Object element, String qto, Map<String, ?> quantities) {
            return new PropertySetResult(call("set_quantity", fields(null, "element", element, "qto", qto, "quantities", quantities)), "qto");
        }

        /**
         * Delete elements (ids or GlobalIds) with what only they use (openings, fillings, placements,
         * geometry, relationships).
         *
         * @param ids entity ids (Long) or GlobalIds (String)
         * @return what was deleted
         */
        public DeleteResult delete(Object... ids) {
            return new DeleteResult(call("delete_element", fields(null, "ids", List.of(ids))));
        }

        /**
         * The current (edited) records as a JSON array; deleted ids are null.
         * See {@link #getEntity(long)} for a typed record.
         *
         * @param ids entity ids
         * @return the JSON array text
         */
        public String get(long... ids) {
            return call("get", fields(null, "ids", ids));
        }

        /**
         * One entity as currently edited, or null when it does not exist (or was deleted).
         *
         * @param id entity id
         * @return the entity, or null
         */
        public EntityRecord getEntity(long id) {
            return firstEntity(get(id));
        }

        /**
         * The editor's state: the file, entity counts, what changed, the next id.
         *
         * @return the status
         */
        public EditorStatus status() {
            return new EditorStatus(call("status", null));
        }

        /**
         * Write the edits to {@code path} (null: the opened file, replaced atomically). An existing
         * path is an "exists" error unless {@code overwrite}.
         *
         * @param path      output path, or null for in place
         * @param overwrite replace an existing file
         * @return what was written
         */
        public SaveResult save(String path, boolean overwrite) {
            return new SaveResult(call("save", fields(null, "path", path, "overwrite", overwrite ? Boolean.TRUE : null)));
        }

        /**
         * Write the edits to a new file.
         *
         * @param path output path (must not exist)
         * @return what was written
         */
        public SaveResult save(String path) {
            return save(path, false);
        }

        /**
         * Write the edits in place (atomically).
         *
         * @return what was written
         */
        public SaveResult save() {
            return save(null, false);
        }
    }

    /**
     * Opens a file for editing.
     *
     * @param path the .ifc file
     * @return the editor
     */
    public static Editor editor(String path) {
        return new Editor(path);
    }

    /**
     * Edit an IFC file in one call: the operations ({"op":"set_property",...} or any building
     * operation) run in order and are saved to {@code output} (null: in place) only when every
     * one succeeded; otherwise throws IfcException ("ops[i] (op): ...").
     *
     * @param path      the .ifc file
     * @param ops       operations, each a map with "op"
     * @param output    output path, or null for in place
     * @param overwrite replace an existing output file
     * @return the path, per-operation replies and what was saved
     */
    public static EditResult edit(String path, List<?> ops, String output, boolean overwrite) {
        Map<String, Object> f = fields(null, "path", path, "output", output, "overwrite", overwrite ? Boolean.TRUE : null);
        f.put("ops", ops);
        return new EditResult(call(request("edit", f)));
    }

    /**
     * Edit an IFC file in place in one call.
     *
     * @param path the .ifc file
     * @param ops  operations, each a map with "op"
     * @return the path, per-operation replies and what was saved
     */
    public static EditResult edit(String path, List<?> ops) {
        return edit(path, ops, null, false);
    }

    /**
     * Clash detection across files: opens {@code models} and runs {@code tests} on them together.
     *
     * @param models path strings, or maps {"path": ..., "name": ...} (give names when the same file is passed twice)
     * @param tests  the tests, each a map, as for {@link Model#clash(List, String)}
     * @return the report
     */
    public static ClashReport clash(List<?> models, List<?> tests) {
        return new ClashReport(call(request("clash", fields(null, "models", models, "tests", tests))));
    }

    /** The options of a conversion with fixed fields on top (they win). */
    static Map<String, Object> convertFields(Map<String, ?> options, Object... kv) {
        Map<String, Object> m = new LinkedHashMap<>();
        if (options != null) m.putAll(options);
        for (int i = 0; i + 1 < kv.length; i += 2) m.put((String) kv[i], kv[i + 1]);
        return m;
    }

    /**
     * Converts the IFC file {@code path} to {@code output} without keeping it open
     * (see {@link Model#convert(String, Map)}).
     *
     * @param path    the IFC file
     * @param output  the file to write
     * @param options as for {@link Model#convert(String, Map)}, or null
     * @return the report
     */
    public static ConvertReport convert(String path, String output, Map<String, ?> options) {
        return new ConvertReport(call(request("convert", convertFields(options, "path", path, "output", output))));
    }

    /**
     * Converts the IFC file {@code path} to {@code output} with the default options.
     *
     * @param path   the IFC file
     * @param output the file to write
     * @return the report
     */
    public static ConvertReport convert(String path, String output) {
        return convert(path, output, null);
    }

    /**
     * The formats {@link #convert(String, String, Map)} writes.
     *
     * @return the formats
     */
    public static List<ConvertFormat> convertFormats() {
        Object reply = parse(call("{\"op\":\"convert\",\"formats\":true}"));
        List<ConvertFormat> out = new ArrayList<>();
        if (reply instanceof Map<?, ?> m && m.get("formats") instanceof List<?> l) {
            for (Object x : l) out.add(new ConvertFormat(x));
        }
        return Collections.unmodifiableList(out);
    }

    /**
     * Checks the IFC file {@code path} against rules without keeping it open
     * (see {@link Model#validate(Object, Map)}).
     *
     * @param path    the IFC file
     * @param rules   a list of rules, a rule set map or text
     * @param options as for {@link Model#validate(Object, Map)}, or null
     * @return the report
     */
    public static ValidationReport validate(String path, Object rules, Map<String, ?> options) {
        return new ValidationReport(call(request("validate", convertFields(options, "path", path, "rules", rules))));
    }

    /**
     * Checks the IFC file {@code path} against rules with the default options.
     *
     * @param path  the IFC file
     * @param rules a list of rules, a rule set map or text
     * @return the report
     */
    public static ValidationReport validate(String path, Object rules) {
        return validate(path, rules, null);
    }

    /**
     * Compiles a validation formula without a model.
     *
     * @param formula the formula; null lists every function name ({@link FormulaCheck#functions()})
     * @return ok with the fields it reads, or not ok with the problem
     */
    public static FormulaCheck checkFormula(String formula) {
        return new FormulaCheck(call(request("validate_check", fields(null, "formula", formula))));
    }

    /**
     * Every function name a validation formula can use.
     *
     * @return the reply, with {@link FormulaCheck#functions()}
     */
    public static FormulaCheck checkFormula() {
        return checkFormula(null);
    }

    /**
     * A stateless operation, e.g. call("{\"op\":\"version\"}").
     *
     * @param request JSON request
     * @return the JSON reply text
     */
    public static String call(String request) {
        return callRaw(MemorySegment.NULL, request, null).json();
    }

    /**
     * The ABI and library versions and every operation.
     *
     * @return the version info
     */
    public static VersionInfo version() {
        return new VersionInfo(call("{\"op\":\"version\"}"));
    }

    /**
     * Changes where the library's log records go, for the whole process; with only nulls it
     * only reports. A null argument keeps its value; {@link #stopLogFile()} stops writing to a
     * file. The environment variables IFCNEXT_LOG and IFCNEXT_LOG_FILE set the same at start-up.
     *
     * @param level  off, error, warn, info, debug or trace; null keeps the level
     * @param file   a file to append the records to; null keeps the current file
     * @param stderr print the records on stderr; null keeps the setting
     * @return the log configuration
     * @throws IfcException bad_request for a bad level; io when the file cannot be opened (nothing changes)
     */
    public static LogConfig setLog(String level, String file, Boolean stderr) {
        return new LogConfig(call(request("log", fields(null, "level", level, "file", file, "stderr", stderr))));
    }

    /**
     * Stops writing log records to a file (the level and stderr output are unchanged).
     *
     * @return the log configuration
     */
    public static LogConfig stopLogFile() {
        return new LogConfig(call("{\"op\":\"log\",\"file\":null}"));
    }

    /**
     * The log records after sequence number {@code since}, oldest first (the last 500 are kept).
     * To follow the log, pass the {@link LogRecord#seq()} of the last record seen (or
     * {@link LogConfig#seq()}).
     *
     * @param since a record's sequence number; 0 returns every record kept
     * @return the records
     */
    public static List<LogRecord> logRecords(long since) {
        LogConfig c = new LogConfig(call(request("log", fields(null, "since", since))));
        List<LogRecord> out = new ArrayList<>();
        for (Object r : c.items("records")) out.add(new LogRecord(r));
        return Collections.unmodifiableList(out);
    }

    /**
     * The diagnostics report: version, platform, build, log configuration, names of the
     * environment variables set, the last 200 log records and the last error. Attach it to bug
     * reports: it contains no model contents or secrets.
     *
     * @return the report
     */
    public static DiagnosticsReport diagnostics() {
        return new DiagnosticsReport(call("{\"op\":\"diagnostics\"}"));
    }

    /**
     * The diagnostics report with the last {@code recent} log records (at most 500). Attach it to
     * bug reports: it contains no model contents or secrets.
     *
     * @param recent how many of the last log records to include
     * @return the report
     */
    public static DiagnosticsReport diagnostics(int recent) {
        return new DiagnosticsReport(call(request("diagnostics", fields(null, "recent", recent))));
    }

    // ---- typed replies ------------------------------------------------------

    /**
     * A reply with typed getters. The raw JSON stays available: {@link #json()} (also
     * {@link #toString()}), {@link #get(String)}, {@link #has(String)} and {@link #asMap()}.
     */
    public abstract static class JsonView {
        private String text;
        private final Map<String, Object> fields;

        /** Wraps JSON text (a String) or an already parsed object (a Map). */
        @SuppressWarnings("unchecked")
        JsonView(Object json) {
            Object v = json;
            if (json instanceof String s) {
                text = s;
                v = parse(s);
            }
            fields = v instanceof Map<?, ?> ? Collections.unmodifiableMap((Map<String, Object>) v) : Map.of();
        }

        /**
         * The reply as JSON text (as the library sent it, for top-level replies).
         *
         * @return JSON text
         */
        public String json() {
            if (text == null) text = Ifcnext.json(fields);
            return text;
        }

        /**
         * A field of the reply as a plain value (null, Boolean, Long, Double, String, List, Map), or null when absent.
         *
         * @param key JSON field name
         * @return the value, or null
         */
        public Object get(String key) {
            return fields.get(key);
        }

        /**
         * Whether the reply has the field.
         *
         * @param key JSON field name
         * @return true when present (even if null)
         */
        public boolean has(String key) {
            return fields.containsKey(key);
        }

        /**
         * The fields of the reply, read-only, in reply order.
         *
         * @return field name to plain value
         */
        public Map<String, Object> asMap() {
            return fields;
        }

        /** The reply as JSON text, the same as {@link #json()}. */
        @Override
        public String toString() {
            return json();
        }

        /** A string field, or null. */
        String str(String k) {
            return fields.get(k) instanceof String s ? s : null;
        }

        /** An integer field, or null. */
        Long longOrNull(String k) {
            return fields.get(k) instanceof Number n ? Long.valueOf(n.longValue()) : null;
        }

        /** An integer field, or 0. */
        long lng(String k) {
            return fields.get(k) instanceof Number n ? n.longValue() : 0L;
        }

        /** A boolean field, or false. */
        boolean bool(String k) {
            return Boolean.TRUE.equals(fields.get(k));
        }

        /** An array of strings (other values as JSON text), or empty. */
        List<String> strings(String k) {
            List<String> out = new ArrayList<>();
            if (fields.get(k) instanceof List<?> l) {
                for (Object x : l) out.add(x instanceof String s ? s : Ifcnext.json(x));
            }
            return Collections.unmodifiableList(out);
        }

        /** An array as plain values, or empty. */
        List<Object> items(String k) {
            List<Object> out = new ArrayList<>();
            if (fields.get(k) instanceof List<?> l) out.addAll(l);
            return Collections.unmodifiableList(out);
        }

        /** An object of numbers as name to long, or empty. */
        Map<String, Long> counts(String k) {
            Map<String, Long> out = new LinkedHashMap<>();
            if (fields.get(k) instanceof Map<?, ?> m) {
                for (Map.Entry<?, ?> e : m.entrySet()) {
                    out.put(String.valueOf(e.getKey()), e.getValue() instanceof Number n ? n.longValue() : 0L);
                }
            }
            return Collections.unmodifiableMap(out);
        }
    }

    /** Reply of {@link Model#info()}. */
    public static final class ModelInfo extends JsonView {
        ModelInfo(Object json) {
            super(json);
        }

        /** @return "IFC2X3", "IFC4", "IFC4X3", ... */
        public String schema() {
            return str("schema");
        }

        /** @return number of entities (STEP instances) */
        public long entities() {
            return lng("entities");
        }

        /** @return file size in bytes */
        public long bytes() {
            return lng("bytes");
        }

        /** @return duplicate entity ids found in the file (0 for a valid file) */
        public long duplicates() {
            return lng("duplicates");
        }

        /** @return entity count per IFC type, upper-case (e.g. "IFCWALL") */
        public Map<String, Long> types() {
            return counts("types");
        }
    }

    /** A raw STEP entity: id, type and attribute values (references are strings like "#12"). */
    public static final class EntityRecord extends JsonView {
        EntityRecord(Object json) {
            super(json);
        }

        /** @return STEP id (#12 is 12) */
        public long id() {
            return lng("id");
        }

        /** @return IFC type, upper-case (e.g. "IFCWALL") */
        public String type() {
            return str("type");
        }

        /** @return attribute values in schema order, as plain values; references are strings like "#12" */
        public List<Object> args() {
            return items("args");
        }
    }

    /** One element from {@link Model#elements}. Fields that were not selected (or have no value) are null. */
    public static final class ElementRecord extends JsonView {
        ElementRecord(Object json) {
            super(json);
        }

        /** @return STEP id, or null */
        public Long id() {
            return longOrNull("id");
        }

        /** @return IFC GlobalId (22 characters), or null */
        public String guid() {
            return str("guid");
        }

        /** @return IFC type, upper-case (e.g. "IFCWALL"), or null */
        public String type() {
            return str("type");
        }

        /** @return the element's Name, or null */
        public String name() {
            return str("name");
        }

        /** @return the storey the element is on, or null */
        public String storey() {
            return str("storey");
        }

        /** @return the spatial element that directly contains it (storey, space, ...), or null */
        public String container() {
            return str("container");
        }

        /**
         * Property sets and quantity sets: set name to property name to value (empty when "props" was not selected).
         *
         * @return the sets, read-only
         */
        public Map<String, Map<String, Object>> props() {
            Map<String, Map<String, Object>> sets = new LinkedHashMap<>();
            if (get("props") instanceof Map<?, ?> p) {
                for (Map.Entry<?, ?> set : p.entrySet()) {
                    Map<String, Object> d = new LinkedHashMap<>();
                    if (set.getValue() instanceof Map<?, ?> values) {
                        for (Map.Entry<?, ?> x : values.entrySet()) d.put(String.valueOf(x.getKey()), x.getValue());
                    }
                    sets.put(String.valueOf(set.getKey()), Collections.unmodifiableMap(d));
                }
            }
            return Collections.unmodifiableMap(sets);
        }

        /**
         * One property from "props", e.g. property("Pset_WallCommon", "IsExternal"); null when absent.
         *
         * @param pset property or quantity set name
         * @param name property name
         * @return the value, or null
         */
        public Object property(String pset, String name) {
            if (get("props") instanceof Map<?, ?> p && p.get(pset) instanceof Map<?, ?> set) return set.get(name);
            return null;
        }

        /**
         * Any returned field by name, e.g. a selected "Pset_WallCommon.IsExternal"; null when absent.
         *
         * @param field JSON field name
         * @return the value, or null
         */
        public Object value(String field) {
            return get(field);
        }
    }

    /** One node of {@link Model#tree()}: a project, site, building, storey, space or element. */
    public static final class TreeNode extends JsonView {
        TreeNode(Object json) {
            super(json);
        }

        /** @return the STEP id ({@code #12} is 12) */
        public long id() {
            return lng("id");
        }

        /** @return the IFC type, upper-case (e.g. "IFCBUILDINGSTOREY") */
        public String type() {
            String s = str("type");
            return s == null ? "" : s;
        }

        /** @return the Name attribute ("" when unset) */
        public String name() {
            String s = str("name");
            return s == null ? "" : s;
        }

        /** @return the IFC GlobalId ("" when absent) */
        public String guid() {
            String s = str("guid");
            return s == null ? "" : s;
        }

        /** @return what the node aggregates, nests or contains, sorted by id (empty for a leaf) */
        public List<TreeNode> children() {
            List<TreeNode> c = new ArrayList<>();
            for (Object x : items("children")) c.add(new TreeNode(x));
            return Collections.unmodifiableList(c);
        }
    }

    /** The reply of {@link Model#units(List)}. */
    public static final class UnitsResult extends JsonView {
        UnitsResult(Object json) {
            super(json);
        }

        /** @return unit type to symbol, e.g. "LENGTHUNIT" to "mm" */
        public Map<String, String> project() {
            return symbols("project");
        }

        /** @return each asked field that has a unit, to its symbol */
        public Map<String, String> fields() {
            return symbols("fields");
        }

        private Map<String, String> symbols(String k) {
            Map<String, String> out = new LinkedHashMap<>();
            if (get(k) instanceof Map<?, ?> m) {
                for (Map.Entry<?, ?> e : m.entrySet()) out.put(String.valueOf(e.getKey()), String.valueOf(e.getValue()));
            }
            return Collections.unmodifiableMap(out);
        }
    }

    /** Reply of {@link Model#group}. */
    public static final class GroupResult extends JsonView {
        GroupResult(Object json) {
            super(json);
        }

        /** @return the grouping fields */
        public List<String> by() {
            return strings("by");
        }

        /** @return the summed properties, in the order of {@link GroupRow#sums()} (empty when none) */
        public List<String> sum() {
            return strings("sum");
        }

        /** @return one row per group */
        public List<GroupRow> rows() {
            List<GroupRow> rows = new ArrayList<>();
            for (Object r : items("rows")) rows.add(new GroupRow(r));
            return Collections.unmodifiableList(rows);
        }
    }

    /** One group of {@link GroupResult}. */
    public static final class GroupRow extends JsonView {
        GroupRow(Object json) {
            super(json);
        }

        /** @return the group's values of the {@link GroupResult#by()} fields ("" when an element has none) */
        public List<String> keys() {
            List<String> k = new ArrayList<>();
            for (Object x : items("keys")) k.add(x == null ? null : x instanceof String s ? s : Ifcnext.json(x));
            return Collections.unmodifiableList(k);
        }

        /** @return number of elements in the group */
        public long count() {
            return lng("count");
        }

        /** @return sums of the {@link GroupResult#sum()} properties (empty when none) */
        public List<Double> sums() {
            List<Double> s = new ArrayList<>();
            for (Object x : items("sums")) s.add(x instanceof Number n ? n.doubleValue() : 0.0);
            return Collections.unmodifiableList(s);
        }
    }

    /**
     * The bytes of {@link Model#convertBytes(String, Map)} and their report.
     *
     * @param data   the converted file
     * @param report what was written
     */
    public record ConvertedBytes(byte[] data, ConvertReport report) {}

    /** Reply of {@link Model#convert(String, Map)}, {@link Model#convertBytes(String, Map)} and {@link Ifcnext#convert(String, String, Map)}. */
    public static final class ConvertReport extends JsonView {
        ConvertReport(Object json) {
            super(json);
        }

        /** @return the format written (csv, xlsx, sqlite, parquet, glb, ...) */
        public String format() {
            return str("format");
        }

        /** @return the files written, main file first (empty for {@link Model#convertBytes(String, Map)}) */
        public List<String> files() {
            return strings("files");
        }

        /** @return bytes written, all files together */
        public long bytes() {
            return lng("bytes");
        }

        /** @return data and schedule formats: each table written */
        public List<ConvertTable> tables() {
            List<ConvertTable> t = new ArrayList<>();
            for (Object x : items("tables")) t.add(new ConvertTable(x));
            return Collections.unmodifiableList(t);
        }

        /** @return what a 3D format wrote, or null for the others */
        public ConvertGeometry geometry() {
            return get("geometry") instanceof Map<?, ?> g ? new ConvertGeometry(g) : null;
        }

        /** @return things worth knowing that did not stop the conversion */
        public List<String> warnings() {
            return strings("warnings");
        }

        /** @return wall-clock seconds */
        public double seconds() {
            return get("seconds") instanceof Number n ? n.doubleValue() : 0.0;
        }
    }

    /** A table of a {@link ConvertReport} (a sheet in Excel, a record type in XER). */
    public static final class ConvertTable extends JsonView {
        ConvertTable(Object json) {
            super(json);
        }

        /** @return elements, properties, tree, model (Excel continuation sheets: "elements 2") */
        public String name() {
            return str("name");
        }

        /** @return rows written (header not counted) */
        public long rows() {
            return lng("rows");
        }

        /** @return columns */
        public long columns() {
            return lng("columns");
        }
    }

    /** What a 3D conversion wrote. */
    public static final class ConvertGeometry extends JsonView {
        ConvertGeometry(Object json) {
            super(json);
        }

        /** @return products written */
        public long products() {
            return lng("products");
        }

        /** @return triangles written */
        public long triangles() {
            return lng("triangles");
        }

        /** @return products whose geometry failed (see get("errors"): id, error) */
        public long failed() {
            return lng("failed");
        }

        /** @return geometry warnings (parts skipped, fallbacks used) */
        public long warnings() {
            return lng("warnings");
        }
    }

    /** A format of {@link Ifcnext#convertFormats()}. */
    public static final class ConvertFormat extends JsonView {
        ConvertFormat(Object json) {
            super(json);
        }

        /** @return its name, as the "format" option takes it */
        public String name() {
            return str("name");
        }

        /** @return file extensions, without the dot */
        public List<String> extensions() {
            return strings("extensions");
        }

        /** @return "data", "schedule" or "geometry" */
        public String kind() {
            return str("kind");
        }

        /** @return whether one file holds several tables */
        public boolean multiTable() {
            return bool("multi_table");
        }

        /** @return whether {@link Model#convertBytes(String, Map)} can make it */
        public boolean inMemory() {
            return bool("bytes");
        }

        /** @return for people */
        public String description() {
            return str("description");
        }
    }

    /** Reply of {@link Model#clash(List, String)} and {@link Ifcnext#clash(List, List)}. */
    public static final class ClashReport extends JsonView {
        ClashReport(Object json) {
            super(json);
        }

        /** @return length unit of distances, points and boxes ("m") */
        public String units() {
            return str("units");
        }

        /** @return the models' names, as used in {@link ClashItem#model()} */
        public List<String> models() {
            return strings("models");
        }

        /** @return elements meshed */
        public long elements() {
            return lng("elements");
        }

        /** @return triangles meshed */
        public long triangles() {
            return lng("triangles");
        }

        /** @return time spent meshing, in milliseconds */
        public double meshMs() {
            return get("mesh_ms") instanceof Number n ? n.doubleValue() : 0.0;
        }

        /** @return elements that could not be meshed (left out of the tests) */
        public List<ClashError> errors() {
            List<ClashError> e = new ArrayList<>();
            for (Object x : items("errors")) e.add(new ClashError(x));
            return Collections.unmodifiableList(e);
        }

        /** @return one result per test, in request order */
        public List<ClashTestResult> tests() {
            List<ClashTestResult> t = new ArrayList<>();
            for (Object x : items("tests")) t.add(new ClashTestResult(x));
            return Collections.unmodifiableList(t);
        }

        /** A JSON array of numbers as doubles (other values as 0), or empty. */
        static double[] point(Object v) {
            if (!(v instanceof List<?> l)) return new double[0];
            double[] p = new double[l.size()];
            for (int i = 0; i < p.length; i++) p[i] = l.get(i) instanceof Number n ? n.doubleValue() : 0.0;
            return p;
        }
    }

    /** One test of a {@link ClashReport}. */
    public static final class ClashTestResult extends JsonView {
        ClashTestResult(Object json) {
            super(json);
        }

        /** @return the test as run (normalized, with defaults filled in), as plain values; empty when absent */
        @SuppressWarnings("unchecked")
        public Map<String, Object> test() {
            return get("test") instanceof Map<?, ?> m ? Collections.unmodifiableMap((Map<String, Object>) m) : Map.of();
        }

        /** @return all clashes found */
        public long count() {
            return lng("count");
        }

        /** @return how many are listed in {@link #clashes()} (capped by the test's limit) */
        public long listed() {
            return lng("listed");
        }

        /** @return element pairs whose boxes overlapped */
        public long candidates() {
            return lng("candidates");
        }

        /** @return element pairs checked exactly */
        public long checked() {
            return lng("checked");
        }

        /** @return time spent, in milliseconds */
        public double ms() {
            return get("ms") instanceof Number n ? n.doubleValue() : 0.0;
        }

        /** @return the clashes listed */
        public List<Clash> clashes() {
            List<Clash> c = new ArrayList<>();
            for (Object x : items("clashes")) c.add(new Clash(x));
            return Collections.unmodifiableList(c);
        }
    }

    /** One clash of a {@link ClashTestResult}. */
    public static final class Clash extends JsonView {
        Clash(Object json) {
            super(json);
        }

        /** @return stable key, "guidA|guidB" */
        public String key() {
            return str("key");
        }

        /** @return the first element */
        public ClashItem a() {
            return new ClashItem(get("a"));
        }

        /** @return the second element */
        public ClashItem b() {
            return new ClashItem(get("b"));
        }

        /** @return in metres: negative is the overlap depth, positive the gap (clearance) */
        public double distance() {
            return get("distance") instanceof Number n ? n.doubleValue() : 0.0;
        }

        /** @return a point of the clash, {x, y, z} */
        public double[] point() {
            return ClashReport.point(get("point"));
        }

        /** @return box around the clash: {min, max}, each {x, y, z} */
        public double[][] box() {
            List<Object> b = items("box");
            double[][] out = new double[b.size()][];
            for (int i = 0; i < out.length; i++) out[i] = ClashReport.point(b.get(i));
            return out;
        }
    }

    /** An element of a {@link Clash}. */
    public static final class ClashItem extends JsonView {
        ClashItem(Object json) {
            super(json);
        }

        /** @return the model's name (see {@link ClashReport#models()}) */
        public String model() {
            return str("model");
        }

        /** @return STEP id */
        public long id() {
            return lng("id");
        }

        /** @return IFC GlobalId, or null */
        public String guid() {
            return str("guid");
        }

        /** @return IFC type, upper-case (e.g. "IFCWALL"), or null */
        public String type() {
            return str("type");
        }

        /** @return the element's Name, or null */
        public String name() {
            return str("name");
        }

        /** @return the storey the element is on, or null */
        public String storey() {
            return str("storey");
        }
    }

    /** An element that could not be meshed for a {@link ClashReport}. */
    public static final class ClashError extends JsonView {
        ClashError(Object json) {
            super(json);
        }

        /** @return the model's name */
        public String model() {
            return str("model");
        }

        /** @return STEP id */
        public long id() {
            return lng("id");
        }

        /** @return what went wrong, or null */
        public String error() {
            return str("error");
        }
    }

    /** Reply of {@link Model#validate(Object, Map)} and {@link Ifcnext#validate(String, Object, Map)}. */
    public static final class ValidationReport extends JsonView {
        ValidationReport(Object json) {
            super(json);
        }

        /** @return the rule set's name */
        public String name() {
            return str("name");
        }

        /** @return the model's schema (IFC2X3, IFC4, ...) */
        public String schema() {
            return str("schema");
        }

        /** @return whether no rule of severity "error" failed (missing values and errors count as failures) */
        public boolean ok() {
            return bool("ok");
        }

        /** @return elements looked at */
        public long elements() {
            return lng("elements");
        }

        /** @return wall time in milliseconds */
        public double ms() {
            return get("ms") instanceof Number n ? n.doubleValue() : 0.0;
        }

        /** @return counts per severity and in all (rules, rules_passed, rules_failed, issues, ...), or empty */
        @SuppressWarnings("unchecked")
        public Map<String, Object> summary() {
            Object s = get("summary");
            return s instanceof Map<?, ?> ? (Map<String, Object>) s : Map.of();
        }

        /** @return one result per rule, in rule set order */
        public List<ValidationRule> rules() {
            List<ValidationRule> r = new ArrayList<>();
            for (Object x : items("rules")) r.add(new ValidationRule(x));
            return Collections.unmodifiableList(r);
        }

        /** @return with format "csv" or "text": the report as text, else null */
        public String text() {
            return str("text");
        }
    }

    /** The result of one rule of a {@link ValidationReport}. */
    public static final class ValidationRule extends JsonView {
        ValidationRule(Object json) {
            super(json);
        }

        /** @return the rule's id */
        public String id() {
            return str("id");
        }

        /** @return the rule's name */
        public String name() {
            return str("name");
        }

        /** @return "error", "warning" or "info" */
        public String severity() {
            return str("severity");
        }

        /** @return "passed", "failed", "error", "empty" or "not_applicable" */
        public String status() {
            return str("status");
        }

        /** @return elements of the rule's types */
        public long scope() {
            return lng("scope");
        }

        /** @return elements where its "if" holds */
        public long applicable() {
            return lng("applicable");
        }

        /** @return elements that passed */
        public long passed() {
            return lng("passed");
        }

        /** @return elements that failed */
        public long failed() {
            return lng("failed");
        }

        /** @return elements whose check read a missing value */
        public long missing() {
            return lng("missing");
        }

        /** @return elements whose check could not be evaluated */
        public long errors() {
            return lng("errors");
        }

        /** @return the failures listed (at most max_failures; all are counted) */
        public List<ValidationFailure> failures() {
            List<ValidationFailure> f = new ArrayList<>();
            for (Object x : items("failures")) f.add(new ValidationFailure(x));
            return Collections.unmodifiableList(f);
        }

        /** @return whether more failures were found than listed */
        public boolean truncated() {
            return bool("truncated");
        }

        /** @return fields the check read that no element in scope has */
        public List<String> fieldsWithoutValue() {
            return strings("fields_without_value");
        }
    }

    /** An element that did not pass a {@link ValidationRule}. */
    public static final class ValidationFailure extends JsonView {
        ValidationFailure(Object json) {
            super(json);
        }

        /** @return STEP id (0 for a model rule) */
        public long id() {
            return lng("id");
        }

        /** @return IFC GlobalId, or null */
        public String guid() {
            return str("guid");
        }

        /** @return entity type (IFCWALL, ...), or null */
        public String type() {
            return str("type");
        }

        /** @return the element's Name, or null */
        public String name() {
            return str("name");
        }

        /** @return "fail", "missing" or "error" */
        public String result() {
            return str("result");
        }

        /** @return the rule's message for this element */
        public String message() {
            return str("message");
        }

        /** @return the values the check read, by field (empty when none, or when values are off) */
        @SuppressWarnings("unchecked")
        public Map<String, Object> values() {
            Object v = get("values");
            return v instanceof Map<?, ?> ? (Map<String, Object>) v : Map.of();
        }
    }

    /** One value of {@link Model#evaluate(String, List, List, Integer)}. */
    public static final class FormulaValue extends JsonView {
        FormulaValue(Object json) {
            super(json);
        }

        /** @return STEP id (0 for a model formula) */
        public long id() {
            return lng("id");
        }

        /** @return entity type, or null */
        public String type() {
            return str("type");
        }

        /** @return the element's Name, or null */
        public String name() {
            return str("name");
        }

        /** @return the value as a plain value (null, Boolean, Long, Double, String, List, Map) */
        public Object value() {
            return get("value");
        }

        /** @return why the formula could not be evaluated on this element, or null */
        public String error() {
            return str("error");
        }
    }

    /** Reply of {@link Ifcnext#checkFormula(String)}. */
    public static final class FormulaCheck extends JsonView {
        FormulaCheck(Object json) {
            super(json);
        }

        /** @return whether the formula compiles */
        public boolean ok() {
            return bool("ok");
        }

        /** @return the fields the formula reads */
        public List<String> fields() {
            return strings("fields");
        }

        /** @return where the formula does not compile, or null */
        public FormulaProblem problem() {
            return get("problem") instanceof Map<?, ?> p ? new FormulaProblem(p) : null;
        }

        /** @return with no formula: every function name */
        public List<String> functions() {
            return strings("functions");
        }
    }

    /** Why a formula of {@link Ifcnext#checkFormula(String)} does not compile. */
    public static final class FormulaProblem extends JsonView {
        FormulaProblem(Object json) {
            super(json);
        }

        /** @return what is wrong */
        public String message() {
            return str("message");
        }

        /** @return line, from 1 */
        public long line() {
            return lng("line");
        }

        /** @return column, from 1 */
        public long column() {
            return lng("column");
        }

        /** @return the line with a caret under the mistake */
        public String snippet() {
            return str("snippet");
        }
    }

    /** An element (door, window, ...) that was written: its id and GlobalId. */
    public static class ElementRef extends JsonView {
        ElementRef(Object json) {
            super(json);
        }

        /** @return STEP id */
        public long id() {
            return lng("id");
        }

        /** @return IFC GlobalId, or null when the reply has none */
        public String guid() {
            return str("guid");
        }
    }

    /** An opening that was written (reply of {@link Building#opening}, or one of {@link ElementResult#openings()}). */
    public static final class OpeningRef extends JsonView {
        OpeningRef(Object json) {
            super(json);
        }

        /** @return STEP id of the IfcOpeningElement */
        public long id() {
            return lng("id");
        }

        /** @return the door or window placed in the opening, or null for a bare hole */
        public ElementRef fill() {
            return get("fill") instanceof Map<?, ?> f ? new ElementRef(f) : null;
        }
    }

    /** Reply of the element operations (element, wall, slab, space, column, beam, box). */
    public static final class ElementResult extends ElementRef {
        ElementResult(Object json) {
            super(json);
        }

        /** @return the wall's openings, in request order, each with its door or window in {@link OpeningRef#fill()} (empty when none) */
        public List<OpeningRef> openings() {
            List<OpeningRef> o = new ArrayList<>();
            for (Object x : items("openings")) o.add(new OpeningRef(x));
            return Collections.unmodifiableList(o);
        }
    }

    /** Counts of what a writer wrote, and its warnings (reply of {@link Writer#finish()}). */
    public static final class WriteSummary extends JsonView {
        WriteSummary(Object json) {
            super(json);
        }

        /** @return all entities written */
        public long entities() {
            return lng("entities");
        }

        /** @return building elements (walls, doors, slabs, ...) */
        public long elements() {
            return lng("elements");
        }

        /** @return spaces */
        public long spaces() {
            return lng("spaces");
        }

        /** @return storeys */
        public long storeys() {
            return lng("storeys");
        }

        /** @return element types */
        public long types() {
            return lng("types");
        }

        /** @return materials */
        public long materials() {
            return lng("materials");
        }

        /** @return geometry items (meshes, extrusions) */
        public long items() {
            return lng("items");
        }

        /** @return triangles in meshes */
        public long triangles() {
            return lng("triangles");
        }

        /** @return property and quantity sets */
        public long psets() {
            return lng("psets");
        }

        /** @return openings */
        public long openings() {
            return lng("openings");
        }

        /** @return things that were written differently from the request (e.g. an unknown class) */
        public List<String> warnings() {
            return strings("warnings");
        }
    }

    /** Reply of {@link Ifcnext#create}. */
    public static final class CreateResult extends JsonView {
        CreateResult(Object json) {
            super(json);
        }

        /** @return the file written */
        public String path() {
            return str("path");
        }

        /** @return what was written */
        public WriteSummary summary() {
            return new WriteSummary(get("summary"));
        }

        /** @return the reply of each operation, in order, as plain values */
        public List<Object> results() {
            return items("results");
        }
    }

    /** Reply of {@link Editor#setAttribute} and {@link Editor#setAttributes}. */
    public static final class AttributeResult extends JsonView {
        AttributeResult(Object json) {
            super(json);
        }

        /** @return the entity changed */
        public long id() {
            return lng("id");
        }

        /** @return attribute name to its 0-based index in the entity */
        public Map<String, Long> set() {
            return counts("set");
        }
    }

    /** Reply of {@link Editor#setProperty}, {@link Editor#setProperties}, {@link Editor#setQuantity} and {@link Editor#setQuantities}. */
    public static final class PropertySetResult extends JsonView {
        private final String setKey;

        PropertySetResult(Object json, String setKey) {
            super(json);
            this.setKey = setKey;
        }

        /** @return the element */
        public long element() {
            return lng("element");
        }

        /** @return the property set (or element quantity) that holds the value (JSON "pset" or "qto") */
        public long setId() {
            return lng(setKey);
        }

        /** @return true when the set was created by this call */
        public boolean created() {
            return bool("created");
        }
    }

    /** Reply of {@link Editor#delete}. */
    public static final class DeleteResult extends JsonView {
        DeleteResult(Object json) {
            super(json);
        }

        /** @return elements deleted, including openings, fillings and parts */
        public List<Long> deleted() {
            List<Long> d = new ArrayList<>();
            for (Object x : items("deleted")) d.add(x instanceof Number n ? n.longValue() : 0L);
            return Collections.unmodifiableList(d);
        }

        /** @return relationships removed because they became empty */
        public long relationships() {
            return lng("relationships");
        }

        /** @return property sets removed with the elements */
        public long propertySets() {
            return lng("property_sets");
        }

        /** @return relationships updated to drop the deleted elements */
        public long updated() {
            return lng("updated");
        }
    }

    /** Reply of {@link Editor#status()}. */
    public static final class EditorStatus extends JsonView {
        EditorStatus(Object json) {
            super(json);
        }

        /** @return the opened file */
        public String path() {
            return str("path");
        }

        /** @return "IFC2X3", "IFC4", ... */
        public String schema() {
            return str("schema");
        }

        /** @return entities in the edited model */
        public long entities() {
            return lng("entities");
        }

        /** @return entities added */
        public long added() {
            return lng("added");
        }

        /** @return entities changed */
        public long changed() {
            return lng("changed");
        }

        /** @return entities deleted */
        public long deleted() {
            return lng("deleted");
        }

        /** @return the id the next new entity gets */
        public long nextId() {
            return lng("next_id");
        }

        /** @return warnings so far */
        public List<String> warnings() {
            return strings("warnings");
        }
    }

    /** Reply of {@link Editor#save}, and {@link EditResult#saved()}. */
    public static final class SaveResult extends JsonView {
        SaveResult(Object json) {
            super(json);
        }

        /** @return the file written (null in {@link EditResult#saved()}: see {@link EditResult#path()}) */
        public String path() {
            return str("path");
        }

        /** @return size of the file written */
        public long bytes() {
            return lng("bytes");
        }

        /** @return entities in the file */
        public long entities() {
            return lng("entities");
        }

        /** @return entities added */
        public long added() {
            return lng("added");
        }

        /** @return entities changed */
        public long changed() {
            return lng("changed");
        }

        /** @return entities deleted */
        public long deleted() {
            return lng("deleted");
        }

        /** @return warnings (empty when the reply has none) */
        public List<String> warnings() {
            return strings("warnings");
        }
    }

    /** Reply of {@link Ifcnext#edit}. */
    public static final class EditResult extends JsonView {
        EditResult(Object json) {
            super(json);
        }

        /** @return the file written */
        public String path() {
            return str("path");
        }

        /** @return the reply of each operation, in order, as plain values */
        public List<Object> results() {
            return items("results");
        }

        /** @return what was saved */
        public SaveResult saved() {
            return new SaveResult(get("saved"));
        }
    }

    /** Reply of {@link Ifcnext#version()}. */
    public static final class VersionInfo extends JsonView {
        VersionInfo(Object json) {
            super(json);
        }

        /** @return C ABI version (1) */
        public int abi() {
            return (int) lng("abi");
        }

        /** @return library version, e.g. "0.1.0" */
        public String version() {
            return str("version");
        }

        /** @return objects that can be opened: open, open.stream, writer.new, editor.open */
        public List<String> objects() {
            return strings("objects");
        }

        /** @return operations on a {@link Model} */
        public List<String> modelOps() {
            return strings("model_ops");
        }

        /** @return operations on a {@link Writer} */
        public List<String> writerOps() {
            return strings("writer_ops");
        }

        /** @return operations on an {@link Editor} */
        public List<String> editorOps() {
            return strings("editor_ops");
        }

        /** @return stateless operations: version, create, edit, log, diagnostics */
        public List<String> staticOps() {
            return strings("static_ops");
        }
    }

    /** One record of the library's log ({@link Ifcnext#logRecords}, {@link Ifcnext#diagnostics()}). */
    public static final class LogRecord extends JsonView {
        LogRecord(Object json) {
            super(json);
        }

        /** @return sequence number: 1 for the first record of the process, then +1 */
        public long seq() {
            return lng("seq");
        }

        /** @return UTC time, e.g. "2026-12-11T09:30:00.123Z" (null: no clock) */
        public String time() {
            return str("time");
        }

        /** @return "error", "warn", "info", "debug" or "trace" */
        public String level() {
            return str("level");
        }

        /** @return the module that logged it ("ifcnext::op", "ifcnext::model", ...) */
        public String target() {
            return str("target");
        }

        /** @return the operation running when it was logged, e.g. "open", or null */
        public String op() {
            return str("op");
        }

        /** @return the message (never file contents, credentials or URL query strings) */
        public String message() {
            return str("message");
        }
    }

    /** Reply of {@link Ifcnext#setLog}: where log records go. */
    public static final class LogConfig extends JsonView {
        LogConfig(Object json) {
            super(json);
        }

        /** @return the level: off, error, warn, info, debug or trace */
        public String level() {
            return str("level");
        }

        /** @return the file records are appended to, or null */
        public String file() {
            return str("file");
        }

        /** @return whether records are printed on stderr */
        public boolean stderr() {
            return bool("stderr");
        }

        /** @return records kept in memory (the last 500) */
        public long capacity() {
            return lng("capacity");
        }

        /** @return sequence number of the last record (0: none yet); pass it to {@link Ifcnext#logRecords} to follow the log */
        public long seq() {
            return lng("seq");
        }
    }

    /** The log configuration in a {@link DiagnosticsReport}. */
    public static final class LogSettings extends JsonView {
        LogSettings(Object json) {
            super(json);
        }

        /** @return the level: off, error, warn, info, debug or trace */
        public String level() {
            return str("level");
        }

        /** @return the file records are appended to, or null */
        public String file() {
            return str("file");
        }

        /** @return whether records are printed on stderr */
        public boolean stderr() {
            return bool("stderr");
        }

        /** @return whether the library's own logger is installed (false: the host application's logger was first) */
        public boolean installed() {
            return bool("installed");
        }
    }

    /** The platform the library was built for. */
    public static final class TargetInfo extends JsonView {
        TargetInfo(Object json) {
            super(json);
        }

        /** @return "windows", "linux", "macos", ... */
        public String os() {
            return str("os");
        }

        /** @return "x86_64", "aarch64", ... */
        public String arch() {
            return str("arch");
        }

        /** @return "windows" or "unix" */
        public String family() {
            return str("family");
        }

        /** @return 64 or 32 */
        public int pointerWidth() {
            return (int) lng("pointer_width");
        }
    }

    /** Reply of {@link Ifcnext#diagnostics()}: the report to attach to a bug report (no model contents or secrets). */
    public static final class DiagnosticsReport extends JsonView {
        DiagnosticsReport(Object json) {
            super(json);
        }

        /** @return library version, e.g. "0.1.0" */
        public String version() {
            return str("version");
        }

        /** @return C ABI version (1) */
        public int abi() {
            return (int) lng("abi");
        }

        /** @return the front end the library runs in ("c-abi" for this binding) */
        public String host() {
            return str("host");
        }

        /** @return the platform the library was built for */
        public TargetInfo target() {
            return new TargetInfo(get("target"));
        }

        /** @return "debug" or "release" */
        public String build() {
            return str("build");
        }

        /** @return worker threads */
        public int threads() {
            return (int) lng("threads");
        }

        /** @return the log configuration */
        public LogSettings log() {
            return new LogSettings(get("log"));
        }

        /** @return names (never values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables */
        public List<String> env() {
            return strings("env");
        }

        /** @return the last log records, oldest first */
        public List<LogRecord> recent() {
            List<LogRecord> out = new ArrayList<>();
            for (Object r : items("recent")) out.add(new LogRecord(r));
            return Collections.unmodifiableList(out);
        }

        /** @return the last error logged, or null */
        public LogRecord lastError() {
            return get("last_error") instanceof Map<?, ?> m ? new LogRecord(m) : null;
        }
    }

    // ---- typed requests -----------------------------------------------------

    /**
     * Base of the typed request options: a map of request fields with fluent setters. Setters
     * use the JSON (snake_case) names; a null value removes the field. Because the options are
     * maps, every method that takes {@code Map<String, ?> fields} accepts them, and
     * {@link #set(String, Object)} (or {@code put}) adds any other field by its JSON name.
     *
     * @param <T> the concrete options type (for fluent chaining)
     */
    public abstract static class Options<T extends Options<T>> extends LinkedHashMap<String, Object> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        protected Options() {
        }

        /**
         * Any request field by its JSON name (for options without a setter here); null removes it.
         *
         * @param field JSON field name
         * @param value the value, or null
         * @return these options
         */
        public T set(String field, Object value) {
            if (value == null) remove(field);
            else put(field, value);
            return self();
        }

        @SuppressWarnings("unchecked")
        final T self() {
            return (T) this;
        }

        /** Adds {@code name: value} to the nested map {@code field.set} (e.g. psets.Pset_WallCommon). */
        final T nested(String field, String set, String name, Object value) {
            Map<String, Object> sets = new LinkedHashMap<>();
            if (get(field) instanceof Map<?, ?> outer) {
                for (Map.Entry<?, ?> e : outer.entrySet()) sets.put(String.valueOf(e.getKey()), e.getValue());
            }
            Map<String, Object> values = new LinkedHashMap<>();
            if (sets.get(set) instanceof Map<?, ?> inner) {
                for (Map.Entry<?, ?> e : inner.entrySet()) values.put(String.valueOf(e.getKey()), e.getValue());
            }
            values.put(name, value);
            sets.put(set, values);
            put(field, sets);
            return self();
        }
    }

    /** Options of {@link Writer#Writer(String, String, String, Map)} and {@link Ifcnext#create}. */
    public static final class WriterOptions extends Options<WriterOptions> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        public WriterOptions() {
        }

        /** IfcProject name. */
        public WriterOptions project(String v) {
            return set("project", v);
        }

        /** IfcSite name. */
        public WriterOptions site(String v) {
            return set("site", v);
        }

        /** IfcBuilding name. */
        public WriterOptions building(String v) {
            return set("building", v);
        }

        /** Author in the file header and owner history. */
        public WriterOptions author(String v) {
            return set("author", v);
        }

        /** Organization in the file header and owner history. */
        public WriterOptions organization(String v) {
            return set("organization", v);
        }

        /** Application name in the owner history. */
        public WriterOptions application(String v) {
            return set("application", v);
        }

        /** Application version. */
        public WriterOptions applicationVersion(String v) {
            return set("application_version", v);
        }

        /** File timestamp (Unix seconds); now when not set. */
        public WriterOptions timestamp(long v) {
            return set("timestamp", v);
        }

        /** Seed for reproducible GlobalIds. */
        public WriterOptions seed(long v) {
            return set("seed", v);
        }

        /** Stable key that gives the project the same GlobalId on every export. */
        public WriterOptions projectKey(String v) {
            return set("project_key", v);
        }
    }

    /**
     * Fields every element accepts (the setters of {@link ElementFields}, {@link WallOptions},
     * {@link SlabOptions}, {@link SpaceOptions}, {@link ColumnOptions} and {@link BeamOptions}).
     *
     * @param <T> the concrete options type (for fluent chaining)
     */
    public abstract static class ElementOptions<T extends ElementOptions<T>> extends Options<T> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        protected ElementOptions() {
        }

        /** Name (for a space: its number). */
        public T name(String v) {
            return set("name", v);
        }

        /** Description. */
        public T description(String v) {
            return set("description", v);
        }

        /** ObjectType. */
        public T objectType(String v) {
            return set("object_type", v);
        }

        /** Tag (e.g. a host id or mark). */
        public T tag(String v) {
            return set("tag", v);
        }

        /** PredefinedType, e.g. "FLOOR", "SOLIDWALL". */
        public T predefinedType(String v) {
            return set("predefined_type", v);
        }

        /** LongName (spaces: the room name). */
        public T longName(String v) {
            return set("long_name", v);
        }

        /** GlobalId to use (22-char IFC form or a UUID). */
        public T guid(String v) {
            return set("guid", v);
        }

        /** Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export. */
        public T key(String v) {
            return set("key", v);
        }

        /** Storey name (String) or id (Long); the last storey added when not set. */
        public T storey(Object v) {
            return set("storey", v);
        }

        /** Material name (String) or id (Long). */
        public T material(Object v) {
            return set("material", v);
        }

        /** Element type name (String) or id (Long, from {@link Building#type}). */
        public T type(Object v) {
            return set("type", v);
        }

        /** Colour: "#RRGGBB" or "#RRGGBBAA". */
        public T color(Object v) {
            return set("color", v);
        }

        /** Placement: {origin: [x,y,z], x_axis, z_axis} or a 16-number matrix. */
        public T placement(Object v) {
            return set("placement", v);
        }

        /** Geometry items from {@link Building#mesh} / {@link Building#extrusion}. */
        public T items(long... v) {
            return set("items", v);
        }

        /** Inline extrusions: maps {profile, depth, position?, direction?, color?}. */
        public T extrusions(List<?> v) {
            return set("extrusions", v);
        }

        /** OverallHeight (doors, windows). */
        public T overallHeight(double v) {
            return set("overall_height", v);
        }

        /** OverallWidth (doors, windows). */
        public T overallWidth(double v) {
            return set("overall_width", v);
        }

        /** Attributes only this class has, by name (NominalDiameter, SteelGrade). */
        public T attributes(Map<String, ?> v) {
            return set("attributes", v);
        }

        /** Property sets: set name to property name to value. */
        public T psets(Map<String, ? extends Map<String, ?>> v) {
            return set("psets", v);
        }

        /** Quantity sets: set name to quantity name to value (type from the name, or {type, value}). */
        public T quantities(Map<String, ? extends Map<String, ?>> v) {
            return set("quantities", v);
        }

        /**
         * Adds one property to "psets", e.g. property("Pset_WallCommon", "FireRating", "REI60").
         *
         * @param pset  property set name
         * @param name  property name
         * @param value the value
         * @return these options
         */
        public T property(String pset, String name, Object value) {
            return nested("psets", pset, name, value);
        }

        /**
         * Adds one quantity to "quantities", e.g. quantity("Qto_WallBaseQuantities", "NetVolume", 2.4).
         *
         * @param qto   quantity set name
         * @param name  quantity name
         * @param value a number, or {type, value}
         * @return these options
         */
        public T quantity(String qto, String name, Object value) {
            return nested("quantities", qto, name, value);
        }
    }

    /** Fields every element accepts ({@link Building#element}, {@link Building#box}, ...). */
    public static final class ElementFields extends ElementOptions<ElementFields> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty fields. */
        public ElementFields() {
        }
    }

    /** A door, window or bare opening in a wall ({@link WallOptions#opening}). */
    public static final class WallOpening extends Options<WallOpening> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** An empty opening (set offset, width and height). */
        public WallOpening() {
        }

        /**
         * An opening; a door unless {@link #sill} or {@link #kind} say otherwise.
         *
         * @param offset distance along the wall from its start to the near edge of the opening
         * @param width  opening width
         * @param height opening height
         */
        public WallOpening(double offset, double width, double height) {
            offset(offset).width(width).height(height);
        }

        /** Distance along the wall from its start to the near edge of the opening. */
        public WallOpening offset(double v) {
            return set("offset", v);
        }

        /** Opening width. */
        public WallOpening width(double v) {
            return set("width", v);
        }

        /** Opening height. */
        public WallOpening height(double v) {
            return set("height", v);
        }

        /** Sill height above the wall base: 0 (default) makes a door, more makes a window. */
        public WallOpening sill(double v) {
            return set("sill", v);
        }

        /** "door", "window" or "opening" (a bare hole); overrides the choice from the sill. */
        public WallOpening kind(String v) {
            return set("kind", v);
        }

        /** Name of the opening's door or window. */
        public WallOpening name(String v) {
            return set("name", v);
        }

        /** False for a bare hole, or element fields for the door / window (name, type, psets). */
        public WallOpening fill(Object v) {
            return set("fill", v);
        }
    }

    /** Options of {@link Building#wall}. */
    public static final class WallOptions extends ElementOptions<WallOptions> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        public WallOptions() {
        }

        /** Base height above the storey. */
        public WallOptions base(double v) {
            return set("base", v);
        }

        /** Pset_WallCommon.IsExternal. */
        public WallOptions external(boolean v) {
            return set("external", v);
        }

        /** Pset_WallCommon.LoadBearing. */
        public WallOptions loadBearing(boolean v) {
            return set("load_bearing", v);
        }

        /** Extend the wall beyond its start point (e.g. half a thickness to close a corner). */
        public WallOptions extendStart(double v) {
            return set("extend_start", v);
        }

        /** Extend the wall beyond its end point. */
        public WallOptions extendEnd(double v) {
            return set("extend_end", v);
        }

        /** Doors and windows ({@link WallOpening} or maps), replacing any set before. */
        public WallOptions openings(List<? extends Map<String, ?>> v) {
            return set("openings", v == null ? null : new ArrayList<Object>(v));
        }

        /**
         * Adds a door, window or bare opening.
         *
         * @param v a {@link WallOpening} or a map {offset, width, height, sill?, kind?, name?, fill?}
         * @return these options
         */
        public WallOptions opening(Map<String, ?> v) {
            List<Object> list = new ArrayList<>();
            if (get("openings") instanceof List<?> l) list.addAll(l);
            list.add(v);
            return set("openings", list);
        }
    }

    /** Options of {@link Building#slab}. */
    public static final class SlabOptions extends ElementOptions<SlabOptions> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        public SlabOptions() {
        }

        /** Rectangle [x0, y0, x1, y1]. */
        public SlabOptions rect(double... v) {
            return set("rect", v);
        }

        /** Outline [[x, y], ...] (instead of a rectangle). */
        public SlabOptions outline(double[]... v) {
            return set("outline", v);
        }

        /** Height of the top face above the storey (default 0). */
        public SlabOptions elevation(double v) {
            return set("elevation", v);
        }

        /** Holes, each an outline [[x, y], ...]. */
        public SlabOptions holes(double[][]... v) {
            return set("holes", v);
        }

        /** IFC class: "IfcSlab" (default), "IfcRoof", "IfcCovering", ... (JSON "class"). */
        public SlabOptions ifcClass(String v) {
            return set("class", v);
        }
    }

    /** Options of {@link Building#space}: name is the room number, longName the room name. */
    public static final class SpaceOptions extends ElementOptions<SpaceOptions> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        public SpaceOptions() {
        }

        /** Rectangle [x0, y0, x1, y1]. */
        public SpaceOptions rect(double... v) {
            return set("rect", v);
        }

        /** Outline [[x, y], ...] (instead of a rectangle). */
        public SpaceOptions outline(double[]... v) {
            return set("outline", v);
        }

        /** Base height above the storey. */
        public SpaceOptions base(double v) {
            return set("base", v);
        }
    }

    /** Options of {@link Building#column}: width and depth, or diameter. */
    public static final class ColumnOptions extends ElementOptions<ColumnOptions> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        public ColumnOptions() {
        }

        /** Section width (rectangular column). */
        public ColumnOptions width(double v) {
            return set("width", v);
        }

        /** Section depth (rectangular column). */
        public ColumnOptions depth(double v) {
            return set("depth", v);
        }

        /** Diameter (round column). */
        public ColumnOptions diameter(double v) {
            return set("diameter", v);
        }

        /** Rotation in degrees. */
        public ColumnOptions rotation(double v) {
            return set("rotation", v);
        }

        /** Base height above the storey. */
        public ColumnOptions base(double v) {
            return set("base", v);
        }
    }

    /** Options of {@link Building#beam}. */
    public static final class BeamOptions extends ElementOptions<BeamOptions> {
        @java.io.Serial
        private static final long serialVersionUID = 1L;

        /** Empty options. */
        public BeamOptions() {
        }

        /** Where the axis runs in the section: "center" (default), "top" or "bottom". */
        public BeamOptions justify(String v) {
            return set("justify", v);
        }
    }

    private Ifcnext() {}
}
