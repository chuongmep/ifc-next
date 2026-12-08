// dotnet run --project bindings/dotnet/Smoke -- <fixture.ifc>   (IFCNEXT_LIB=<library>)
using System;
using System.Linq;
using Ifcnext;

static void Check(bool ok, string what) { if (!ok) throw new Exception("FAIL " + what); }

var file = args[0];
Check(Ifc.Version().GetProperty("abi").GetInt32() == 1, "version.abi");
int entities;
long[] ids;
using (var m = Model.Open(file))
{
    var info = m.Info();
    entities = info.GetProperty("entities").GetInt32();
    Check(info.GetProperty("schema").GetString() == "IFC4", "info.schema");
    Check(entities == m.Description.GetProperty("entities").GetInt32() && entities > 0, "info.entities");
    Check(m.Count(types: new[] { "IfcWall" }) == 1, "count IfcWall");
    var wall = m.Get(100)[0];
    Check(wall.GetProperty("type").GetString() == "IFCWALL" && wall.GetProperty("args")[2].GetString() == "Wall 'A'", "get 100");
    ids = m.Elements(types: new[] { "IfcWall", "IfcSlab" }, select: new[] { "id", "name" })
        .Select(r => r.GetProperty("id").GetInt64()).OrderBy(x => x).ToArray();
    Check(ids.SequenceEqual(new long[] { 100, 300 }), "elements");
    try { m.Elements(where: new[] { "bad" }); Check(false, "bad filter accepted"); }
    catch (IfcException e) { Check(e.Code == "bad_request", "error code " + e.Code); }
}
try { Model.Open(file + ".missing"); Check(false, "missing file opened"); }
catch (IfcException e) { Check(e.Code is "io" or "ifc", "open error " + e.Code); }
Console.WriteLine($"PASS dotnet: {entities} entities, elements=[{string.Join(",", ids)}]");
