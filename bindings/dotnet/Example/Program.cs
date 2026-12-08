// ifcnext from C#: the example used in the docs (site/docs/sdk-csharp.html).
// usage: dotnet run --project bindings/dotnet/Example -- <model.ifc>   (IFCNEXT_LIB=<library>)
using System;
using Ifcnext;

using var m = Model.Open(args[0]);                 // disposed (closed) at the end

var info = m.Info();                               // System.Text.Json.JsonElement
Console.WriteLine($"schema {info.GetProperty("schema").GetString()}, {info.GetProperty("entities").GetInt32()} entities");

Console.WriteLine($"walls: {m.Count(types: new[] { "IfcWall" })}");   // answered from the index

// elements: a lazy sequence of JSON records
foreach (var rec in m.Elements(types: new[] { "IfcWall", "IfcSlab" }, select: new[] { "id", "name", "storey" }))
    Console.WriteLine($"{rec.GetProperty("id").GetInt64()} {rec.GetProperty("name").GetString()} {rec.GetProperty("storey").GetString()}");

// any operation by name: group by storey and count
var groups = m.Call("group", new { types = new[] { "IfcWall", "IfcSlab" }, by = new[] { "storey" } });
foreach (var row in groups.GetProperty("rows").EnumerateArray())
    Console.WriteLine($"{row.GetProperty("keys")[0].GetString()}: {row.GetProperty("count").GetInt32()} elements");

// errors are IfcException with a machine-readable code
try { m.Elements(where: new[] { "bad filter" }); }
catch (IfcException e) { Console.WriteLine($"error: {e.Code}"); }
