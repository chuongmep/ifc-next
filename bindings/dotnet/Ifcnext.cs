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

    public void Dispose()
    {
        if (_h != IntPtr.Zero) { Native.ifcnext_close(_h); _h = IntPtr.Zero; }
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

public static class Ifc
{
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
