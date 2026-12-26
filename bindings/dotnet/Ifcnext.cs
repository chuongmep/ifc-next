// ifcnext for .NET (C#, F#, VB) via P/Invoke over the frozen C ABI. net8.0+, no NuGet deps.
//
//   using var m = Ifcnext.Model.Open("model.ifc");
//   Console.WriteLine(m.Info().Schema);
//   foreach (var wall in m.Elements(types: ["IfcWall"])) Console.WriteLine($"{wall.Guid} {wall.Name}");
//
// Library: IFCNEXT_LIB, else runtimes/<rid>/native/ or ifcnext.dll / libifcnext.so / libifcnext.dylib
// next to this assembly (never the current directory). On musl Linux (Alpine) the rid is
// linux-musl-<arch>; a glibc build is never loaded there.
// Replies are typed (ModelInfo, ElementRecord, ElementResult, ...) and keep their JSON
// (.Json, GetProperty); options are typed (WallOptions, SlabOptions, ...) or anonymous objects.
// Every feature is also a JSON op: handle.Call(op, args) / handle.Stream(op, args).
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;

namespace Ifcnext;

/// <summary>An error from the library. <see cref="Code"/> is machine-readable: bad_request, unknown_op,
/// not_implemented, not_found, exists, ifc, io, panic, closed.</summary>
public sealed class IfcException : Exception
{
    /// <summary>Machine-readable error code, e.g. "not_found", "bad_request", "io".</summary>
    public string Code { get; }
    /// <summary>The message without the code prefix.</summary>
    public string Detail { get; }
    /// <summary>Creates the exception.</summary>
    public IfcException(string code, string message) : base($"{code}: {message}") { Code = code; Detail = message; }
}

internal static unsafe class Native
{
    public const string Lib = "ifcnext";
    public const int OK = 0, END = 1, PANIC = -2;

    [StructLayout(LayoutKind.Sequential)]
    public struct Bytes { public byte* Ptr; public nuint Len; }

    static Native()
    {
        NativeLibrary.SetDllImportResolver(typeof(Native).Assembly, (name, asm, path) =>
        {
            if (name != Lib) return IntPtr.Zero;
            var env = Environment.GetEnvironmentVariable("IFCNEXT_LIB");
            if (!string.IsNullOrEmpty(env)) return NativeLibrary.Load(env);
            // NuGet's runtimes/<rid>/native/ next to this assembly: also found when a host
            // (Revit, Navisworks, a plug-in loader) does not read the add-in's deps.json
            // An assembly inside a single-file app has no location: then next to the app. An empty
            // folder would make the paths below relative, looked up in the current directory
            var dir = Path.GetDirectoryName(asm.Location);
            if (string.IsNullOrEmpty(dir)) dir = AppContext.BaseDirectory;
            var file = OperatingSystem.IsWindows() ? "ifcnext.dll" : OperatingSystem.IsMacOS() ? "libifcnext.dylib" : "libifcnext.so";
            var rid = Rid();
            var packaged = Path.Combine(dir, "runtimes", rid, "native", file);
            if (File.Exists(packaged)) return NativeLibrary.Load(packaged);
            if (IsMusl())
                // never fall back to a glibc build on musl: it would fail with obscure symbol errors
                throw new DllNotFoundException($"ifcnext: no native library for {rid} (musl Linux, e.g. Alpine) is packaged; " +
                                               "build libifcnext.so for musl and set IFCNEXT_LIB to its path");
            var local = Path.Combine(dir, file);
            if (File.Exists(local)) return NativeLibrary.Load(local);
            // deps.json probing and the assembly's directory only: never the current directory
            // or the OS search path (DLL planting)
            if (NativeLibrary.TryLoad(name, asm, DllImportSearchPath.AssemblyDirectory, out var h)) return h;
            throw new DllNotFoundException($"ifcnext: native library not found (looked for runtimes/{rid}/native/{file} " +
                                           $"and {file} next to {asm.GetName().Name}); set IFCNEXT_LIB to its path");
        });
        if (ifcnext_abi_version() != 1) throw new InvalidOperationException("ifcnext ABI mismatch");
    }

    public static void Init() { } // runs the static constructor

    /// win-x64, linux-arm64, linux-musl-x64, osx-arm64, ...: the runtimes/&lt;rid&gt;/native/ folder name.
    internal static string Rid()
    {
        var os = OperatingSystem.IsWindows() ? "win" : OperatingSystem.IsMacOS() ? "osx" : IsMusl() ? "linux-musl" : "linux";
        var arch = RuntimeInformation.ProcessArchitecture == Architecture.Arm64 ? "arm64" : "x64";
        return $"{os}-{arch}";
    }

    /// True on a musl-based Linux (Alpine, ...), where a glibc build cannot be loaded.
    internal static bool IsMusl()
    {
        // the .NET runtime itself is a musl build there (rid linux-musl-x64 / linux-musl-arm64)
        return OperatingSystem.IsLinux() && RuntimeInformation.RuntimeIdentifier.Contains("musl", StringComparison.OrdinalIgnoreCase);
    }

    [DllImport(Lib)] public static extern uint ifcnext_abi_version();
    // Handles and streams are SafeHandles: the marshaller keeps them alive (and their release
    // deferred) for the whole native call, so a finalizer or a Dispose on another thread can
    // never close the native object while ifcnext_call / ifcnext_next is still using it.
    [DllImport(Lib)] public static extern int ifcnext_new(byte[] request, out NativeHandle handle, out Bytes json);
    [DllImport(Lib)] public static extern int ifcnext_call(NativeHandle handle, byte[] request, byte* input, nuint inLen, out Bytes json, out Bytes bin);
    /// Stateless operations (handle NULL).
    [DllImport(Lib, EntryPoint = "ifcnext_call")] public static extern int ifcnext_call_stateless(IntPtr handle, byte[] request, byte* input, nuint inLen, out Bytes json, out Bytes bin);
    [DllImport(Lib)] public static extern int ifcnext_stream(NativeHandle handle, byte[] request, byte* input, nuint inLen, out NativeStream stream, out Bytes json);
    [DllImport(Lib)] public static extern int ifcnext_next(NativeStream stream, out Bytes json, out Bytes bin);
    [DllImport(Lib)] public static extern void ifcnext_stream_close(IntPtr stream);
    [DllImport(Lib)] public static extern void ifcnext_close(IntPtr handle);
    [DllImport(Lib)] public static extern void ifcnext_free(Bytes bytes);

    /// Copy a returned buffer into managed memory and free it (always freed, even when it is
    /// too large for a managed array).
    public static byte[] Take(Bytes b)
    {
        try
        {
            if (b.Len == 0) return Array.Empty<byte>();
            if (b.Len > (nuint)Array.MaxLength)
                throw new IfcException("too_large", $"reply of {b.Len} bytes does not fit in a .NET array (max {Array.MaxLength})");
            return new ReadOnlySpan<byte>(b.Ptr, (int)b.Len).ToArray();
        }
        finally { ifcnext_free(b); }
    }

    /// Take a JSON and a binary buffer; both are freed even when one of them throws.
    public static (byte[] Json, byte[] Bin) TakeBoth(Bytes json, Bytes bin)
    {
        byte[] j;
        try { j = Take(json); }
        catch { ifcnext_free(bin); throw; }
        return (j, Take(bin));
    }

    /// Deep trees (Model.Tree) nest past the default limit of 64.
    static readonly JsonDocumentOptions ReplyJson = new() { MaxDepth = 256 };

    public static JsonElement Check(int status, byte[] json)
    {
        JsonElement doc = default;
        if (json.Length != 0)
        {
            // the clone owns its memory: the document (pooled buffers) is returned at once
            using var d = JsonDocument.Parse(json, ReplyJson);
            doc = d.RootElement.Clone();
        }
        if (status < 0)
        {
            string code = status == PANIC ? "panic" : "error", msg = $"status {status}";
            if (doc.ValueKind == JsonValueKind.Object && doc.TryGetProperty("error", out var e))
            {
                if (e.TryGetProperty("code", out var c)) code = c.GetString() ?? code;
                if (e.TryGetProperty("message", out var m)) msg = m.GetString() ?? msg;
            }
            throw new IfcException(code, msg);
        }
        return doc;
    }

    /// Typed options (RequestFields): snake_case names, null properties left out.
    static readonly JsonSerializerOptions FieldsJson = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
    };

    static JsonNode? ToNode(object o) => o is RequestFields
        ? JsonSerializer.SerializeToNode(o, o.GetType(), FieldsJson)
        : JsonSerializer.SerializeToNode(o);

    /// Fixed arguments with optional extra fields on top (typed options, anonymous object, dictionary or JsonObject).
    public static JsonObject Merge(object fixedArgs, object? extra)
    {
        var o = JsonSerializer.SerializeToNode(fixedArgs)!.AsObject();
        if (extra is not null)
            foreach (var (k, v) in ToNode(extra)!.AsObject())
                o[k] = v?.DeepClone();
        return o;
    }

    /// {"op": op, ...args} as NUL-terminated UTF-8. Null-valued args are dropped.
    public static byte[] Request(string op, object? args)
    {
        var o = args is null ? new JsonObject() : JsonSerializer.SerializeToNode(args)!.AsObject();
        var r = new JsonObject { ["op"] = op };
        foreach (var (k, v) in o) if (v is not null) r[k] = v.DeepClone();
        var s = r.ToJsonString();
        var b = new byte[Encoding.UTF8.GetByteCount(s) + 1];
        Encoding.UTF8.GetBytes(s, 0, s.Length, b, 0);
        return b;
    }
}

/// An ABI object (model, writer, editor); releasing it calls ifcnext_close (never finishes a writer).
internal sealed class NativeHandle : SafeHandle
{
    public NativeHandle() : base(IntPtr.Zero, ownsHandle: true) { }
    public override bool IsInvalid => handle == IntPtr.Zero;
    protected override bool ReleaseHandle() { Native.ifcnext_close(handle); return true; }
}

/// A native stream; releasing it calls ifcnext_stream_close (a stream keeps its object alive).
internal sealed class NativeStream : SafeHandle
{
    public NativeStream() : base(IntPtr.Zero, ownsHandle: true) { }
    public override bool IsInvalid => handle == IntPtr.Zero;
    protected override bool ReleaseHandle() { Native.ifcnext_stream_close(handle); return true; }
}

/// <summary>A reply with its binary payload (meshes, GLB, ...), from <see cref="Handle.CallRaw"/>.</summary>
/// <param name="Json">The JSON reply.</param>
/// <param name="Bin">Binary data described by the reply; empty when there is none.</param>
public readonly record struct Result(JsonElement Json, byte[] Bin);

/// <summary>Any ABI object (model, writer, editor) with generic <see cref="Call"/> and <see cref="Stream"/>
/// for every operation, including ones without a typed method. Dispose to close it.</summary>
public class Handle : IDisposable
{
    // A SafeHandle: its own (critical) finalizer only closes the native object, and it cannot
    // run while a native call that received it is in progress.
    readonly NativeHandle _h;
    bool _disposed;

    /// <summary>The reply of the open operation (kind, path, schema, operations).</summary>
    public JsonElement Description { get; private protected set; }

    /// <summary>Opens an ABI object with <paramref name="op"/> (open, open.stream, writer.new, editor.open).</summary>
    protected Handle(string op, object args)
    {
        Native.Init();
        int st = Native.ifcnext_new(Native.Request(op, args), out var h, out var j);
        try { Description = Native.Check(st, Native.Take(j)); }
        catch { h.Dispose(); throw; }
        _h = h;
    }

    NativeHandle Live => !_h.IsClosed && !_h.IsInvalid ? _h : throw new IfcException("closed", "handle is closed");

    /// <summary>Runs an operation by name and returns the JSON reply with its binary payload.</summary>
    /// <param name="op">Operation name, e.g. "info"; see docs/ABI.md.</param>
    /// <param name="args">Request fields (anonymous object, dictionary or JsonObject).</param>
    /// <param name="input">Binary input (e.g. mesh data), if the operation takes one.</param>
    public unsafe Result CallRaw(string op, object? args = null, ReadOnlySpan<byte> input = default)
    {
        fixed (byte* p = input)
        {
            int st = Native.ifcnext_call(Live, Native.Request(op, args), p, (nuint)input.Length, out var j, out var b);
            var (json, bin) = Native.TakeBoth(j, b);
            return new Result(Native.Check(st, json), bin);
        }
    }

    /// <summary>Runs an operation by name, e.g. <c>Call("group", new { by = new[] { "storey" } })</c>.</summary>
    /// <param name="op">Operation name; see docs/ABI.md.</param>
    /// <param name="args">Request fields (anonymous object, dictionary or JsonObject).</param>
    public JsonElement Call(string op, object? args = null) => CallRaw(op, args).Json;

    /// <summary>Runs a streaming operation by name, one record at a time; the request is validated
    /// eagerly (errors throw here, not while enumerating).</summary>
    /// <param name="op">Operation name, e.g. "elements".</param>
    /// <param name="args">Request fields.</param>
    /// <param name="input">Binary input, if the operation takes one.</param>
    public IEnumerable<JsonElement> Stream(string op, object? args = null, ReadOnlySpan<byte> input = default)
    {
        var req = Native.Request(op, args);
        var data = input.ToArray(); // each enumeration opens its own native stream with this input
        // Opened now, so request errors throw here and not while enumerating; the first
        // enumeration uses this stream, later ones open their own.
        return new StreamSequence(this, req, data, Open(req, data));
    }

    internal unsafe NativeStream Open(byte[] req, byte[] data)
    {
        fixed (byte* p = data)
        {
            int st = Native.ifcnext_stream(Live, req, p, (nuint)data.Length, out var s, out var j);
            try { Native.Check(st, Native.Take(j)); }
            catch { s.Dispose(); throw; }
            return s;
        }
    }

    // A re-enumerable stream. Every enumeration owns one native stream: it is opened lazily
    // on the first MoveNext() and closed by Dispose (end of foreach, break, LINQ early exit),
    // so enumerating twice never touches a closed stream.
    sealed class StreamSequence : IEnumerable<JsonElement>
    {
        readonly Handle _owner;
        readonly byte[] _req, _data;
        NativeStream? _first; // opened eagerly by Stream(); taken by the first enumeration
                              // (never enumerated: its SafeHandle finalizer closes it)

        public StreamSequence(Handle owner, byte[] req, byte[] data, NativeStream first)
        {
            _owner = owner; _req = req; _data = data; _first = first;
        }

        public IEnumerator<JsonElement> GetEnumerator() => Records();
        System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => GetEnumerator();

        IEnumerator<JsonElement> Records()
        {
            NativeStream s = System.Threading.Interlocked.Exchange(ref _first, null) ?? _owner.Open(_req, _data);
            try
            {
                while (true)
                {
                    int st = Native.ifcnext_next(s, out var j, out var b);
                    var (json, _) = Native.TakeBoth(j, b);
                    if (st == Native.END) yield break;
                    yield return Native.Check(st, json);
                }
            }
            finally { s.Dispose(); }
        }
    }

    /// <summary>Runs once before the handle is closed (a writer finishes its file here).</summary>
    protected virtual void BeforeClose() { }

    /// <summary>Closes the object (a writer completes its file; an editor discards unsaved edits).</summary>
    public void Dispose()
    {
        if (!_disposed)
        {
            _disposed = true;
            try { if (!_h.IsClosed) BeforeClose(); }
            finally { _h.Dispose(); }
        }
        GC.SuppressFinalize(this);
    }

    /// <summary>Closes the native object without running <see cref="BeforeClose"/> (a writer is
    /// not finished: its temporary file is removed and no file appears).</summary>
    protected void CloseWithoutFinishing() { _disposed = true; _h.Dispose(); }
    // No finalizer here: if Dispose is never called, the SafeHandle's own finalizer releases
    // the native object (ifcnext_close only; a writer is never finished by the GC).
}

/// <summary>
/// A read-only IFC model (IFC2X3, IFC4, IFC4X3). The file is memory-mapped, not loaded, so
/// opening is instant and files larger than RAM work.
/// <code>
/// using var m = Model.Open("model.ifc");
/// Console.WriteLine($"{m.Info().Schema}: {m.Count(["IfcWall"])} walls");
/// foreach (var door in m.Elements(["IfcDoor"], select: ["guid", "name", "storey"]))
///     Console.WriteLine($"{door.Guid} {door.Name} on {door.Storey}");
/// </code>
/// </summary>
public sealed class Model : Handle
{
    Model(string path) : base("open", new { path }) { }
    Model(long? size, string? name) : base("open.stream", new { size, name }) { }

    /// <summary>Opens an IFC file (STEP, <c>.ifc</c>, or <c>.ifc.gz</c>). Throws <see cref="IfcException"/> when it cannot be read.</summary>
    /// <param name="path">Path of the <c>.ifc</c> file.</param>
    public static Model Open(string path) => new(path);

    /// <summary>Opens an IFC model held in memory (plain or gzip), with no file on disk.</summary>
    /// <param name="data">The whole file, or the file compressed with gzip.</param>
    /// <param name="name">What <c>Description.path</c> shows, e.g. the object's URL.</param>
    public static Model OpenBytes(ReadOnlySpan<byte> data, string? name = null)
    {
        var m = new Model(data.Length, name);
        try
        {
            if (!data.IsEmpty) m.CallRaw("append", null, data);
            return m.Finish();
        }
        catch { m.Dispose(); throw; }
    }

    /// <summary>Opens an IFC model from a stream, read piece by piece (plain or gzip): a
    /// <see cref="FileStream"/>, <c>HttpClient.GetStreamAsync</c>, Azure <c>BlobClient.OpenRead</c>,
    /// S3 <c>GetObjectResponse.ResponseStream</c>, a pipe, ... Only one piece is held in managed memory.</summary>
    /// <param name="stream">The stream; read to its end, not closed.</param>
    /// <param name="size">Bytes expected (e.g. Content-Length), so memory is reserved once; taken from a seekable stream when null.</param>
    /// <param name="name">What <c>Description.path</c> shows, e.g. the object's URL.</param>
    public static Model OpenStream(Stream stream, long? size = null, string? name = null)
    {
        var m = new Model(size ?? Remaining(stream), name);
        var buf = new byte[1 << 20];
        try
        {
            for (int n; (n = stream.Read(buf, 0, buf.Length)) > 0;) m.CallRaw("append", null, buf.AsSpan(0, n));
            return m.Finish();
        }
        catch { m.Dispose(); throw; }
    }

    /// <summary>Like <see cref="OpenStream"/>, reading the stream asynchronously (network streams).</summary>
    public static async Task<Model> OpenStreamAsync(Stream stream, long? size = null, string? name = null, CancellationToken cancellationToken = default)
    {
        var m = new Model(size ?? Remaining(stream), name);
        var buf = new byte[1 << 20];
        try
        {
            for (int n; (n = await stream.ReadAsync(buf.AsMemory(), cancellationToken).ConfigureAwait(false)) > 0;) m.CallRaw("append", null, buf.AsSpan(0, n));
            return m.Finish();
        }
        catch { m.Dispose(); throw; }
    }

    static long? Remaining(Stream s)
    {
        try { return s.CanSeek ? s.Length - s.Position : null; }
        catch (NotSupportedException) { return null; }
    }

    Model Finish()
    {
        Description = Call("finish");
        return this;
    }

    /// <summary>Schema, entity count, file size and the number of entities of each IFC type.</summary>
    public ModelInfo Info() => new(Call("info"));

    /// <summary>Counts elements; answered from the index when there are no filters.</summary>
    /// <param name="types">IFC classes, e.g. <c>["IfcWall", "IfcDoor"]</c> (case-insensitive, subtypes not included).</param>
    /// <param name="where">Filters, all must match: <c>"Pset_WallCommon.IsExternal=true"</c>,
    /// <c>"Qto_WallBaseQuantities.NetVolume&gt;2.5"</c>, <c>"storey=Level 1"</c>, <c>"Pset_DoorCommon.FireRating?"</c> (exists).</param>
    public long Count(string[]? types = null, string[]? where = null) => Call("count", new { types, where }).GetProperty("count").GetInt64();

    /// <summary>Raw entity records by STEP id (<c>#12</c> is 12); a missing id gives a JSON null.
    /// See <see cref="GetEntity"/> for a typed record.</summary>
    public JsonElement Get(params long[] ids) => Call("get", new { ids });

    /// <summary>One entity by STEP id (<c>#12</c> is 12), or null when there is none.</summary>
    public EntityRecord? GetEntity(long id)
    {
        var r = Get(id)[0];
        return r.ValueKind == JsonValueKind.Object ? new EntityRecord(r) : null;
    }

    /// <summary>Elements (products with a GlobalId) as a lazy sequence; nothing is held in memory.</summary>
    /// <param name="types">IFC classes, e.g. <c>["IfcWall"]</c>; all elements when null.</param>
    /// <param name="where">Filters, as for <see cref="Count"/>.</param>
    /// <param name="select">Fields to return: <c>id</c>, <c>guid</c>, <c>type</c>, <c>name</c>, <c>storey</c>,
    /// <c>container</c>, <c>props</c>, or one property as <c>"Pset.Name"</c> (read it with <see cref="ElementRecord.Value"/>).</param>
    /// <param name="limit">Stop after this many records.</param>
    public IEnumerable<ElementRecord> Elements(string[]? types = null, string[]? where = null, string[]? select = null, int? limit = null)
    {
        var s = Stream("elements", new { types, where, select, limit }); // validated here, so errors throw now
        return Wrap(s, static j => new ElementRecord(j));
    }

    /// <summary>Every entity of one IFC type (or all), as a lazy sequence of raw records.</summary>
    /// <param name="type">An IFC type such as <c>"IfcCartesianPoint"</c>; every entity when null.</param>
    public IEnumerable<EntityRecord> Entities(string? type = null) => Wrap(Stream("entities", new { type }), static j => new EntityRecord(j));

    /// <summary>Counts (and sums) elements grouped by fields, like SQL <c>GROUP BY</c>.</summary>
    /// <param name="by">Grouping fields: <c>storey</c>, <c>type</c>, <c>name</c>, or a property <c>"Pset.Name"</c>.</param>
    /// <param name="types">IFC classes to include.</param>
    /// <param name="where">Filters, as for <see cref="Count"/>.</param>
    /// <param name="sum">Numeric properties to add up per group, e.g. <c>"Qto_WallBaseQuantities.NetVolume"</c>.</param>
    public GroupResult Group(string[] by, string[]? types = null, string[]? where = null, string[]? sum = null)
        => new(Call("group", new { by, types, where, sum }));

    /// <summary>The spatial structure: project, site, building, storeys, spaces and the elements in them.
    /// One root per <c>IfcProject</c>; each object appears once.</summary>
    public IReadOnlyList<TreeNode> Tree()
    {
        var roots = new List<TreeNode>();
        foreach (var n in Call("tree").EnumerateArray()) roots.Add(new TreeNode(n));
        return roots;
    }

    /// <summary>The project's units, and the unit of each property field that has one (the unit named
    /// on the property, else the project's unit of the value's kind).</summary>
    /// <param name="fields"><c>"Pset.Property"</c> names, as for <c>Elements(select:)</c>; null for none.</param>
    public UnitsResult Units(string[]? fields = null) => new(Call("units", new { fields = fields ?? Array.Empty<string>() }));

    /// <summary>Clash detection inside this model: hard clashes, clearance and duplicates
    /// (<see cref="Ifc.Clash"/> checks several files together).</summary>
    /// <param name="tests">The tests, e.g. <c>new[] { new { kind = "hard", a = new { types = new[] { "IfcDuctSegment" } } } }</c>:
    /// name, kind (hard, clearance, duplicate), tolerance (m), a/b selections (models, types, where),
    /// ignore (same, related, same_model) and limit (see docs/ABI.md).</param>
    /// <param name="name">The model's name in the report; null: the file name without <c>.ifc</c>.</param>
    public ClashReport Clash(object tests, string? name = null) => new(Call("clash", new { tests, name }));

    /// <summary>Converts this model to another format, written to <paramref name="output"/> (its extension gives the
    /// format unless <see cref="ConvertOptions.Format"/>): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb),
    /// a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.</summary>
    /// <param name="output">The file to write.</param>
    /// <param name="options">A <see cref="ConvertOptions"/>, or an anonymous object with the JSON names (types, where, tables, ...).</param>
    /// <exception cref="IfcException">Code "exists" when the file exists and overwrite is off; "bad_request" for a bad option
    /// or a model the format cannot hold (XER without tasks, ...).</exception>
    public ConvertReport Convert(string output, object? options = null)
    {
        var o = Native.Merge(new { }, options);
        o["output"] = output;
        return new(Call("convert", o));
    }

    /// <summary>Converts this model to bytes in memory (every format but obj and duckdb; a GLB is never split and a
    /// glTF embeds its buffer).</summary>
    /// <param name="format">csv, tsv, json, ndjson, xlsx, sqlite, parquet, xer, stl, glb, gltf or usd.</param>
    /// <param name="options">As for <see cref="Convert"/>.</param>
    public ConvertedBytes ConvertBytes(string format, object? options = null)
    {
        var o = Native.Merge(new { }, options);
        o.Remove("output");
        o["format"] = format;
        var r = CallRaw("convert", o);
        return new ConvertedBytes(r.Bin, new ConvertReport(r.Json));
    }

    /// <summary>Checks this model's data against rules: formulas over an element's attributes, properties and
    /// relations, with regular expressions. A missing value is null, and a check that reads null counts as
    /// "missing", not as passed.</summary>
    /// <param name="rules">A list of rules (strings <c>"TYPES: FORMULA"</c> or objects with types, where, if, check,
    /// message, severity, id, name), a rule set <c>new { name, rules }</c>, or text: JSON, an IDS file, a CSV check table, or one formula per line.</param>
    /// <param name="options">A <see cref="ValidateOptions"/>, or an anonymous object with the JSON names.</param>
    /// <exception cref="IfcException">Code "bad_request" for a rule that does not compile (the message shows where).</exception>
    public ValidationReport Validate(object rules, object? options = null)
    {
        var o = Native.Merge(new { }, options);
        o["rules"] = JsonSerializer.SerializeToNode(rules);
        return new(Call("validate", o));
    }

    /// <summary>The value of a formula on each element of <paramref name="types"/> / <paramref name="where"/>
    /// (or once, with id 0, for a model formula): try a formula before writing a rule.</summary>
    public IReadOnlyList<EvaluatedValue> Evaluate(string formula, string[]? types = null, string[]? where = null, int? limit = null)
    {
        var list = new List<EvaluatedValue>();
        foreach (var v in Call("evaluate", new { formula, types, where, limit }).GetProperty("values").EnumerateArray()) list.Add(new EvaluatedValue(v));
        return list;
    }

    static IEnumerable<T> Wrap<T>(IEnumerable<JsonElement> s, Func<JsonElement, T> f)
    {
        foreach (var j in s) yield return f(j);
    }
}

/// <summary>Building operations shared by <see cref="Writer"/> and <see cref="Editor"/> (Storey, Wall, Slab, ...).
/// Lengths are in the file's units; heights (base, elevation, sill, the z of Beam/Box) are relative to the
/// storey; an operation goes to the last storey added unless its options name another.</summary>
public abstract class Building : Handle
{
    /// <summary>Opens the ABI object.</summary>
    protected Building(string op, object args) : base(op, args) { }

    /// <summary>Reads an integer field of a reply.</summary>
    protected static long Id(JsonElement e, string k = "id") => e.GetProperty(k).GetInt64();

    /// <summary>A storey (IfcBuildingStorey); the same name returns the existing one.</summary>
    /// <param name="name">Storey name, e.g. "Level 1".</param>
    /// <param name="elevation">Elevation of its floor.</param>
    /// <param name="fields">Extra fields: long_name, guid, key, psets (anonymous object or dictionary).</param>
    /// <returns>The storey id.</returns>
    public long Storey(string name, double elevation = 0, object? fields = null) => Id(Call("storey", Native.Merge(new { name, elevation }, fields)));

    /// <summary>A material; the same name returns the existing one.</summary>
    /// <param name="name">Material name, e.g. "Concrete".</param>
    /// <param name="color"><c>"#RRGGBB"</c> or <c>"#RRGGBBAA"</c>.</param>
    /// <param name="fields">Extra fields: category.</param>
    /// <returns>The material id.</returns>
    public long Material(string name, string? color = null, object? fields = null) => Id(Call("material", Native.Merge(new { name, color }, fields)));

    /// <summary>An element type (<c>IfcWallType</c>, <c>IfcDoorType</c>, ...) that elements can reference by id or name.</summary>
    /// <param name="ifcClass"><c>"IfcWall"</c> or <c>"IfcWallType"</c>.</param>
    /// <param name="name">Type name.</param>
    /// <param name="fields">Extra fields: predefined_type, element_type, tag, material, psets, guid, key.</param>
    /// <returns>The type id.</returns>
    public long Type(string ifcClass, string? name = null, object? fields = null) => Id(Call("type", Native.Merge(new { @class = ifcClass, name }, fields)));

    /// <summary>A triangle mesh that elements can use as geometry (<see cref="ElementFields.Items"/>).</summary>
    /// <param name="positions">Flat x,y,z coordinates.</param>
    /// <param name="indices">0-based triangle indices, three per triangle.</param>
    /// <param name="color"><c>"#RRGGBB"</c>.</param>
    /// <returns>The geometry item id.</returns>
    public long Mesh(double[] positions, uint[] indices, string? color = null) => Id(Call("mesh", new { positions, indices, color }), "item");

    /// <summary>An extruded profile that elements can use as geometry.</summary>
    /// <param name="profile"><c>new { type = "rectangle", x = 1, y = 2 }</c>, <c>new { type = "circle", radius = 0.2 }</c>
    /// or <c>new { type = "polygon", points = new[] { new[] { 0.0, 0 }, ... } }</c>.</param>
    /// <param name="depth">Extrusion length.</param>
    /// <param name="fields">Extra fields: position, direction, color.</param>
    /// <returns>The geometry item id.</returns>
    public long Extrusion(object profile, double depth, object? fields = null) => Id(Call("extrusion", Native.Merge(new { profile, depth }, fields)), "item");

    /// <summary>Any element in world coordinates (items, extrusions, meshes, placement, openings, ...).</summary>
    /// <param name="ifcClass">IFC class, e.g. <c>"IfcWall"</c>, <c>"IfcFurniture"</c>; unknown classes become
    /// <c>IfcBuildingElementProxy</c> with a warning.</param>
    /// <param name="fields">An <see cref="ElementFields"/>, or an anonymous object with the request fields.</param>
    public ElementResult Element(string ifcClass, object? fields = null) => new(Call("element", Native.Merge(new { @class = ifcClass }, fields)));

    /// <inheritdoc cref="Element(string, object?)"/>
    public ElementResult Element(string ifcClass, ElementFields fields) => Element(ifcClass, (object)fields);

    /// <summary>Cuts an opening into <paramref name="host"/>; <c>fill</c> is an element id or an element request.</summary>
    public ElementResult Opening(long host, object fields) => new(Call("opening", Native.Merge(new { host }, fields)));

    /// <summary>A property set or element quantity on an element, storey name, "project", "site" or "building".</summary>
    /// <param name="element">Element id, or a name as above.</param>
    /// <param name="name">Set name, e.g. "Pset_WallCommon".</param>
    /// <param name="properties">Name → value (string, bool, number, or <c>new { type = "IfcLengthMeasure", value = 2.5 }</c>).</param>
    /// <param name="quantities">Name → value for an element quantity (Qto_*).</param>
    /// <returns>The set id, or null when it was empty.</returns>
    public long? Pset(object element, string name, object? properties = null, object? quantities = null)
    {
        var r = Call("pset", new { element, name, properties, quantities }).GetProperty("id");
        return r.ValueKind == JsonValueKind.Null ? null : r.GetInt64();
    }

    /// <summary>A straight wall from <paramref name="start"/> to <paramref name="end"/>, with doors and windows
    /// (<see cref="WallOptions.Openings"/>), base quantities and Pset_WallCommon.</summary>
    /// <param name="start">Plan point [x, y].</param>
    /// <param name="end">Plan point [x, y].</param>
    /// <param name="thickness">Wall thickness.</param>
    /// <param name="height">Wall height.</param>
    /// <param name="fields">Anonymous object with the request fields (see <see cref="WallOptions"/> for the names).</param>
    public ElementResult Wall(double[] start, double[] end, double thickness, double height, object? fields = null)
        => new(Call("wall", Native.Merge(new { start, end, thickness, height }, fields)));

    /// <inheritdoc cref="Wall(double[], double[], double, double, object?)"/>
    public ElementResult Wall(double[] start, double[] end, double thickness, double height, WallOptions options)
        => Wall(start, end, thickness, height, (object)options);

    /// <summary>A slab (or <c>IfcRoof</c>, <c>IfcCovering</c>, ...) from a rectangle or outline; its top is at <c>elevation</c>.</summary>
    /// <param name="thickness">Slab thickness.</param>
    /// <param name="fields">Anonymous object: rect [x0,y0,x1,y1] or outline [[x,y],...], elevation, holes, @class.</param>
    public ElementResult Slab(double thickness, object fields) => new(Call("slab", Native.Merge(new { thickness }, fields)));

    /// <inheritdoc cref="Slab(double, object)"/>
    public ElementResult Slab(double thickness, SlabOptions options) => Slab(thickness, (object)options);

    /// <summary>A space (room, IfcSpace) from a rectangle or outline.</summary>
    /// <param name="height">Space height.</param>
    /// <param name="fields">Anonymous object: rect or outline, name (room number), long_name, base.</param>
    public ElementResult Space(double height, object fields) => new(Call("space", Native.Merge(new { height }, fields)));

    /// <inheritdoc cref="Space(double, object)"/>
    public ElementResult Space(double height, SpaceOptions options) => Space(height, (object)options);

    /// <summary>A column at a plan point: rectangular (width, depth) or round (diameter).</summary>
    /// <param name="at">Plan point [x, y].</param>
    /// <param name="height">Column height.</param>
    /// <param name="fields">Anonymous object: width / depth, or diameter; rotation in degrees; base.</param>
    public ElementResult Column(double[] at, double height, object fields) => new(Call("column", Native.Merge(new { at, height }, fields)));

    /// <inheritdoc cref="Column(double[], double, object)"/>
    public ElementResult Column(double[] at, double height, ColumnOptions options) => Column(at, height, (object)options);

    /// <summary>A beam between two 3D points (z relative to the storey).</summary>
    /// <param name="start">[x, y, z].</param>
    /// <param name="end">[x, y, z].</param>
    /// <param name="width">Section width.</param>
    /// <param name="height">Section height.</param>
    /// <param name="fields">Anonymous object: justify (center, top, bottom) and element fields.</param>
    public ElementResult Beam(double[] start, double[] end, double width, double height, object? fields = null)
        => new(Call("beam", Native.Merge(new { start, end, width, height }, fields)));

    /// <inheritdoc cref="Beam(double[], double[], double, double, object?)"/>
    public ElementResult Beam(double[] start, double[] end, double width, double height, BeamOptions options)
        => Beam(start, end, width, height, (object)options);

    /// <summary>A box-shaped element (furniture, equipment, ...) from its min and max corners.</summary>
    /// <param name="ifcClass">IFC class, e.g. <c>"IfcFurniture"</c>, <c>"IfcSanitaryTerminal"</c>.</param>
    /// <param name="min">[x, y, z].</param>
    /// <param name="max">[x, y, z].</param>
    /// <param name="fields">Anonymous object with element fields.</param>
    public ElementResult Box(string ifcClass, double[] min, double[] max, object? fields = null)
        => new(Call("box", Native.Merge(new { @class = ifcClass, min, max }, fields)));

    /// <inheritdoc cref="Box(string, double[], double[], object?)"/>
    public ElementResult Box(string ifcClass, double[] min, double[] max, ElementFields options)
        => Box(ifcClass, min, max, (object)options);
}

/// <summary>
/// Creates an IFC file. Every method writes at once; <see cref="Finish"/> (or
/// Dispose) completes the file. Dispose cannot see whether an exception is leaving the
/// <c>using</c> block, so it finishes the (possibly partial) file then too: to publish a file
/// only on success, call <see cref="Finish"/> at the end and <see cref="Abort"/> on error
/// (<c>try { ...; w.Finish(); } catch { w.Abort(); throw; }</c>). A writer that is never
/// disposed is released by the garbage collector without being finished (no file appears). Lengths are in <c>units</c>; heights (base,
/// elevation, sill, z of beam/box) are relative to the storey; building
/// operations use the last storey unless <c>Storey</c> names another.
/// Options are typed classes (<see cref="WallOptions"/>, <see cref="SlabOptions"/>, ...) or
/// anonymous objects with the request fields (<c>@class</c> for "class"); see docs/ABI.md (Writer).
/// <code>
/// using var w = Writer.Create("flat.ifc", units: "mm");
/// w.Storey("Level 1");
/// w.Wall([0, 0], [6000, 0], 200, 3000, new WallOptions {
///     External = true,
///     Openings = [new() { Offset = 1000, Width = 900, Height = 2100 }],
/// });
/// w.Slab(200, new SlabOptions { Rect = [0, 0, 6000, 4000] });
/// </code>
/// </summary>
public sealed class Writer : Building
{
    Writer(string path, string schema, string units, object? options)
        : base("writer.new", Native.Merge(new { path, schema, units }, options)) { }

    /// <summary>Starts a new IFC file.</summary>
    /// <param name="path">Output <c>.ifc</c> path.</param>
    /// <param name="schema"><c>"IFC4"</c> (default), <c>"IFC2X3"</c> or <c>"IFC4X3"</c>.</param>
    /// <param name="units">Length unit of every coordinate: <c>m</c>, <c>cm</c>, <c>mm</c>, <c>ft</c>, <c>in</c>.</param>
    /// <param name="options">A <see cref="WriterOptions"/> or an anonymous object (project, author, seed, ...).</param>
    public static Writer Create(string path, string schema = "IFC4", string units = "m", object? options = null) => new(path, schema, units, options);

    /// <inheritdoc cref="Create(string, string, string, object?)"/>
    public static Writer Create(string path, WriterOptions options, string schema = "IFC4", string units = "m") => new(path, schema, units, options);

    /// <summary>The summary once the file is finished.</summary>
    public WriteSummary? Summary { get; private set; }

    /// <summary>Completes the file; returns the summary (counts and warnings). Later operations fail.</summary>
    /// <exception cref="IfcException">When the file cannot be completed (e.g. code "io").</exception>
    public WriteSummary Finish()
    {
        if (Summary is null)
        {
            var r = Call("finish");
            if (r.ValueKind == JsonValueKind.Object && r.TryGetProperty("error", out var e) && e.ValueKind == JsonValueKind.Object)
                throw new IfcException(e.TryGetProperty("code", out var c) ? c.GetString() ?? "error" : "error",
                                       e.TryGetProperty("message", out var m) ? m.GetString() ?? "" : "");
            Summary = new WriteSummary(r);
        }
        return Summary;
    }

    /// <summary>Finishes the file if <see cref="Finish"/> was not called; a failure throws
    /// <see cref="IfcException"/> from Dispose (the native writer is released either way).</summary>
    protected override void BeforeClose()
    {
        if (Summary is null) Finish();
    }

    /// <summary>Releases the writer without finishing it: no file appears at the path (its
    /// temporary file is removed) unless <see cref="Finish"/> already succeeded. Later
    /// operations fail with code "closed".</summary>
    public void Abort() => CloseWithoutFinishing();
}

/// <summary>
/// Edits an existing IFC file. Edits stay in an overlay on the memory-mapped
/// original until <see cref="Save"/>; untouched entities are copied byte for byte.
/// Elements are ids or GlobalIds; building operations (Wall, Slab, ...) add to the
/// file's storeys, in storey-local coordinates. Disposing without Save discards edits.
/// <code>
/// using var e = Editor.Open("model.ifc");
/// e.SetProperty(wallId, "Pset_WallCommon", "FireRating", "REI60");
/// e.Delete(doorId);
/// e.Save("edited.ifc");   // or e.Save() to replace model.ifc atomically
/// </code>
/// </summary>
public sealed class Editor : Building
{
    Editor(string path) : base("editor.open", new { path }) { }

    /// <summary>Opens an IFC file for editing (nothing is loaded into memory).</summary>
    public static Editor Open(string path) => new(path);

    /// <summary>Sets one attribute of an entity.</summary>
    /// <param name="id">Entity id or GlobalId.</param>
    /// <param name="attribute">Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or a 0-based index.</param>
    /// <param name="value">New value; null clears it.</param>
    public AttributeResult SetAttribute(object id, object attribute, object? value)
        => new(Call("set_attribute", new { id, attributes = new Dictionary<string, object?> { [attribute.ToString()!] = value } }));

    /// <summary>Sets several attributes of an entity at once.</summary>
    public AttributeResult SetAttributes(object id, IDictionary<string, object?> attributes) => new(Call("set_attribute", new { id, attributes }));

    /// <summary>Changes or adds a property (the set is created when missing); null removes it.</summary>
    /// <param name="element">Element id or GlobalId.</param>
    /// <param name="pset">Property set name, e.g. "Pset_WallCommon".</param>
    /// <param name="name">Property name, e.g. "FireRating".</param>
    /// <param name="value">String, bool, number, or <c>new { type = "IfcLabel", value = "x" }</c>.</param>
    public PropertySetResult SetProperty(object element, string pset, string name, object? value)
        => new(Call("set_property", new { element, pset, properties = new Dictionary<string, object?> { [name] = value } }), "pset");

    /// <summary>Changes or adds several properties of one set.</summary>
    public PropertySetResult SetProperties(object element, string pset, IDictionary<string, object?> properties)
        => new(Call("set_property", new { element, pset, properties }), "pset");

    /// <summary>Changes or adds a quantity (the element quantity set is created when missing).</summary>
    /// <param name="element">Element id or GlobalId.</param>
    /// <param name="qto">Quantity set name, e.g. "Qto_WallBaseQuantities".</param>
    /// <param name="name">Quantity name, e.g. "NetVolume".</param>
    /// <param name="value">The value; null removes it.</param>
    /// <param name="kind">length, area, volume, count, weight, time (default: from the existing quantity or the name).</param>
    public PropertySetResult SetQuantity(object element, string qto, string name, double? value, string? kind = null)
        => new(Call("set_quantity", new { element, qto, quantities = new Dictionary<string, object?> { [name] = kind is null ? value : new { type = kind, value } } }), "qto");

    /// <summary>Changes or adds several quantities of one set.</summary>
    public PropertySetResult SetQuantities(object element, string qto, IDictionary<string, object?> quantities)
        => new(Call("set_quantity", new { element, qto, quantities }), "qto");

    /// <summary>Deletes elements (ids or GlobalIds) with their openings, fillings and parts, and cleans up
    /// the relationships and property sets that pointed at them.</summary>
    public DeleteResult Delete(params object[] ids) => new(Call("delete_element", new { ids }));

    /// <summary>Raw entity records as edited (a deleted or missing id gives a JSON null).</summary>
    public JsonElement Get(params long[] ids) => Call("get", new { ids });

    /// <summary>One entity as edited, or null when it does not exist or was deleted.</summary>
    public EntityRecord? GetEntity(long id)
    {
        var r = Get(id)[0];
        return r.ValueKind == JsonValueKind.Object ? new EntityRecord(r) : null;
    }

    /// <summary>What has changed so far (added, changed, deleted entities).</summary>
    public EditorStatus Status() => new(Call("status"));

    /// <summary>Writes the edited file to <paramref name="path"/>, or atomically over the opened file when null.</summary>
    /// <param name="path">Output path; null replaces the opened file.</param>
    /// <param name="overwrite">Allow replacing an existing <paramref name="path"/>.</param>
    public SaveResult Save(string? path = null, bool overwrite = false) => new(Call("save", new { path, overwrite }));
}

/// <summary>Stateless operations: create or edit a whole file in one call, and the library version.</summary>
public static class Ifc
{
    /// <summary>Write a whole IFC file in one call: options plus a list of operations (<c>new { op = "wall", ... }</c>).
    /// The file appears only when every operation succeeded.</summary>
    /// <param name="path">Output <c>.ifc</c> path.</param>
    /// <param name="ops">The operations, in order (see docs/ABI.md, Writer).</param>
    /// <param name="options">Writer options: a <see cref="WriterOptions"/> or an anonymous object (units, schema, overwrite, ...).</param>
    public static CreateResult Create(string path, object ops, object? options = null) => new(Call("create", Native.Merge(new { path, ops }, options)));

    /// <summary>Edit a file in one call: open, run <paramref name="ops"/>, save to <paramref name="output"/>
    /// (default: in place, atomically). Nothing is written when an operation fails.</summary>
    public static EditResult Edit(string path, object ops, string? output = null, bool overwrite = false) => new(Call("edit", new { path, ops, output, overwrite }));

    /// <summary>Clash detection across files: opens <paramref name="models"/> and runs <paramref name="tests"/> on them together.</summary>
    /// <param name="models">Paths, or <c>new { path, name }</c> objects (give names when the same file is passed twice).</param>
    /// <param name="tests">The tests, as for <see cref="Model.Clash"/>.</param>
    public static ClashReport Clash(object models, object tests) => new(Call("clash", new { models, tests }));

    /// <summary>Converts the IFC file <paramref name="path"/> to <paramref name="output"/> without keeping it open
    /// (see <see cref="Model.Convert"/>).</summary>
    public static ConvertReport Convert(string path, string output, object? options = null)
    {
        var o = Native.Merge(new { }, options);
        o["path"] = path;
        o["output"] = output;
        return new(Call("convert", o));
    }

    /// <summary>Checks the IFC file <paramref name="path"/> against rules without keeping it open
    /// (see <see cref="Model.Validate"/>).</summary>
    public static ValidationReport Validate(string path, object rules, object? options = null)
    {
        var o = Native.Merge(new { }, options);
        o["path"] = path;
        o["rules"] = JsonSerializer.SerializeToNode(rules);
        return new(Call("validate", o));
    }

    /// <summary>Compiles a validation formula without a model: <see cref="FormulaCheck.Ok"/> and the fields it reads,
    /// or the <see cref="FormulaCheck.Problem"/>; with no formula, <see cref="FormulaCheck.Functions"/>.</summary>
    public static FormulaCheck CheckFormula(string? formula = null) => new(Call("validate_check", new { formula }));

    /// <summary>The formats <see cref="Convert"/> writes.</summary>
    public static IReadOnlyList<ConvertFormat> ConvertFormats()
    {
        var list = new List<ConvertFormat>();
        foreach (var f in Call("convert", new { formats = true }).GetProperty("formats").EnumerateArray()) list.Add(new ConvertFormat(f));
        return list;
    }

    /// <summary>A stateless operation by name, e.g. <c>Ifc.Call("version")</c>.</summary>
    public static JsonElement Call(string op, object? args = null) => CallRequest(Native.Request(op, args));

    static unsafe JsonElement CallRequest(byte[] request)
    {
        Native.Init();
        int st = Native.ifcnext_call_stateless(IntPtr.Zero, request, null, 0, out var j, out var b);
        var (json, _) = Native.TakeBoth(j, b);
        return Native.Check(st, json);
    }

    /// <summary>ABI and library version, and every operation this library offers.</summary>
    public static VersionInfo Version() => new(Call("version"));

    /// <summary>Changes where the library's log records go, for the whole process; with no argument it only
    /// reports. An argument left null keeps its value; <see cref="StopLogFile"/> stops writing to a file.
    /// The environment variables <c>IFCNEXT_LOG</c> and <c>IFCNEXT_LOG_FILE</c> set the same at start-up.</summary>
    /// <param name="level">off, error, warn, info, debug or trace; null keeps the level.</param>
    /// <param name="file">A file to append the records to; null keeps the current file.</param>
    /// <param name="stderr">Print the records on stderr; null keeps the setting.</param>
    /// <exception cref="IfcException">bad_request for a bad level; io when the file cannot be opened (nothing changes).</exception>
    public static LogConfig SetLog(string? level = null, string? file = null, bool? stderr = null) => new(Call("log", new { level, file, stderr }));

    /// <summary>Stops writing log records to a file (the level and stderr output are unchanged).</summary>
    public static LogConfig StopLogFile() => new(CallRequest(Encoding.UTF8.GetBytes("{\"op\":\"log\",\"file\":null}\0")));

    /// <summary>The log records after sequence number <paramref name="since"/>, oldest first (the last 500 are kept).
    /// To follow the log, pass the <see cref="LogRecord.Seq"/> of the last record seen (or <see cref="LogConfig.Seq"/>).</summary>
    /// <param name="since">A record's sequence number; 0 returns every record kept.</param>
    public static IReadOnlyList<LogRecord> LogRecords(long since = 0)
    {
        var list = new List<LogRecord>();
        if (Call("log", new { since }).TryGetProperty("records", out var a) && a.ValueKind == JsonValueKind.Array)
            foreach (var r in a.EnumerateArray()) list.Add(new LogRecord(r));
        return list;
    }

    /// <summary>The diagnostics report: version, platform, build, log configuration, names of the environment
    /// variables set, the last log records and the last error. Attach it to bug reports: it contains no model
    /// contents or secrets.</summary>
    /// <param name="recent">How many of the last log records to include; null: 200 (at most 500).</param>
    public static DiagnosticsReport Diagnostics(int? recent = null) => new(Call("diagnostics", new { recent }));
}

// ------------------------------------------------------------------ typed replies

/// <summary>
/// A reply with typed properties. The raw JSON stays available: <see cref="Json"/>,
/// <see cref="GetProperty"/>, the <c>["field"]</c> indexer, and an implicit conversion to
/// <see cref="JsonElement"/>, so code written against JSON keeps working.
/// </summary>
public abstract class JsonView
{
    /// <summary>Wraps a reply.</summary>
    protected JsonView(JsonElement json) { Json = json; }

    /// <summary>The reply as JSON.</summary>
    public JsonElement Json { get; }

    /// <summary>A field of the reply (throws when it is missing).</summary>
    public JsonElement this[string name] => Json.GetProperty(name);

    /// <summary>A field of the reply (throws when it is missing).</summary>
    public JsonElement GetProperty(string name) => Json.GetProperty(name);

    /// <summary>A field of the reply, if present.</summary>
    public bool TryGetProperty(string name, out JsonElement value)
    {
        if (Json.ValueKind == JsonValueKind.Object) return Json.TryGetProperty(name, out value);
        value = default;
        return false;
    }

    /// <summary>The JSON kind of the reply.</summary>
    public JsonValueKind ValueKind => Json.ValueKind;

    /// <summary>The fields of the reply, as <see cref="JsonElement.EnumerateObject"/>.</summary>
    public JsonElement.ObjectEnumerator EnumerateObject() => Json.EnumerateObject();

    /// <summary>The reply as JSON text.</summary>
    public string GetRawText() => Json.GetRawText();

    /// <summary>The reply as JSON text.</summary>
    public override string ToString() => Json.ValueKind == JsonValueKind.Undefined ? "" : Json.GetRawText();

    /// <summary>The reply as JSON.</summary>
    public static implicit operator JsonElement(JsonView? view) => view?.Json ?? default;

    /// <summary>A string field, or null.</summary>
    protected string? Str(string name) => TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

    /// <summary>An integer field, or null.</summary>
    protected long? LongOrNull(string name) => TryGetProperty(name, out var v) ? AsLong(v) : null;

    /// <summary>An integer field, or 0.</summary>
    protected long Long(string name) => LongOrNull(name) ?? 0;

    /// <summary>A boolean field, or false.</summary>
    protected bool Bool(string name) => TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.True;

    /// <summary>An array of strings (other values as JSON text), or empty.</summary>
    protected IReadOnlyList<string> Strings(string name)
    {
        var list = new List<string>();
        if (TryGetProperty(name, out var a) && a.ValueKind == JsonValueKind.Array)
            foreach (var x in a.EnumerateArray()) list.Add(x.ValueKind == JsonValueKind.String ? x.GetString()! : x.GetRawText());
        return list;
    }

    /// <summary>An array of elements, or empty.</summary>
    protected IReadOnlyList<JsonElement> ArrayOf(string name)
    {
        var list = new List<JsonElement>();
        if (TryGetProperty(name, out var a) && a.ValueKind == JsonValueKind.Array)
            foreach (var x in a.EnumerateArray()) list.Add(x);
        return list;
    }

    internal static long? AsLong(JsonElement v) => v.ValueKind != JsonValueKind.Number ? null : v.TryGetInt64(out var l) ? l : (long)v.GetDouble();

    internal static IReadOnlyDictionary<string, long> Counts(JsonElement o)
    {
        var d = new Dictionary<string, long>();
        if (o.ValueKind == JsonValueKind.Object)
            foreach (var p in o.EnumerateObject()) d[p.Name] = AsLong(p.Value) ?? 0;
        return d;
    }
}

/// <summary>Reply of <see cref="Model.Info"/>.</summary>
public sealed class ModelInfo : JsonView
{
    internal ModelInfo(JsonElement json) : base(json) { }
    /// <summary>"IFC2X3", "IFC4", "IFC4X3", ...</summary>
    public string? Schema => Str("schema");
    /// <summary>Number of entities (STEP instances).</summary>
    public long Entities => Long("entities");
    /// <summary>File size in bytes.</summary>
    public long Bytes => Long("bytes");
    /// <summary>Duplicate entity ids found in the file (0 for a valid file).</summary>
    public long Duplicates => Long("duplicates");
    /// <summary>Entity count per IFC type, upper-case (e.g. "IFCWALL").</summary>
    public IReadOnlyDictionary<string, long> Types => Counts(TryGetProperty("types", out var t) ? t : default);
}

/// <summary>A raw STEP entity: id, type and attribute values (references are strings like "#12").</summary>
public sealed class EntityRecord : JsonView
{
    internal EntityRecord(JsonElement json) : base(json) { }
    /// <summary>STEP id (<c>#12</c> is 12).</summary>
    public long Id => Long("id");
    /// <summary>IFC type, upper-case (e.g. "IFCWALL").</summary>
    public string? Type => Str("type");
    /// <summary>Attribute values in schema order; references are strings like "#12".</summary>
    public JsonElement Args => TryGetProperty("args", out var a) ? a : default;
}

/// <summary>One element from <see cref="Model.Elements"/>. Fields that were not selected are null.</summary>
public sealed class ElementRecord : JsonView
{
    internal ElementRecord(JsonElement json) : base(json) { }
    /// <summary>STEP id.</summary>
    public long? Id => LongOrNull("id");
    /// <summary>IFC GlobalId (22 characters).</summary>
    public string? Guid => Str("guid");
    /// <summary>IFC type, upper-case (e.g. "IFCWALL").</summary>
    public string? Type => Str("type");
    /// <summary>The element's Name.</summary>
    public string? Name => Str("name");
    /// <summary>The storey the element is on.</summary>
    public string? Storey => Str("storey");
    /// <summary>The spatial element that directly contains it (storey, space, ...).</summary>
    public string? Container => Str("container");

    /// <summary>Property sets and quantity sets: set name → property name → value (empty when <c>props</c> was not selected).</summary>
    public IReadOnlyDictionary<string, IReadOnlyDictionary<string, JsonElement>> Props
    {
        get
        {
            var sets = new Dictionary<string, IReadOnlyDictionary<string, JsonElement>>();
            if (TryGetProperty("props", out var p) && p.ValueKind == JsonValueKind.Object)
                foreach (var s in p.EnumerateObject())
                {
                    var d = new Dictionary<string, JsonElement>();
                    if (s.Value.ValueKind == JsonValueKind.Object)
                        foreach (var x in s.Value.EnumerateObject()) d[x.Name] = x.Value;
                    sets[s.Name] = d;
                }
            return sets;
        }
    }

    /// <summary>One property from <c>props</c>, e.g. <c>Property("Pset_WallCommon", "IsExternal")</c>; null when absent.</summary>
    public JsonElement? Property(string pset, string name)
        => TryGetProperty("props", out var p) && p.ValueKind == JsonValueKind.Object && p.TryGetProperty(pset, out var s)
           && s.ValueKind == JsonValueKind.Object && s.TryGetProperty(name, out var v) ? v : null;

    /// <summary>Any returned field by name, e.g. a selected <c>"Pset_WallCommon.IsExternal"</c>; null when absent.</summary>
    public JsonElement? Value(string field) => TryGetProperty(field, out var v) ? v : null;
}

/// <summary>One node of <see cref="Model.Tree"/>: a project, site, building, storey, space or element.</summary>
public sealed class TreeNode : JsonView
{
    internal TreeNode(JsonElement json) : base(json) { }
    /// <summary>STEP id (<c>#12</c> is 12).</summary>
    public long Id => Long("id");
    /// <summary>IFC type, upper-case (e.g. "IFCBUILDINGSTOREY").</summary>
    public string Type => Str("type") ?? "";
    /// <summary>The Name attribute ("" when unset).</summary>
    public string Name => Str("name") ?? "";
    /// <summary>IFC GlobalId ("" when absent).</summary>
    public string Guid => Str("guid") ?? "";
    /// <summary>What the node aggregates, nests or contains, sorted by id (empty for a leaf).</summary>
    public IReadOnlyList<TreeNode> Children
    {
        get
        {
            var c = new List<TreeNode>();
            foreach (var x in ArrayOf("children")) c.Add(new TreeNode(x));
            return c;
        }
    }
}

/// <summary>Reply of <see cref="Model.Units"/>: the project's units and those of the asked fields.</summary>
public sealed class UnitsResult : JsonView
{
    internal UnitsResult(JsonElement json) : base(json) { }
    /// <summary>Unit type to symbol, e.g. <c>"LENGTHUNIT"</c> to <c>"mm"</c>.</summary>
    public IReadOnlyDictionary<string, string> Project => Symbols("project");
    /// <summary>Each asked field that has a unit, to its symbol.</summary>
    public IReadOnlyDictionary<string, string> Fields => Symbols("fields");

    IReadOnlyDictionary<string, string> Symbols(string key)
    {
        var d = new Dictionary<string, string>();
        if (TryGetProperty(key, out var o) && o.ValueKind == JsonValueKind.Object)
            foreach (var p in o.EnumerateObject()) d[p.Name] = p.Value.GetString() ?? "";
        return d;
    }
}

/// <summary>Reply of <see cref="Model.Group"/>.</summary>
public sealed class GroupResult : JsonView
{
    internal GroupResult(JsonElement json) : base(json) { }
    /// <summary>The grouping fields.</summary>
    public IReadOnlyList<string> By => Strings("by");
    /// <summary>The summed properties, in the order of <see cref="GroupRow.Sums"/>.</summary>
    public IReadOnlyList<string> Sum => Strings("sum");
    /// <summary>One row per group.</summary>
    public IReadOnlyList<GroupRow> Rows
    {
        get
        {
            var rows = new List<GroupRow>();
            foreach (var r in ArrayOf("rows")) rows.Add(new GroupRow(r));
            return rows;
        }
    }
}

/// <summary>One group of <see cref="GroupResult"/>.</summary>
public sealed class GroupRow : JsonView
{
    internal GroupRow(JsonElement json) : base(json) { }
    /// <summary>The group's values of the <see cref="GroupResult.By"/> fields (null when an element has none).</summary>
    public IReadOnlyList<string?> Keys
    {
        get
        {
            var k = new List<string?>();
            foreach (var x in ArrayOf("keys")) k.Add(x.ValueKind == JsonValueKind.Null ? null : x.ValueKind == JsonValueKind.String ? x.GetString() : x.GetRawText());
            return k;
        }
    }
    /// <summary>Number of elements in the group.</summary>
    public long Count => Long("count");
    /// <summary>Sums of the <see cref="GroupResult.Sum"/> properties.</summary>
    public IReadOnlyList<double> Sums
    {
        get
        {
            var s = new List<double>();
            foreach (var x in ArrayOf("sums")) s.Add(x.ValueKind == JsonValueKind.Number ? x.GetDouble() : 0);
            return s;
        }
    }
}

/// <summary>The bytes of <see cref="Model.ConvertBytes"/> and their report.</summary>
/// <param name="Data">The converted file.</param>
/// <param name="Report">What was written.</param>
public readonly record struct ConvertedBytes(byte[] Data, ConvertReport Report);

/// <summary>Reply of <see cref="Model.Convert"/>, <see cref="Model.ConvertBytes"/> and <see cref="Ifc.Convert"/>.</summary>
public sealed class ConvertReport : JsonView
{
    internal ConvertReport(JsonElement json) : base(json) { }
    /// <summary>The format written (csv, xlsx, sqlite, parquet, glb, ...).</summary>
    public string? Format => Str("format");
    /// <summary>Files written, main file first (empty for <see cref="Model.ConvertBytes"/>).</summary>
    public IReadOnlyList<string> Files => Strings("files");
    /// <summary>Bytes written, all files together.</summary>
    public long Bytes => Long("bytes");
    /// <summary>Data and schedule formats: each table written.</summary>
    public IReadOnlyList<ConvertTable> Tables
    {
        get
        {
            var t = new List<ConvertTable>();
            foreach (var x in ArrayOf("tables")) t.Add(new ConvertTable(x));
            return t;
        }
    }
    /// <summary>3D formats only (null for the others).</summary>
    public ConvertGeometry? Geometry => TryGetProperty("geometry", out var g) && g.ValueKind == JsonValueKind.Object ? new ConvertGeometry(g) : null;
    /// <summary>Things worth knowing that did not stop the conversion (a cell cut to Excel's limit, ...).</summary>
    public IReadOnlyList<string> Warnings => Strings("warnings");
    /// <summary>Wall-clock seconds.</summary>
    public double Seconds => ClashReport.Num(Json, "seconds");
}

/// <summary>A table of a <see cref="ConvertReport"/> (a sheet in Excel, a record type in XER).</summary>
public sealed class ConvertTable : JsonView
{
    internal ConvertTable(JsonElement json) : base(json) { }
    /// <summary>elements, properties, tree, model (Excel continuation sheets: "elements 2").</summary>
    public string? Name => Str("name");
    /// <summary>Rows written (header not counted).</summary>
    public long Rows => Long("rows");
    /// <summary>Columns.</summary>
    public long Columns => Long("columns");
}

/// <summary>What a 3D conversion wrote.</summary>
public sealed class ConvertGeometry : JsonView
{
    internal ConvertGeometry(JsonElement json) : base(json) { }
    /// <summary>Products written.</summary>
    public long Products => Long("products");
    /// <summary>Triangles written.</summary>
    public long Triangles => Long("triangles");
    /// <summary>Products whose geometry failed (see <c>Json["errors"]</c>: id, error).</summary>
    public long Failed => Long("failed");
    /// <summary>Geometry warnings (parts skipped, fallbacks used).</summary>
    public long Warnings => Long("warnings");
}

/// <summary>A format of <see cref="Ifc.ConvertFormats"/>.</summary>
public sealed class ConvertFormat : JsonView
{
    internal ConvertFormat(JsonElement json) : base(json) { }
    /// <summary>Its name, as <see cref="ConvertOptions.Format"/> takes it.</summary>
    public string? Name => Str("name");
    /// <summary>File extensions, without the dot.</summary>
    public IReadOnlyList<string> Extensions => Strings("extensions");
    /// <summary>data, schedule or geometry.</summary>
    public string? Kind => Str("kind");
    /// <summary>Whether one file holds several tables.</summary>
    public bool MultiTable => Bool("multi_table");
    /// <summary>Whether <see cref="Model.ConvertBytes"/> can make it.</summary>
    public bool InMemory => Bool("bytes");
    /// <summary>For people.</summary>
    public string? Description => Str("description");
}

/// <summary>Reply of <see cref="Model.Validate"/> and <see cref="Ifc.Validate"/>.</summary>
public sealed class ValidationReport : JsonView
{
    internal ValidationReport(JsonElement json) : base(json) { }
    /// <summary>The rule set's name.</summary>
    public string? Name => Str("name");
    /// <summary>The model's schema.</summary>
    public string? Schema => Str("schema");
    /// <summary>No rule of severity "error" failed.</summary>
    public bool Ok => Bool("ok");
    /// <summary>Elements in the model.</summary>
    public long Elements => Long("elements");
    /// <summary>Time spent, in milliseconds.</summary>
    public double Ms => ClashReport.Num(Json, "ms");
    /// <summary>Counts over all rules.</summary>
    public JsonElement Summary => TryGetProperty("summary", out var v) ? v : default;
    /// <summary>One result per rule, in order.</summary>
    public IReadOnlyList<RuleResult> Rules
    {
        get
        {
            var list = new List<RuleResult>();
            foreach (var x in ArrayOf("rules")) list.Add(new RuleResult(x));
            return list;
        }
    }
    /// <summary>The report as text, with <see cref="ValidateOptions.Format"/> "csv" or "text" (null for "json").</summary>
    public string? Text => Str("text");
}

/// <summary>The outcome of one rule of a <see cref="ValidationReport"/>.</summary>
public sealed class RuleResult : JsonView
{
    internal RuleResult(JsonElement json) : base(json) { }
    /// <summary>The rule's id (R1, R2, ... unless given).</summary>
    public string? Id => Str("id");
    /// <summary>The rule's name.</summary>
    public string? Name => Str("name");
    /// <summary>"error", "warning" or "info".</summary>
    public string? Severity => Str("severity");
    /// <summary>"passed", "failed", "error", "empty" (no element in scope) or "not_applicable".</summary>
    public string? Status => Str("status");
    /// <summary>Elements of the rule's types and where.</summary>
    public long Scope => Long("scope");
    /// <summary>Elements where its "if" holds.</summary>
    public long Applicable => Long("applicable");
    /// <summary>Elements that passed.</summary>
    public long Passed => Long("passed");
    /// <summary>Elements whose check is false.</summary>
    public long Failed => Long("failed");
    /// <summary>Elements whose check read no value.</summary>
    public long Missing => Long("missing");
    /// <summary>Elements whose check failed to evaluate.</summary>
    public long Errors => Long("errors");
    /// <summary>The first failures (all are counted).</summary>
    public IReadOnlyList<ValidationFailure> Failures
    {
        get
        {
            var list = new List<ValidationFailure>();
            foreach (var x in ArrayOf("failures")) list.Add(new ValidationFailure(x));
            return list;
        }
    }
    /// <summary>More failures than listed.</summary>
    public bool Truncated => Bool("truncated");
    /// <summary>Fields no element in scope has: often a misspelt property.</summary>
    public IReadOnlyList<string> FieldsWithoutValue => Strings("fields_without_value");
}

/// <summary>An element that did not pass a rule.</summary>
public sealed class ValidationFailure : JsonView
{
    internal ValidationFailure(JsonElement json) : base(json) { }
    /// <summary>STEP id.</summary>
    public long Id => Long("id");
    /// <summary>GlobalId.</summary>
    public string? Guid => Str("guid");
    /// <summary>Entity type, upper case (IFCDOOR).</summary>
    public string? Type => Str("type");
    /// <summary>Name.</summary>
    public string? Name => Str("name");
    /// <summary>"fail" (the check is false), "missing" (it read no value) or "error".</summary>
    public string? Result => Str("result");
    /// <summary>The rule's message for this element.</summary>
    public string? Message => Str("message");
    /// <summary>The fields the check read, and their values on this element.</summary>
    public JsonElement Values => TryGetProperty("values", out var v) ? v : default;
}

/// <summary>One value of <see cref="Model.Evaluate"/>.</summary>
public sealed class EvaluatedValue : JsonView
{
    internal EvaluatedValue(JsonElement json) : base(json) { }
    /// <summary>STEP id; 0 for a model formula.</summary>
    public long Id => Long("id");
    /// <summary>Entity type, upper case.</summary>
    public string? Type => Str("type");
    /// <summary>Name.</summary>
    public string? Name => Str("name");
    /// <summary>The value (null JSON for a missing value), or null when <see cref="Error"/> is set.</summary>
    public JsonElement? Value => TryGetProperty("value", out var v) ? v : null;
    /// <summary>Why the formula has no value on this element, or null.</summary>
    public string? Error => Str("error");
}

/// <summary>Reply of <see cref="Ifc.CheckFormula"/>.</summary>
public sealed class FormulaCheck : JsonView
{
    internal FormulaCheck(JsonElement json) : base(json) { }
    /// <summary>The formula compiles.</summary>
    public bool Ok => Bool("ok");
    /// <summary>The fields it reads.</summary>
    public IReadOnlyList<string> Fields => Strings("fields");
    /// <summary>Why it does not compile, or null.</summary>
    public FormulaProblem? Problem => TryGetProperty("problem", out var p) && p.ValueKind == JsonValueKind.Object ? new FormulaProblem(p) : null;
    /// <summary>With no formula: every function name.</summary>
    public IReadOnlyList<string> Functions => Strings("functions");
}

/// <summary>Why a formula does not compile.</summary>
public sealed class FormulaProblem : JsonView
{
    internal FormulaProblem(JsonElement json) : base(json) { }
    /// <summary>What is wrong.</summary>
    public string? Message => Str("message");
    /// <summary>Line, from 1.</summary>
    public long Line => Long("line");
    /// <summary>Column, from 1.</summary>
    public long Column => Long("column");
    /// <summary>The line with a caret under the mistake.</summary>
    public string? Snippet => Str("snippet");
}

/// <summary>Reply of <see cref="Model.Clash"/> and <see cref="Ifc.Clash"/>.</summary>
public sealed class ClashReport : JsonView
{
    internal ClashReport(JsonElement json) : base(json) { }
    /// <summary>Length unit of distances, points and boxes ("m").</summary>
    public string? Units => Str("units");
    /// <summary>The models' names, as used in <see cref="ClashItem.Model"/>.</summary>
    public IReadOnlyList<string> Models => Strings("models");
    /// <summary>Elements meshed.</summary>
    public long Elements => Long("elements");
    /// <summary>Triangles meshed.</summary>
    public long Triangles => Long("triangles");
    /// <summary>Time spent meshing, in milliseconds.</summary>
    public double MeshMs => Num(Json, "mesh_ms");
    /// <summary>Elements that could not be meshed (left out of the tests).</summary>
    public IReadOnlyList<ClashError> Errors
    {
        get
        {
            var e = new List<ClashError>();
            foreach (var x in ArrayOf("errors")) e.Add(new ClashError(x));
            return e;
        }
    }
    /// <summary>One result per test, in request order.</summary>
    public IReadOnlyList<ClashTestResult> Tests
    {
        get
        {
            var t = new List<ClashTestResult>();
            foreach (var x in ArrayOf("tests")) t.Add(new ClashTestResult(x));
            return t;
        }
    }

    internal static double Num(JsonElement o, string name)
        => o.ValueKind == JsonValueKind.Object && o.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : 0;

    internal static double[] Point(JsonElement v)
    {
        var p = new List<double>();
        if (v.ValueKind == JsonValueKind.Array)
            foreach (var x in v.EnumerateArray()) p.Add(x.ValueKind == JsonValueKind.Number ? x.GetDouble() : 0);
        return p.ToArray();
    }
}

/// <summary>One test of a <see cref="ClashReport"/>.</summary>
public sealed class ClashTestResult : JsonView
{
    internal ClashTestResult(JsonElement json) : base(json) { }
    /// <summary>The test as run (normalized, with defaults filled in).</summary>
    public JsonElement Test => TryGetProperty("test", out var t) ? t : default;
    /// <summary>All clashes found.</summary>
    public long Count => Long("count");
    /// <summary>How many are listed in <see cref="Clashes"/> (capped by the test's limit).</summary>
    public long Listed => Long("listed");
    /// <summary>Element pairs whose boxes overlapped.</summary>
    public long Candidates => Long("candidates");
    /// <summary>Element pairs checked exactly.</summary>
    public long Checked => Long("checked");
    /// <summary>Time spent, in milliseconds.</summary>
    public double Ms => ClashReport.Num(Json, "ms");
    /// <summary>The clashes listed.</summary>
    public IReadOnlyList<Clash> Clashes
    {
        get
        {
            var c = new List<Clash>();
            foreach (var x in ArrayOf("clashes")) c.Add(new Clash(x));
            return c;
        }
    }
}

/// <summary>One clash of a <see cref="ClashTestResult"/>.</summary>
public sealed class Clash : JsonView
{
    internal Clash(JsonElement json) : base(json) { }
    /// <summary>Stable key, "guidA|guidB".</summary>
    public string? Key => Str("key");
    /// <summary>The first element.</summary>
    public ClashItem A => new(TryGetProperty("a", out var a) ? a : default);
    /// <summary>The second element.</summary>
    public ClashItem B => new(TryGetProperty("b", out var b) ? b : default);
    /// <summary>In metres: negative is the overlap depth, positive the gap (clearance).</summary>
    public double Distance => ClashReport.Num(Json, "distance");
    /// <summary>A point of the clash, [x, y, z].</summary>
    public double[] Point => ClashReport.Point(TryGetProperty("point", out var p) ? p : default);
    /// <summary>Box around the clash: [min, max], each [x, y, z].</summary>
    public double[][] Box
    {
        get
        {
            var b = new List<double[]>();
            foreach (var x in ArrayOf("box")) b.Add(ClashReport.Point(x));
            return b.ToArray();
        }
    }
}

/// <summary>An element of a <see cref="Clash"/>.</summary>
public sealed class ClashItem : JsonView
{
    internal ClashItem(JsonElement json) : base(json) { }
    /// <summary>The model's name (see <see cref="ClashReport.Models"/>).</summary>
    public string? Model => Str("model");
    /// <summary>STEP id.</summary>
    public long Id => Long("id");
    /// <summary>IFC GlobalId.</summary>
    public string? Guid => Str("guid");
    /// <summary>IFC type, upper-case (e.g. "IFCWALL").</summary>
    public string? Type => Str("type");
    /// <summary>The element's Name.</summary>
    public string? Name => Str("name");
    /// <summary>The storey the element is on.</summary>
    public string? Storey => Str("storey");
}

/// <summary>An element that could not be meshed for <see cref="ClashReport"/>.</summary>
public sealed class ClashError : JsonView
{
    internal ClashError(JsonElement json) : base(json) { }
    /// <summary>The model's name.</summary>
    public string? Model => Str("model");
    /// <summary>STEP id.</summary>
    public long Id => Long("id");
    /// <summary>What went wrong.</summary>
    public string? Error => Str("error");
}

/// <summary>An element (or opening, door, window) that was written: its id and GlobalId.</summary>
public class ElementRef : JsonView
{
    internal ElementRef(JsonElement json) : base(json) { }
    /// <summary>STEP id.</summary>
    public long Id => Long("id");
    /// <summary>IFC GlobalId, when the reply has one.</summary>
    public string? Guid => Str("guid");
    /// <summary>The door or window placed in an opening, if any.</summary>
    public ElementRef? Fill => TryGetProperty("fill", out var f) && f.ValueKind == JsonValueKind.Object ? new ElementRef(f) : null;
}

/// <summary>Reply of the element operations (Element, Wall, Slab, Space, Column, Beam, Box, Opening).</summary>
public sealed class ElementResult : ElementRef
{
    internal ElementResult(JsonElement json) : base(json) { }
    /// <summary>The wall's openings, in request order, each with its door or window in <see cref="ElementRef.Fill"/>.</summary>
    public IReadOnlyList<ElementRef> Openings
    {
        get
        {
            var o = new List<ElementRef>();
            foreach (var x in ArrayOf("openings")) o.Add(new ElementRef(x));
            return o;
        }
    }
}

/// <summary>Counts of what a writer wrote, and its warnings.</summary>
public sealed class WriteSummary : JsonView
{
    internal WriteSummary(JsonElement json) : base(json) { }
    /// <summary>All entities written.</summary>
    public long Entities => Long("entities");
    /// <summary>Building elements (walls, doors, slabs, ...).</summary>
    public long Elements => Long("elements");
    /// <summary>Spaces.</summary>
    public long Spaces => Long("spaces");
    /// <summary>Storeys.</summary>
    public long Storeys => Long("storeys");
    /// <summary>Element types.</summary>
    public long Types => Long("types");
    /// <summary>Materials.</summary>
    public long Materials => Long("materials");
    /// <summary>Geometry items (meshes, extrusions).</summary>
    public long Items => Long("items");
    /// <summary>Triangles in meshes.</summary>
    public long Triangles => Long("triangles");
    /// <summary>Property and quantity sets.</summary>
    public long Psets => Long("psets");
    /// <summary>Openings.</summary>
    public long Openings => Long("openings");
    /// <summary>Things that were written differently from the request (e.g. an unknown class).</summary>
    public IReadOnlyList<string> Warnings => Strings("warnings");
}

/// <summary>Reply of <see cref="Ifc.Create"/>.</summary>
public sealed class CreateResult : JsonView
{
    internal CreateResult(JsonElement json) : base(json) { }
    /// <summary>The file written.</summary>
    public string? Path => Str("path");
    /// <summary>The reply of each operation, in order.</summary>
    public IReadOnlyList<JsonElement> Results => ArrayOf("results");
    /// <summary>What was written.</summary>
    public WriteSummary Summary => new(TryGetProperty("summary", out var s) ? s : default);
}

/// <summary>Reply of <see cref="Editor.SetAttribute"/>.</summary>
public sealed class AttributeResult : JsonView
{
    internal AttributeResult(JsonElement json) : base(json) { }
    /// <summary>The entity changed.</summary>
    public long Id => Long("id");
    /// <summary>Attribute name → its 0-based index in the entity.</summary>
    public IReadOnlyDictionary<string, long> Set => Counts(TryGetProperty("set", out var s) ? s : default);
}

/// <summary>Reply of <see cref="Editor.SetProperty"/> and <see cref="Editor.SetQuantity"/>.</summary>
public sealed class PropertySetResult : JsonView
{
    readonly string _set;
    internal PropertySetResult(JsonElement json, string set) : base(json) { _set = set; }
    /// <summary>The element.</summary>
    public long Element => Long("element");
    /// <summary>The property set (or element quantity) that holds the value.</summary>
    public long SetId => Long(_set);
    /// <summary>True when the set was created by this call.</summary>
    public bool Created => Bool("created");
}

/// <summary>Reply of <see cref="Editor.Delete"/>.</summary>
public sealed class DeleteResult : JsonView
{
    internal DeleteResult(JsonElement json) : base(json) { }
    /// <summary>Elements deleted, including openings, fillings and parts.</summary>
    public IReadOnlyList<long> Deleted
    {
        get
        {
            var d = new List<long>();
            foreach (var x in ArrayOf("deleted")) d.Add(AsLong(x) ?? 0);
            return d;
        }
    }
    /// <summary>Relationships removed because they became empty.</summary>
    public long Relationships => Long("relationships");
    /// <summary>Property sets removed with the elements.</summary>
    public long PropertySets => Long("property_sets");
    /// <summary>Relationships updated to drop the deleted elements.</summary>
    public long Updated => Long("updated");
}

/// <summary>Reply of <see cref="Editor.Status"/>.</summary>
public sealed class EditorStatus : JsonView
{
    internal EditorStatus(JsonElement json) : base(json) { }
    /// <summary>The opened file.</summary>
    public string? Path => Str("path");
    /// <summary>"IFC2X3", "IFC4", ...</summary>
    public string? Schema => Str("schema");
    /// <summary>Entities in the edited model.</summary>
    public long Entities => Long("entities");
    /// <summary>Entities added.</summary>
    public long Added => Long("added");
    /// <summary>Entities changed.</summary>
    public long Changed => Long("changed");
    /// <summary>Entities deleted.</summary>
    public long Deleted => Long("deleted");
    /// <summary>The id the next new entity gets.</summary>
    public long NextId => Long("next_id");
    /// <summary>Warnings so far.</summary>
    public IReadOnlyList<string> Warnings => Strings("warnings");
}

/// <summary>Reply of <see cref="Editor.Save"/>.</summary>
public sealed class SaveResult : JsonView
{
    internal SaveResult(JsonElement json) : base(json) { }
    /// <summary>The file written.</summary>
    public string? Path => Str("path");
    /// <summary>Size of the file written.</summary>
    public long Bytes => Long("bytes");
    /// <summary>Entities in the file.</summary>
    public long Entities => Long("entities");
    /// <summary>Entities added.</summary>
    public long Added => Long("added");
    /// <summary>Entities changed.</summary>
    public long Changed => Long("changed");
    /// <summary>Entities deleted.</summary>
    public long Deleted => Long("deleted");
    /// <summary>Warnings.</summary>
    public IReadOnlyList<string> Warnings => Strings("warnings");
}

/// <summary>Reply of <see cref="Ifc.Edit"/>.</summary>
public sealed class EditResult : JsonView
{
    internal EditResult(JsonElement json) : base(json) { }
    /// <summary>The file written.</summary>
    public string? Path => Str("path");
    /// <summary>The reply of each operation, in order.</summary>
    public IReadOnlyList<JsonElement> Results => ArrayOf("results");
    /// <summary>What was saved.</summary>
    public SaveResult Saved => new(TryGetProperty("saved", out var s) ? s : default);
}

/// <summary>Reply of <see cref="Ifc.Version"/>.</summary>
public sealed class VersionInfo : JsonView
{
    internal VersionInfo(JsonElement json) : base(json) { }
    /// <summary>C ABI version (1).</summary>
    public int Abi => (int)Long("abi");
    /// <summary>Library version, e.g. "0.1.0".</summary>
    public string? Version => Str("version");
    /// <summary>Objects that can be opened: open, open.stream, writer.new, editor.open.</summary>
    public IReadOnlyList<string> Objects => Strings("objects");
    /// <summary>Operations on a <see cref="Model"/>.</summary>
    public IReadOnlyList<string> ModelOps => Strings("model_ops");
    /// <summary>Operations on a <see cref="Writer"/>.</summary>
    public IReadOnlyList<string> WriterOps => Strings("writer_ops");
    /// <summary>Operations on an <see cref="Editor"/>.</summary>
    public IReadOnlyList<string> EditorOps => Strings("editor_ops");
    /// <summary>Stateless operations (<see cref="Ifc"/>): version, create, edit, log, diagnostics.</summary>
    public IReadOnlyList<string> StaticOps => Strings("static_ops");
}

/// <summary>One record of the library's log (<see cref="Ifc.LogRecords"/>, <see cref="Ifc.Diagnostics"/>).</summary>
public sealed class LogRecord : JsonView
{
    internal LogRecord(JsonElement json) : base(json) { }
    /// <summary>Sequence number: 1 for the first record of the process, then +1.</summary>
    public long Seq => Long("seq");
    /// <summary>UTC time, e.g. "2026-12-11T09:30:00.123Z" (null: no clock).</summary>
    public string? Time => Str("time");
    /// <summary>"error", "warn", "info", "debug" or "trace".</summary>
    public string? Level => Str("level");
    /// <summary>The module that logged it ("ifcnext::op", "ifcnext::model", ...).</summary>
    public string? Target => Str("target");
    /// <summary>The operation running when it was logged, e.g. "open" (null: none).</summary>
    public string? Op => Str("op");
    /// <summary>The message (never file contents, credentials or URL query strings).</summary>
    public string? Message => Str("message");
}

/// <summary>Reply of <see cref="Ifc.SetLog"/>: where log records go.</summary>
public sealed class LogConfig : JsonView
{
    internal LogConfig(JsonElement json) : base(json) { }
    /// <summary>The level: off, error, warn, info, debug or trace.</summary>
    public string? Level => Str("level");
    /// <summary>The file records are appended to (null: none).</summary>
    public string? File => Str("file");
    /// <summary>Whether records are printed on stderr.</summary>
    public bool Stderr => Bool("stderr");
    /// <summary>Records kept in memory (the last 500).</summary>
    public long Capacity => Long("capacity");
    /// <summary>Sequence number of the last record (0: none yet); pass it to <see cref="Ifc.LogRecords"/> to follow the log.</summary>
    public long Seq => Long("seq");
}

/// <summary>The log configuration in a <see cref="DiagnosticsReport"/>.</summary>
public sealed class LogSettings : JsonView
{
    internal LogSettings(JsonElement json) : base(json) { }
    /// <summary>The level: off, error, warn, info, debug or trace.</summary>
    public string? Level => Str("level");
    /// <summary>The file records are appended to (null: none).</summary>
    public string? File => Str("file");
    /// <summary>Whether records are printed on stderr.</summary>
    public bool Stderr => Bool("stderr");
    /// <summary>Whether the library's own logger is installed (false: the host application's logger was first).</summary>
    public bool Installed => Bool("installed");
}

/// <summary>The platform the library was built for.</summary>
public sealed class TargetInfo : JsonView
{
    internal TargetInfo(JsonElement json) : base(json) { }
    /// <summary>"windows", "linux", "macos", ...</summary>
    public string? Os => Str("os");
    /// <summary>"x86_64", "aarch64", ...</summary>
    public string? Arch => Str("arch");
    /// <summary>"windows" or "unix".</summary>
    public string? Family => Str("family");
    /// <summary>64 or 32.</summary>
    public int PointerWidth => (int)Long("pointer_width");
}

/// <summary>Reply of <see cref="Ifc.Diagnostics"/>: the report to attach to a bug report
/// (it contains no model contents or secrets).</summary>
public sealed class DiagnosticsReport : JsonView
{
    internal DiagnosticsReport(JsonElement json) : base(json) { }
    /// <summary>Library version, e.g. "0.1.0".</summary>
    public string? Version => Str("version");
    /// <summary>C ABI version (1).</summary>
    public int Abi => (int)Long("abi");
    /// <summary>The front end the library runs in ("c-abi" for this binding).</summary>
    public string? Host => Str("host");
    /// <summary>The platform the library was built for.</summary>
    public TargetInfo Target => new(TryGetProperty("target", out var t) ? t : default);
    /// <summary>"debug" or "release".</summary>
    public string? Build => Str("build");
    /// <summary>Worker threads.</summary>
    public int Threads => (int)Long("threads");
    /// <summary>The log configuration.</summary>
    public LogSettings Log => new(TryGetProperty("log", out var l) ? l : default);
    /// <summary>Names (never values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables.</summary>
    public IReadOnlyList<string> Env => Strings("env");
    /// <summary>The last log records, oldest first.</summary>
    public IReadOnlyList<LogRecord> Recent
    {
        get
        {
            var list = new List<LogRecord>();
            foreach (var r in ArrayOf("recent")) list.Add(new LogRecord(r));
            return list;
        }
    }
    /// <summary>The last error logged, or null.</summary>
    public LogRecord? LastError => TryGetProperty("last_error", out var e) && e.ValueKind == JsonValueKind.Object ? new LogRecord(e) : null;
}

// ------------------------------------------------------------------ typed requests

/// <summary>
/// Base of the typed request options. Properties are sent in snake_case and null ones are
/// left out; <see cref="Extra"/> adds any other request field by its JSON name.
/// </summary>
public abstract class RequestFields
{
    /// <summary>More request fields by JSON name (for options without a property here).</summary>
    [JsonExtensionData] public Dictionary<string, object>? Extra { get; set; }
}

/// <summary>Options of <see cref="Model.Convert"/>, <see cref="Model.ConvertBytes"/> and <see cref="Ifc.Convert"/>
/// (docs/ABI.md, "convert"); null properties are left out (the library's defaults).</summary>
public sealed class ConvertOptions : RequestFields
{
    /// <summary>csv, tsv, json, ndjson, xlsx, sqlite, parquet, duckdb, xer, obj, stl, glb, gltf, usd; null: from the output's extension.</summary>
    public string? Format { get; set; }
    /// <summary>Replace an existing output (default false: an existing file is an "exists" error).</summary>
    public bool? Overwrite { get; set; }
    /// <summary>Only these IFC classes (globs allowed, e.g. "IfcWall*").</summary>
    public string[]? Types { get; set; }
    /// <summary>Filters, all must match, as for <see cref="Model.Elements"/> (e.g. "storey=Level 1").</summary>
    public string[]? Where { get; set; }
    /// <summary>Data formats: the tables: elements, properties, tree, model (default elements; all four for xlsx, sqlite, duckdb).</summary>
    public string[]? Tables { get; set; }
    /// <summary>Data formats: one column per property in elements (default true for csv, tsv, xlsx, parquet).</summary>
    public bool? Wide { get; set; }
    /// <summary>Data formats: the columns of elements, in order.</summary>
    public string[]? Select { get; set; }
    /// <summary>Data formats: include property and quantity values (default true).</summary>
    public bool? Properties { get; set; }
    /// <summary>Data formats: the source file named in the model table (default: the model's file name).</summary>
    public string? Source { get; set; }
    /// <summary>XER: "tasks" (the model's IfcTasks, default) or "elements" (one activity per element, by storey).</summary>
    public string? Activities { get; set; }
    /// <summary>DuckDB: the duckdb program (default IFCNEXT_DUCKDB, else duckdb on the PATH).</summary>
    public string? Duckdb { get; set; }
    /// <summary>Geometry: IFC classes to skip (default IfcOpeningElement, IfcSpace, IfcSpatialZone).</summary>
    public string[]? Exclude { get; set; }
    /// <summary>Geometry: subtract openings (default true).</summary>
    public bool? Openings { get; set; }
    /// <summary>Geometry: fewest segments per full circle, 3 to 1024 (default 24). Large radii get more, to stay within 1 mm.</summary>
    public int? Segments { get; set; }
    /// <summary>Geometry: Y-up coordinates (default true for glb and gltf).</summary>
    public bool? YUp { get; set; }
    /// <summary>Geometry: move the model's centre to the origin.</summary>
    public bool? Center { get; set; }
    /// <summary>GLB: a new file (out.part1.glb, ...) past this many MB of binary buffer (default 1536).</summary>
    public int? SplitMb { get; set; }
    /// <summary>glTF: the buffer inside the .gltf (base64) instead of a .bin next to it.</summary>
    public bool? Embed { get; set; }
    /// <summary>CSV / TSV: for a file to open in Excel. Adds a byte order mark, and a ' before text that would run as a formula.</summary>
    public bool? ForExcel { get; set; }
}

/// <summary>Options of <see cref="Model.Validate"/> and <see cref="Ifc.Validate"/>; null properties are left out.</summary>
public sealed class ValidateOptions : RequestFields
{
    /// <summary>Failures listed per rule (all are counted).</summary>
    public int? MaxFailures { get; set; }
    /// <summary>False: leave out the values each failing check read.</summary>
    public bool? Values { get; set; }
    /// <summary>Only these STEP ids.</summary>
    public long[]? Ids { get; set; }
    /// <summary>Only these rule ids.</summary>
    public string[]? Only { get; set; }
    /// <summary>The least severe rules to run: "error", "warning" or "info".</summary>
    public string? Severity { get; set; }
    /// <summary>"json" (default), or "csv" / "text": then the report has only <see cref="ValidationReport.Ok"/> and <see cref="ValidationReport.Text"/>.</summary>
    public string? Format { get; set; }
}

/// <summary>Options of <see cref="Writer.Create(string, WriterOptions, string, string)"/>.</summary>
public sealed class WriterOptions : RequestFields
{
    /// <summary>IfcProject name.</summary>
    public string? Project { get; set; }
    /// <summary>IfcSite name.</summary>
    public string? Site { get; set; }
    /// <summary>IfcBuilding name.</summary>
    public string? Building { get; set; }
    /// <summary>Author in the file header and owner history.</summary>
    public string? Author { get; set; }
    /// <summary>Organization in the file header and owner history.</summary>
    public string? Organization { get; set; }
    /// <summary>Application name in the owner history.</summary>
    public string? Application { get; set; }
    /// <summary>Application version.</summary>
    public string? ApplicationVersion { get; set; }
    /// <summary>File timestamp (Unix seconds); now when null.</summary>
    public long? Timestamp { get; set; }
    /// <summary>Seed for reproducible GlobalIds.</summary>
    public long? Seed { get; set; }
    /// <summary>Stable key that gives the project the same GlobalId on every export.</summary>
    public string? ProjectKey { get; set; }
}

/// <summary>Fields every element accepts (<see cref="Building.Element(string, ElementFields)"/> and the building operations).</summary>
public class ElementFields : RequestFields
{
    /// <summary>Name (for a space: its number).</summary>
    public string? Name { get; set; }
    /// <summary>Description.</summary>
    public string? Description { get; set; }
    /// <summary>ObjectType.</summary>
    public string? ObjectType { get; set; }
    /// <summary>Tag (e.g. a host id or mark).</summary>
    public string? Tag { get; set; }
    /// <summary>PredefinedType, e.g. "FLOOR", "SOLIDWALL".</summary>
    public string? PredefinedType { get; set; }
    /// <summary>LongName (spaces).</summary>
    public string? LongName { get; set; }
    /// <summary>GlobalId to use (22-char IFC form or a UUID).</summary>
    public string? Guid { get; set; }
    /// <summary>Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.</summary>
    public string? Key { get; set; }
    /// <summary>Storey name or id; the last storey added when null.</summary>
    public object? Storey { get; set; }
    /// <summary>Material name or id.</summary>
    public object? Material { get; set; }
    /// <summary>Element type name or id (from <see cref="Building.Type"/>).</summary>
    public object? Type { get; set; }
    /// <summary>Colour: "#RRGGBB" or "#RRGGBBAA".</summary>
    public string? Color { get; set; }
    /// <summary>Placement: <c>new { origin = new[] {x, y, z}, x_axis = ..., z_axis = ... }</c> or a 16-number matrix.</summary>
    public object? Placement { get; set; }
    /// <summary>Geometry items from <see cref="Building.Mesh"/> / <see cref="Building.Extrusion"/>.</summary>
    public long[]? Items { get; set; }
    /// <summary>Inline extrusions: <c>new { profile, depth, position?, direction?, color? }</c>.</summary>
    public object[]? Extrusions { get; set; }
    /// <summary>OverallHeight (doors, windows).</summary>
    public double? OverallHeight { get; set; }
    /// <summary>OverallWidth (doors, windows).</summary>
    public double? OverallWidth { get; set; }
    /// <summary>Attributes only this class has, by name, e.g. <c>{ ["NominalDiameter"] = 0.016 }</c>.</summary>
    public Dictionary<string, object?>? Attributes { get; set; }
    /// <summary>Property sets: set name → property name → value, e.g.
    /// <c>{ ["Pset_WallCommon"] = new() { ["FireRating"] = "REI60" } }</c>.</summary>
    public Dictionary<string, Dictionary<string, object?>>? Psets { get; set; }
    /// <summary>Quantity sets: set name → quantity name → value (type from the name, or <c>new { type = "volume", value = 2.4 }</c>).</summary>
    public Dictionary<string, Dictionary<string, object?>>? Quantities { get; set; }
}

/// <summary>A door, window or bare opening in a wall (<see cref="WallOptions.Openings"/>).</summary>
public sealed class WallOpening : RequestFields
{
    /// <summary>Distance along the wall from its start to the near edge of the opening.</summary>
    public double Offset { get; set; }
    /// <summary>Opening width.</summary>
    public double Width { get; set; }
    /// <summary>Opening height.</summary>
    public double Height { get; set; }
    /// <summary>Sill height above the wall base: 0 (default) makes a door, more makes a window.</summary>
    public double? Sill { get; set; }
    /// <summary>"door", "window" or "opening" (a bare hole); overrides the choice from <see cref="Sill"/>.</summary>
    public string? Kind { get; set; }
    /// <summary>Name of the opening's door or window.</summary>
    public string? Name { get; set; }
    /// <summary><c>false</c> for a bare hole, or element fields for the door / window (name, type, psets).</summary>
    public object? Fill { get; set; }
}

/// <summary>Options of <see cref="Building.Wall(double[], double[], double, double, WallOptions)"/>.</summary>
public sealed class WallOptions : ElementFields
{
    /// <summary>Base height above the storey.</summary>
    public double? Base { get; set; }
    /// <summary>Pset_WallCommon.IsExternal.</summary>
    public bool? External { get; set; }
    /// <summary>Pset_WallCommon.LoadBearing.</summary>
    public bool? LoadBearing { get; set; }
    /// <summary>Extend the wall beyond its start point (e.g. half a thickness to close a corner).</summary>
    public double? ExtendStart { get; set; }
    /// <summary>Extend the wall beyond its end point.</summary>
    public double? ExtendEnd { get; set; }
    /// <summary>Doors and windows: <c>[new() { Offset = 1000, Width = 900, Height = 2100 }]</c>.</summary>
    public WallOpening[]? Openings { get; set; }
}

/// <summary>Options of <see cref="Building.Slab(double, SlabOptions)"/>.</summary>
public sealed class SlabOptions : ElementFields
{
    /// <summary>Rectangle [x0, y0, x1, y1].</summary>
    public double[]? Rect { get; set; }
    /// <summary>Outline [[x, y], ...] (instead of <see cref="Rect"/>).</summary>
    public double[][]? Outline { get; set; }
    /// <summary>Height of the top face above the storey (default 0).</summary>
    public double? Elevation { get; set; }
    /// <summary>Holes, each an outline [[x, y], ...].</summary>
    public double[][][]? Holes { get; set; }
    /// <summary>IFC class: "IfcSlab" (default), "IfcRoof", "IfcCovering", ...</summary>
    public string? Class { get; set; }
}

/// <summary>Options of <see cref="Building.Space(double, SpaceOptions)"/>. <see cref="ElementFields.Name"/> is the room number,
/// <see cref="ElementFields.LongName"/> the room name.</summary>
public sealed class SpaceOptions : ElementFields
{
    /// <summary>Rectangle [x0, y0, x1, y1].</summary>
    public double[]? Rect { get; set; }
    /// <summary>Outline [[x, y], ...] (instead of <see cref="Rect"/>).</summary>
    public double[][]? Outline { get; set; }
    /// <summary>Base height above the storey.</summary>
    public double? Base { get; set; }
}

/// <summary>Options of <see cref="Building.Column(double[], double, ColumnOptions)"/>: Width and Depth, or Diameter.</summary>
public sealed class ColumnOptions : ElementFields
{
    /// <summary>Section width (rectangular column).</summary>
    public double? Width { get; set; }
    /// <summary>Section depth (rectangular column).</summary>
    public double? Depth { get; set; }
    /// <summary>Diameter (round column).</summary>
    public double? Diameter { get; set; }
    /// <summary>Rotation in degrees.</summary>
    public double? Rotation { get; set; }
    /// <summary>Base height above the storey.</summary>
    public double? Base { get; set; }
}

/// <summary>Options of <see cref="Building.Beam(double[], double[], double, double, BeamOptions)"/>.</summary>
public sealed class BeamOptions : ElementFields
{
    /// <summary>Where the axis runs in the section: "center" (default), "top" or "bottom".</summary>
    public string? Justify { get; set; }
}
