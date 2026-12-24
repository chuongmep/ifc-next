// Shared C# client for the ifcnext IFC writer (C ABI, docs/ABI.md "Writer").
// No dependencies (works on .NET Framework 4.8 and .NET 6+), so the same file
// is compiled into the Revit and Tekla exporters.
//
//   using (var w = IfcNextWriter.Create(@"C:\out.ifc", "IFC4", "mm", "Project"))
//   {
//       long l0 = w.Id(w.Call("storey", Json.Obj("name", "Ground", "elevation", 0.0)));
//       long item = w.Id(w.Mesh(positions, indices, color), "item");
//       w.Call("element", Json.Obj("class", "IfcWall", "storey", l0, "items", new[] { item }));
//       w.Call("finish", null);   // without it no file is written
//   }
//
// IIfcOps is the seam between an exporter and the writer: IfcNextWriter calls
// the native library, OpsRecorder records the same operations to files that
// exporters/common/replay_ops.py turns into IFC (used to test exporters inside
// host applications without loading native code into them).

using System;
using System.Collections;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;

namespace IfcNext.Exporters
{
    /// <summary>Tiny JSON writer and reader for the few values the protocol needs.</summary>
    public static class Json
    {
        /// <summary>Object from alternating keys and values; null values are skipped.</summary>
        public static Dictionary<string, object> Obj(params object[] kv)
        {
            var d = new Dictionary<string, object>();
            for (int i = 0; i + 1 < kv.Length; i += 2)
                if (kv[i + 1] != null) d[(string)kv[i]] = kv[i + 1];
            return d;
        }

        public static string Write(object v)
        {
            var sb = new StringBuilder();
            Write(sb, v);
            return sb.ToString();
        }

        static void Write(StringBuilder sb, object v)
        {
            switch (v)
            {
                case null: sb.Append("null"); break;
                case RawJson r: sb.Append(r.Text); break;
                case string s: Str(sb, s); break;
                case bool b: sb.Append(b ? "true" : "false"); break;
                case double d: sb.Append(double.IsNaN(d) || double.IsInfinity(d) ? "null" : d.ToString("R", CultureInfo.InvariantCulture)); break;
                case float f: Write(sb, (double)f); break;
                case int _: case long _: case uint _: case ulong _: case short _: case byte _:
                    sb.Append(Convert.ToString(v, CultureInfo.InvariantCulture)); break;
                case IDictionary dict:
                    sb.Append('{');
                    bool first = true;
                    foreach (DictionaryEntry e in dict)
                    {
                        if (e.Value == null) continue;
                        if (!first) sb.Append(',');
                        first = false;
                        Str(sb, Convert.ToString(e.Key, CultureInfo.InvariantCulture));
                        sb.Append(':');
                        Write(sb, e.Value);
                    }
                    sb.Append('}');
                    break;
                case IEnumerable list:
                    sb.Append('[');
                    bool f1 = true;
                    foreach (var x in list)
                    {
                        if (!f1) sb.Append(',');
                        f1 = false;
                        Write(sb, x);
                    }
                    sb.Append(']');
                    break;
                default: Str(sb, v.ToString()); break;
            }
        }

        static void Str(StringBuilder sb, string s)
        {
            sb.Append('"');
            foreach (char c in s)
            {
                switch (c)
                {
                    case '"': sb.Append("\\\""); break;
                    case '\\': sb.Append("\\\\"); break;
                    case '\n': sb.Append("\\n"); break;
                    case '\r': sb.Append("\\r"); break;
                    case '\t': sb.Append("\\t"); break;
                    default:
                        if (c < 0x20) sb.Append("\\u").Append(((int)c).ToString("x4"));
                        else sb.Append(c);
                        break;
                }
            }
            sb.Append('"');
        }

        /// <summary>Integer field of a flat JSON reply, e.g. {"id":12}.</summary>
        public static long? Long(string json, string key)
        {
            var m = Regex.Match(json ?? "", "\"" + Regex.Escape(key) + "\"\\s*:\\s*(-?\\d+)");
            return m.Success ? long.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture) : (long?)null;
        }

        /// <summary>String field of a flat JSON reply.</summary>
        public static string Text(string json, string key)
        {
            var m = Regex.Match(json ?? "", "\"" + Regex.Escape(key) + "\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"");
            return m.Success ? Regex.Unescape(m.Groups[1].Value) : null;
        }
    }

    /// <summary>Pre-serialised JSON embedded as is.</summary>
    public sealed class RawJson
    {
        public readonly string Text;
        public RawJson(string text) { Text = text; }
    }

    public class IfcNextException : Exception
    {
        public readonly string Code;
        public IfcNextException(string code, string message) : base(code + ": " + message) { Code = code; }
    }

    /// <summary>The writer operations (see docs/ABI.md).</summary>
    public interface IIfcOps : IDisposable
    {
        /// <summary>Run one operation; returns the JSON reply or throws IfcNextException.</summary>
        string Call(string op, IDictionary<string, object> request, byte[] binary = null);
    }

    public static class IfcOpsExtensions
    {
        public static long Id(this IIfcOps _, string reply, string key = "id")
        {
            return Json.Long(reply, key) ?? throw new IfcNextException("bad_reply", "no \"" + key + "\" in " + reply);
        }

        /// <summary>Binary mesh: f64 positions (x,y,z per vertex) then u32 indices, little endian.</summary>
        public static byte[] PackMesh(IList<double> positions, IList<int> indices)
        {
            var b = new byte[positions.Count * 8 + indices.Count * 4];
            int o = 0;
            foreach (var p in positions) { Array.Copy(BitConverter.GetBytes(p), 0, b, o, 8); o += 8; }
            foreach (var i in indices) { Array.Copy(BitConverter.GetBytes((uint)i), 0, b, o, 4); o += 4; }
            if (!BitConverter.IsLittleEndian) throw new PlatformNotSupportedException("big-endian host");
            return b;
        }

        /// <summary>Add a mesh; returns its geometry item id.</summary>
        public static long Mesh(this IIfcOps w, IList<double> positions, IList<int> indices, double[] color = null)
        {
            var req = Json.Obj("vertices", positions.Count / 3, "triangles", indices.Count / 3, "float", "f64", "color", color);
            return w.Id(w.Call("mesh", req, PackMesh(positions, indices)), "item");
        }
    }

    /// <summary>The native writer (ifcnext.dll / libifcnext.so / libifcnext.dylib).</summary>
    public sealed class IfcNextWriter : IIfcOps
    {
        [StructLayout(LayoutKind.Sequential)]
        struct Bytes { public IntPtr Ptr; public UIntPtr Len; }

        const string Lib = "ifcnext";
        [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] static extern uint ifcnext_abi_version();
        [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] static extern int ifcnext_new(byte[] request, out IntPtr handle, out Bytes json);
        [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] static extern int ifcnext_call(IntPtr handle, byte[] request, byte[] input, UIntPtr inLen, out Bytes json, out Bytes bin);
        [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] static extern void ifcnext_close(IntPtr handle);
        [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] static extern void ifcnext_free(Bytes b);
        [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr LoadLibraryW(string path);

        IntPtr _h;
        public string Description { get; private set; }
        public string Summary { get; private set; }

        /// <summary>
        /// Use the library at this full path. On .NET Core / .NET 5+ any file name works;
        /// on .NET Framework (Windows) the file must be named ifcnext.dll.
        /// </summary>
        public static void LoadFrom(string path)
        {
#if NETCOREAPP3_0_OR_GREATER
            var lib = NativeLibrary.Load(path);
            lock (typeof(IfcNextWriter))
            {
                if (!_resolver)
                {
                    NativeLibrary.SetDllImportResolver(typeof(IfcNextWriter).Assembly, (name, asm, search) => name == Lib ? _loaded : IntPtr.Zero);
                    _resolver = true;
                }
                _loaded = lib;
            }
#else
            if (Environment.OSVersion.Platform == PlatformID.Win32NT && LoadLibraryW(path) == IntPtr.Zero)
                throw new DllNotFoundException(path + " (error " + Marshal.GetLastWin32Error() + ")");
#endif
        }
#if NETCOREAPP3_0_OR_GREATER
        static IntPtr _loaded;
        static bool _resolver;
#endif

        static byte[] Z(string s) { return Encoding.UTF8.GetBytes(s + "\0"); }

        static string Take(Bytes b)
        {
            if (b.Ptr == IntPtr.Zero || b.Len == UIntPtr.Zero) return "";
            var data = new byte[(int)b.Len];
            Marshal.Copy(b.Ptr, data, 0, data.Length);
            ifcnext_free(b);
            return Encoding.UTF8.GetString(data);
        }

        static string Check(int status, string json)
        {
            if (status >= 0) return json;
            throw new IfcNextException(Json.Text(json, "code") ?? "error", Json.Text(json, "message") ?? json);
        }

        /// <summary>Open a writer: options as in writer.new (schema, units, project, author, ...).</summary>
        public static IfcNextWriter Create(string path, string schema = "IFC4", string units = "mm", string project = null, IDictionary<string, object> options = null)
        {
            if (ifcnext_abi_version() != 1) throw new IfcNextException("abi", "unsupported ifcnext ABI " + ifcnext_abi_version());
            var req = new Dictionary<string, object>(options ?? new Dictionary<string, object>());
            req["op"] = "writer.new";
            req["path"] = path;
            req["schema"] = schema;
            req["units"] = units;
            if (project != null) req["project"] = project;
            var w = new IfcNextWriter();
            int st = ifcnext_new(Z(Json.Write(req)), out w._h, out var j);
            w.Description = Check(st, Take(j));
            return w;
        }

        public string Call(string op, IDictionary<string, object> request, byte[] binary = null)
        {
            if (_h == IntPtr.Zero) throw new ObjectDisposedException("IfcNextWriter");
            var req = new Dictionary<string, object>(request ?? new Dictionary<string, object>()) { ["op"] = op };
            int st = ifcnext_call(_h, Z(Json.Write(req)), binary, (UIntPtr)(binary?.Length ?? 0), out var j, out var b);
            Take(b);
            var reply = Check(st, Take(j));
            if (op == "finish") Summary = reply;
            return reply;
        }

        /// <summary>
        /// Release the writer. Only <c>Call("finish", null)</c> completes the file: when an export throws
        /// before it, the end of the <c>using</c> block leaves a file already at the path as it was.
        /// </summary>
        public void Dispose()
        {
            if (_h == IntPtr.Zero) return;
            ifcnext_close(_h);
            _h = IntPtr.Zero;
        }
    }

    /// <summary>
    /// Records operations instead of running them: ops.ndjson (one request per
    /// line, binary input as "bin":[offset,length] into ops.bin). Replies carry
    /// placeholder ids (1e12 + n) that replay_ops.py maps to the real ones.
    /// </summary>
    public sealed class OpsRecorder : IIfcOps
    {
        readonly StreamWriter _ops;
        readonly FileStream _bin;
        long _next = 1000000000000;
        public int Count { get; private set; }

        public OpsRecorder(string ndjsonPath, IDictionary<string, object> writerNew)
        {
            _ops = new StreamWriter(ndjsonPath, false, new UTF8Encoding(false));
            _bin = new FileStream(Path.ChangeExtension(ndjsonPath, ".bin"), FileMode.Create);
            var req = new Dictionary<string, object>(writerNew) { ["op"] = "writer.new" };
            _ops.WriteLine(Json.Write(req));
        }

        public string Call(string op, IDictionary<string, object> request, byte[] binary = null)
        {
            var req = new Dictionary<string, object>(request ?? new Dictionary<string, object>()) { ["op"] = op };
            if (binary != null && binary.Length > 0)
            {
                req["bin"] = new long[] { _bin.Position, binary.Length };
                _bin.Write(binary, 0, binary.Length);
            }
            _ops.WriteLine(Json.Write(req));
            Count++;
            long id = _next++;
            return op == "mesh" || op == "extrusion" ? "{\"item\":" + id + "}" : op == "finish" ? "{}" : "{\"id\":" + id + "}";
        }

        public void Dispose()
        {
            _ops.Dispose();
            _bin.Dispose();
        }
    }
}
