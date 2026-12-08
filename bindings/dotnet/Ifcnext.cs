// ifcnext for .NET (C#, F#, VB) via P/Invoke over the frozen C ABI. net8.0+, no NuGet deps.
//
//   using var m = Ifcnext.Model.Open("model.ifc");
//   Console.WriteLine(m.Info().GetProperty("schema"));
//   foreach (var rec in m.Elements(types: new[] { "IfcWall" })) Console.WriteLine(rec);
//
// Library: IFCNEXT_LIB, or ifcnext.dll / libifcnext.so / libifcnext.dylib on the loader path.
// Every feature is a JSON op: handle.Call(op, args) / handle.Stream(op, args).
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Ifcnext;

public sealed class IfcException : Exception
{
    public string Code { get; }
    public string Detail { get; }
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
            var dir = Path.GetDirectoryName(asm.Location) ?? "";
            var file = OperatingSystem.IsWindows() ? "ifcnext.dll" : OperatingSystem.IsMacOS() ? "libifcnext.dylib" : "libifcnext.so";
            var os = OperatingSystem.IsWindows() ? "win" : OperatingSystem.IsMacOS() ? "osx" : "linux";
            var arch = RuntimeInformation.ProcessArchitecture == Architecture.Arm64 ? "arm64" : "x64";
            foreach (var p in new[] { Path.Combine(dir, "runtimes", $"{os}-{arch}", "native", file), Path.Combine(dir, file) })
                if (File.Exists(p)) return NativeLibrary.Load(p);
            return IntPtr.Zero; // default probing (deps.json, loader path)
        });
        if (ifcnext_abi_version() != 1) throw new InvalidOperationException("ifcnext ABI mismatch");
    }

    public static void Init() { } // runs the static constructor

    [DllImport(Lib)] public static extern uint ifcnext_abi_version();
    [DllImport(Lib)] public static extern int ifcnext_new(byte[] request, out IntPtr handle, out Bytes json);
    [DllImport(Lib)] public static extern int ifcnext_call(IntPtr handle, byte[] request, byte* input, nuint inLen, out Bytes json, out Bytes bin);
    [DllImport(Lib)] public static extern int ifcnext_stream(IntPtr handle, byte[] request, byte* input, nuint inLen, out IntPtr stream, out Bytes json);
    [DllImport(Lib)] public static extern int ifcnext_next(IntPtr stream, out Bytes json, out Bytes bin);
    [DllImport(Lib)] public static extern void ifcnext_stream_close(IntPtr stream);
    [DllImport(Lib)] public static extern void ifcnext_close(IntPtr handle);
    [DllImport(Lib)] public static extern void ifcnext_free(Bytes bytes);

    /// Copy a returned buffer into managed memory and free it.
    public static byte[] Take(Bytes b)
    {
        var a = b.Len == 0 ? Array.Empty<byte>() : new ReadOnlySpan<byte>(b.Ptr, checked((int)b.Len)).ToArray();
        ifcnext_free(b);
        return a;
    }

    public static JsonElement Check(int status, byte[] json)
    {
        JsonElement doc = json.Length == 0 ? default : JsonDocument.Parse(json).RootElement.Clone();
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

    /// Fixed arguments with optional extra fields on top (anonymous object, dictionary or JsonObject).
    public static JsonObject Merge(object fixedArgs, object? extra)
    {
        var o = JsonSerializer.SerializeToNode(fixedArgs)!.AsObject();
        if (extra is not null)
            foreach (var (k, v) in JsonSerializer.SerializeToNode(extra)!.AsObject())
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

public readonly record struct Result(JsonElement Json, byte[] Bin);

/// Any ABI object (model, writer, ...). Generic Call / Stream.
public class Handle : IDisposable
{
    IntPtr _h;
    public JsonElement Description { get; }

    protected Handle(string op, object args)
    {
        Native.Init();
        int st = Native.ifcnext_new(Native.Request(op, args), out var h, out var j);
        Description = Native.Check(st, Native.Take(j));
        _h = h;
    }

    IntPtr Live => _h != IntPtr.Zero ? _h : throw new IfcException("closed", "handle is closed");

    public unsafe Result CallRaw(string op, object? args = null, ReadOnlySpan<byte> input = default)
    {
        fixed (byte* p = input)
        {
            int st = Native.ifcnext_call(Live, Native.Request(op, args), p, (nuint)input.Length, out var j, out var b);
            var json = Native.Take(j);
            var bin = Native.Take(b);
            return new Result(Native.Check(st, json), bin);
        }
    }

    public JsonElement Call(string op, object? args = null) => CallRaw(op, args).Json;

    /// Streams one record at a time; the request is validated eagerly (errors throw here).
    public unsafe IEnumerable<JsonElement> Stream(string op, object? args = null, ReadOnlySpan<byte> input = default)
    {
        IntPtr s;
        fixed (byte* p = input)
        {
            int st = Native.ifcnext_stream(Live, Native.Request(op, args), p, (nuint)input.Length, out s, out var j);
            Native.Check(st, Native.Take(j));
        }
        return Records(s);
    }

    static IEnumerable<JsonElement> Records(IntPtr s)
    {
        try
        {
            while (true)
            {
                int st = Native.ifcnext_next(s, out var j, out var b);
                var json = Native.Take(j);
                Native.Take(b);
                if (st == Native.END) yield break;
                yield return Native.Check(st, json);
            }
        }
        finally { Native.ifcnext_stream_close(s); }
    }

    /// Runs once before the handle is closed (a writer finishes its file here).
    protected virtual void BeforeClose() { }

    public void Dispose()
    {
        if (_h != IntPtr.Zero)
        {
            try { BeforeClose(); }
            finally { Native.ifcnext_close(_h); _h = IntPtr.Zero; }
        }
        GC.SuppressFinalize(this);
    }
    ~Handle() { if (_h != IntPtr.Zero) Native.ifcnext_close(_h); }
}

/// A read-only IFC model.
public sealed class Model : Handle
{
    Model(string path) : base("open", new { path }) { }
    public static Model Open(string path) => new(path);

    public JsonElement Info() => Call("info");
    public long Count(string[]? types = null, string[]? where = null) => Call("count", new { types, where }).GetProperty("count").GetInt64();
    public JsonElement Get(params long[] ids) => Call("get", new { ids });
    public IEnumerable<JsonElement> Elements(string[]? types = null, string[]? where = null, string[]? select = null, int? limit = null)
        => Stream("elements", new { types, where, select, limit });
    public IEnumerable<JsonElement> Entities(string? type = null) => Stream("entities", new { type });
}

/// Building operations shared by <see cref="Writer"/> and <see cref="Editor"/> (Storey, Wall, Slab, ...).
public abstract class Building : Handle
{
    protected Building(string op, object args) : base(op, args) { }

    protected static long Id(JsonElement e, string k = "id") => e.GetProperty(k).GetInt64();

    public long Storey(string name, double elevation = 0, object? fields = null) => Id(Call("storey", Native.Merge(new { name, elevation }, fields)));
    public long Material(string name, string? color = null, object? fields = null) => Id(Call("material", Native.Merge(new { name, color }, fields)));
    public long Type(string ifcClass, string? name = null, object? fields = null) => Id(Call("type", Native.Merge(new { @class = ifcClass, name }, fields)));
    /// Flat x,y,z positions and 0-based triangle indices; returns the geometry item.
    public long Mesh(double[] positions, uint[] indices, string? color = null) => Id(Call("mesh", new { positions, indices, color }), "item");
    /// fields: position, direction, color.
    public long Extrusion(object profile, double depth, object? fields = null) => Id(Call("extrusion", Native.Merge(new { profile, depth }, fields)), "item");
    /// Any element in world coordinates (items, extrusions, meshes, placement, openings, ...): {id, guid}.
    public JsonElement Element(string ifcClass, object? fields = null) => Call("element", Native.Merge(new { @class = ifcClass }, fields));
    /// Cut an opening into <paramref name="host"/>; <c>fill</c> is an element id or an element request.
    public JsonElement Opening(long host, object fields) => Call("opening", Native.Merge(new { host }, fields));
    public long? Pset(object element, string name, object? properties = null, object? quantities = null)
    {
        var r = Call("pset", new { element, name, properties, quantities }).GetProperty("id");
        return r.ValueKind == JsonValueKind.Null ? null : r.GetInt64();
    }
    /// A straight wall; fields.openings = [{offset, width, height, sill?, kind?, name?, fill?}].
    public JsonElement Wall(double[] start, double[] end, double thickness, double height, object? fields = null)
        => Call("wall", Native.Merge(new { start, end, thickness, height }, fields));
    /// fields: rect [x0,y0,x1,y1] or outline [[x,y],...], elevation (top), holes, @class (IfcRoof, ...).
    public JsonElement Slab(double thickness, object fields) => Call("slab", Native.Merge(new { thickness }, fields));
    public JsonElement Space(double height, object fields) => Call("space", Native.Merge(new { height }, fields));
    /// fields: width / depth, or diameter; rotation in degrees; base.
    public JsonElement Column(double[] at, double height, object fields) => Call("column", Native.Merge(new { at, height }, fields));
    public JsonElement Beam(double[] start, double[] end, double width, double height, object? fields = null)
        => Call("beam", Native.Merge(new { start, end, width, height }, fields));
    public JsonElement Box(string ifcClass, double[] min, double[] max, object? fields = null)
        => Call("box", Native.Merge(new { @class = ifcClass, min, max }, fields));

}

/// <summary>
/// Creates an IFC file. Every method writes at once; <see cref="Finish"/> (or
/// Dispose) completes the file. Lengths are in <c>units</c>; heights (base,
/// elevation, sill, z of beam/box) are relative to the storey; building
/// operations use the last storey unless <c>storey</c> names another.
/// <c>fields</c> are extra request fields (name, material, type, color, psets,
/// quantities, key, openings, ...) as an anonymous object (<c>@class</c> for
/// "class"), a dictionary or a JsonObject; see docs/ABI.md (Writer).
/// <code>
/// using var w = Writer.Create("flat.ifc", units: "mm");
/// w.Storey("Level 1");
/// w.Wall([0, 0], [6000, 0], 200, 3000, new { openings = new[] { new { offset = 1000, width = 900, height = 2100 } } });
/// </code>
/// </summary>
public sealed class Writer : Building
{
    Writer(string path, string schema, string units, object? options)
        : base("writer.new", Native.Merge(new { path, schema, units }, options)) { }

    public static Writer Create(string path, string schema = "IFC4", string units = "m", object? options = null) => new(path, schema, units, options);

    /// The summary once the file is finished.
    public JsonElement? Summary { get; private set; }

    /// Complete the file; returns the summary (counts and warnings).
    public JsonElement Finish() => Summary ??= Call("finish");

    protected override void BeforeClose()
    {
        if (Summary is null) { try { Finish(); } catch (IfcException) { /* closing still completes the file */ } }
    }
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
    public static Editor Open(string path) => new(path);

    /// attribute: Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or an index.
    public JsonElement SetAttribute(object id, object attribute, object? value)
        => Call("set_attribute", new { id, attributes = new Dictionary<string, object?> { [attribute.ToString()!] = value } });
    public JsonElement SetAttributes(object id, IDictionary<string, object?> attributes) => Call("set_attribute", new { id, attributes });
    /// Change or add a property (the set is created when missing); null removes it.
    public JsonElement SetProperty(object element, string pset, string name, object? value)
        => Call("set_property", new { element, pset, properties = new Dictionary<string, object?> { [name] = value } });
    public JsonElement SetProperties(object element, string pset, IDictionary<string, object?> properties) => Call("set_property", new { element, pset, properties });
    /// kind: length, area, volume, count, weight, time (default: from the existing quantity or the name).
    public JsonElement SetQuantity(object element, string qto, string name, double? value, string? kind = null)
        => Call("set_quantity", new { element, qto, quantities = new Dictionary<string, object?> { [name] = kind is null ? value : new { type = kind, value } } });
    public JsonElement SetQuantities(object element, string qto, IDictionary<string, object?> quantities) => Call("set_quantity", new { element, qto, quantities });
    /// Delete elements (ids or GlobalIds) with their openings, fillings and parts.
    public JsonElement Delete(params object[] ids) => Call("delete_element", new { ids });
    public JsonElement Get(params long[] ids) => Call("get", new { ids });
    public JsonElement Status() => Call("status");
    /// Write to <paramref name="path"/>, or atomically over the opened file when null.
    public JsonElement Save(string? path = null, bool overwrite = false) => Call("save", new { path, overwrite });
}

public static class Ifc
{
    /// <summary>Write a whole IFC file in one call: options plus a list of operations (<c>new { op = "wall", ... }</c>).
    /// The file appears only when every operation succeeded.</summary>
    public static JsonElement Create(string path, object ops, object? options = null) => Call("create", Native.Merge(new { path, ops }, options));

    /// <summary>Edit a file in one call: open, run <paramref name="ops"/>, save to <paramref name="output"/>
    /// (default: in place, atomically). Nothing is written when an operation fails.</summary>
    public static JsonElement Edit(string path, object ops, string? output = null, bool overwrite = false) => Call("edit", new { path, ops, output, overwrite });

    /// A stateless operation, e.g. Ifc.Call("version").
    public static unsafe JsonElement Call(string op, object? args = null)
    {
        Native.Init();
        int st = Native.ifcnext_call(IntPtr.Zero, Native.Request(op, args), null, 0, out var j, out var b);
        var json = Native.Take(j);
        Native.Take(b);
        return Native.Check(st, json);
    }
    public static JsonElement Version() => Call("version");
}
