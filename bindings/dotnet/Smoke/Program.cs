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
    var hard = m.Clash(new[] { new { kind = "hard" } });
    Check(hard.Units == "m" && hard.Models.SequenceEqual(new[] { "wall_opening" }) && hard.Elements == 2
          && hard.Tests.Count == 1 && hard.Tests[0].Count == 0, "clash hard");
}
{
    var r = Ifc.Clash(new[] { new { path = file, name = "a" }, new { path = file, name = "b" } }, new[] { new { kind = "duplicate" } });
    Check(r.Models.SequenceEqual(new[] { "a", "b" }) && r.Elements == 4 && r.Tests[0].Count == 2, "clash duplicate");
    var c = r.Tests[0].Clashes[0];
    Check(c.A.Model == "a" && c.B.Model == "b" && c.A.Guid == "0aS3BCk291UvhgP2a6eflL"
          && c.Key == "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" && c.Distance == 0, "clash first");
}
try { Model.Open(file + ".missing"); Check(false, "missing file opened"); }
catch (IfcException e) { Check(e.Code is "io" or "ifc", "open error " + e.Code); }
// edit round trip: create -> Editor (property, rename, delete, add wall) -> save -> reopen
{
    var dir = System.IO.Directory.CreateTempSubdirectory("ifcnext_smoke_").FullName;
    string src = System.IO.Path.Combine(dir, "src.ifc"), output = System.IO.Path.Combine(dir, "out.ifc");
    var r = Ifc.Create(src, new object[] {
        new { op = "storey", name = "L1" },
        new { op = "wall", name = "W1", start = new[] { 0, 0 }, end = new[] { 5, 0 }, thickness = 0.2, height = 3, openings = new[] { new { offset = 1, width = 0.9, height = 2.1 } } },
        new { op = "slab", name = "S1", rect = new[] { 0, 0, 5, 4 }, thickness = 0.2 } });
    long wallId = r.GetProperty("results")[1].GetProperty("id").GetInt64(), slab = r.GetProperty("results")[2].GetProperty("id").GetInt64();
    using (var e = Editor.Open(src))
    {
        e.SetProperty(slab, "Pset_SlabCommon", "IsExternal", true);
        e.SetAttribute(slab, "Name", "Floor");
        Check(e.Delete(wallId).GetProperty("deleted").GetArrayLength() == 3, "delete wall+opening+door");
        e.Wall([0, 4], [5, 4], 0.2, 3, new { storey = "L1", name = "W2" });
        e.Save(output);
    }
    using var em = Model.Open(output);
    Check(em.Count(new[] { "IfcDoor" }) == 0, "door deleted");
    var walls = em.Elements(new[] { "IfcWall" }, select: new[] { "name" }).Select(w => w.GetProperty("name").GetString()).ToArray();
    Check(walls.SequenceEqual(new[] { "W2" }), "walls");
    Check(em.Get(slab)[0].GetProperty("args")[2].GetString() == "Floor", "renamed");
    Check(em.Count(new[] { "IfcSlab" }, new[] { "Pset_SlabCommon.IsExternal=true" }) == 1, "property");
}
// open from bytes and from streams: plain and gzip
int ways;
{
    var data = System.IO.File.ReadAllBytes(file);
    var packedStream = new System.IO.MemoryStream();
    using (var gz = new System.IO.Compression.GZipStream(packedStream, System.IO.Compression.CompressionLevel.Fastest, leaveOpen: true)) gz.Write(data);
    var packed = packedStream.ToArray();
    var opened = new[] {
        Model.OpenBytes(data, "mem://model.ifc"),
        Model.OpenBytes(packed),
        Model.OpenStream(System.IO.File.OpenRead(file)),
        Model.OpenStream(new System.IO.MemoryStream(packed)),
        Model.OpenStreamAsync(new System.IO.MemoryStream(data)).GetAwaiter().GetResult(),
    };
    foreach (var s in opened)
        using (s)
        {
            Check(s.Count(new[] { "IfcWall" }) == 1, "stream count IfcWall");
            Check(s.Get(100)[0].GetProperty("args")[2].GetString() == "Wall 'A'", "stream get 100");
        }
    Check(opened[0].Description.GetProperty("path").GetString() == "mem://model.ifc", "name");
    try { Model.OpenBytes(packed.AsSpan(0, packed.Length / 2)); Check(false, "cut gzip opened"); }
    catch (IfcException e) { Check(e.Code == "ifc", "cut gzip code " + e.Code); }
    ways = opened.Length;
}
Console.WriteLine($"PASS dotnet: edit ok, bytes ok ({ways} ways), {entities} entities, elements=[{string.Join(",", ids)}]");
