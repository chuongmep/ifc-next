// ifcnext from C#: the example used in the docs (ifcnext.org/docs/sdk-csharp.html).
// usage: dotnet run --project bindings/dotnet/Example -- <model.ifc>   (IFCNEXT_LIB=<library>)
using System;
using Ifcnext;

using var m = Model.Open(args[0]);                 // disposed (closed) at the end

var info = m.Info();                               // ModelInfo: Schema, Entities, Types, ... (.Json for the raw reply)
Console.WriteLine($"schema {info.Schema}, {info.Entities} entities");

Console.WriteLine($"walls: {m.Count(types: ["IfcWall"])}");   // answered from the index

// elements: a lazy sequence of ElementRecord (Id, Guid, Type, Name, Storey, Props, ...)
foreach (var rec in m.Elements(types: ["IfcWall", "IfcSlab"], select: ["id", "name", "storey"]))
    Console.WriteLine($"{rec.Id} {rec.Name} {rec.Storey}");

// group by storey and count
foreach (var row in m.Group(by: ["storey"], types: ["IfcWall", "IfcSlab"]).Rows)
    Console.WriteLine($"{row.Keys[0]}: {row.Count} elements");

// errors are IfcException with a machine-readable code
try { m.Elements(where: ["bad filter"]); }
catch (IfcException e) { Console.WriteLine($"error: {e.Code}"); }
