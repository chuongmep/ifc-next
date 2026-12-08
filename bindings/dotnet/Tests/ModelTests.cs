using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Ifcnext;
using Xunit;

public class StatelessTests
{
    [Fact]
    public void Version()
    {
        var v = Ifc.Version();
        Assert.Equal(1, v.GetProperty("abi").GetInt32());
        Assert.Matches(@"^\d+\.\d+\.\d+", v.GetProperty("version").GetString());
    }

    [Fact]
    public void UnknownOperation()
    {
        var e = Assert.Throws<IfcException>(() => Ifc.Call("no_such_op"));
        Assert.Equal("unknown_op", e.Code);
    }

    [Fact]
    public void MissingFile()
    {
        var e = Assert.Throws<IfcException>(() => Model.Open(Fixture.Path + ".missing"));
        Assert.Contains(e.Code, new[] { "io", "ifc" });
    }
}

public class ModelTests : IDisposable
{
    readonly Model m = Model.Open(Fixture.Path);
    public void Dispose() => m.Dispose();

    [Fact]
    public void Info()
    {
        var info = m.Info();
        Assert.Equal("IFC4", info.GetProperty("schema").GetString());
        Assert.Equal(69, info.GetProperty("entities").GetInt32());
    }

    [Fact]
    public void CountExactCaseInsensitive()
    {
        Assert.Equal(1, m.Count(types: new[] { "IfcWall" }));
        Assert.Equal(2, m.Count(types: new[] { "ifcwall", "IfcSlab" }));
        Assert.Equal(0, m.Count(types: new[] { "IfcElement" }));
    }

    [Fact]
    public void GetMissingIsNull()
    {
        var r = m.Get(100, 999999);
        Assert.Equal("IFCWALL", r[0].GetProperty("type").GetString());
        Assert.Equal(System.Text.Json.JsonValueKind.Null, r[1].ValueKind);
    }

    [Fact]
    public void ElementsSelect()
    {
        var recs = m.Elements(types: new[] { "IfcWall", "IfcSlab" }, select: new[] { "id", "name" }).ToList();
        Assert.Equal(new long[] { 100, 300 }, recs.Select(r => r.GetProperty("id").GetInt64()).OrderBy(x => x));
        Assert.All(recs, r => Assert.Equal(2, r.EnumerateObject().Count()));
    }

    [Fact]
    public void ElementsLimit() => Assert.Single(m.Elements(limit: 1));

    [Fact]
    public void BadFilterThrowsEagerly()
    {
        var e = Assert.Throws<IfcException>(() => m.Elements(where: new[] { "bad" }));
        Assert.Equal("bad_request", e.Code);
    }

    [Fact]
    public void EarlyExitReleasesStreams()
    {
        for (int i = 0; i < 200; i++) foreach (var _ in m.Elements()) break;
        Assert.Equal(1, m.Count(types: new[] { "IfcWall" }));
    }

    [Fact]
    public void GenericGroup()
    {
        var rows = m.Call("group", new { by = new[] { "type" } }).GetProperty("rows").EnumerateArray()
            .ToDictionary(r => r.GetProperty("keys")[0].GetString()!, r => r.GetProperty("count").GetInt32());
        Assert.Equal(1, rows["IFCWALL"]);
        Assert.Equal(1, rows["IFCSLAB"]);
    }

    [Fact]
    public void ClosedModel()
    {
        m.Dispose();
        var e = Assert.Throws<IfcException>(() => m.Info());
        Assert.Equal("closed", e.Code);
    }
}

static class Fixture
{
    // IFCNEXT_FIXTURE, else the repository's sample model found from the test assembly upwards
    public static string Path => Environment.GetEnvironmentVariable("IFCNEXT_FIXTURE") ?? Find();

    static string Find()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d != null; d = d.Parent)
        {
            var f = System.IO.Path.Combine(d.FullName, "crates", "ifcnext", "tests", "data", "wall_opening.ifc");
            if (File.Exists(f)) return f;
        }
        throw new FileNotFoundException("wall_opening.ifc not found; set IFCNEXT_FIXTURE");
    }
}

public class WriterTests
{
    static string Tmp(string name)
    {
        var d = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "ifcnext_dotnet_" + Environment.ProcessId);
        Directory.CreateDirectory(d);
        return System.IO.Path.Combine(d, name);
    }

    [Fact]
    public void Apartment()
    {
        var file = Tmp("flat.ifc");
        using (var w = Writer.Create(file, units: "mm", options: new { project = "Flat", seed = "t" }))
        {
            Assert.Equal("writer", w.Description.GetProperty("kind").GetString());
            w.Storey("Level 1");
            w.Material("Brick", "#EDE6DA");
            var south = w.Wall([0, 0], [6000, 0], 200, 3000, new
            {
                external = true,
                material = "Brick",
                openings = new object[] { new { offset = 1000, width = 900, height = 2100, name = "D1" }, new { offset = 3000, width = 1500, height = 1200, sill = 900 } },
            });
            Assert.Equal(2, south.GetProperty("openings").GetArrayLength());
            Assert.Equal(22, south.GetProperty("openings")[0].GetProperty("fill").GetProperty("guid").GetString()!.Length);
            w.Slab(200, new { rect = new[] { 0, 0, 6000, 4000 } });
            w.Space(3000, new { rect = new[] { 0, 0, 6000, 4000 }, name = "101", long_name = "Living" });
            w.Column([5800, 3800], 3000, new { width = 300 });
            w.Beam([0, 4000, 3000], [6000, 4000, 3000], 200, 400, new { justify = "top" });
            w.Box("IfcFurniture", [1000, 2000, 0], [3000, 3000, 800], new { name = "Sofa" });
            var s = w.Finish();
            Assert.Equal(2, s.GetProperty("openings").GetInt32());
            Assert.Equal(7, s.GetProperty("elements").GetInt32());
        }
        using var m = Model.Open(file);
        Assert.Equal(2, m.Count(new[] { "IfcDoor", "IfcWindow" }));
        var rec = m.Elements(new[] { "IfcWall" }, select: new[] { "Qto_WallBaseQuantities.NetSideArea" }).First();
        Assert.Equal(18 - 0.9 * 2.1 - 1.5 * 1.2, rec.GetProperty("Qto_WallBaseQuantities.NetSideArea").GetDouble(), 6);
    }

    [Fact]
    public void CreateInOneCall()
    {
        var file = Tmp("one.ifc");
        var r = Ifc.Create(file, new object[] { new { op = "storey", name = "L1" }, new { op = "slab", rect = new[] { 0, 0, 4, 3 }, thickness = 0.2 } });
        Assert.Equal(1, r.GetProperty("summary").GetProperty("elements").GetInt32());
        var e = Assert.Throws<IfcException>(() => Ifc.Create(Tmp("bad.ifc"), new object[] { new { op = "wall", start = new[] { 0, 0 } } }));
        Assert.Contains("ops[0] (wall)", e.Detail);
        Assert.False(File.Exists(Tmp("bad.ifc")));
    }

    [Fact]
    public void EditRoundTrip()
    {
        string src = Tmp("src.ifc"), output = Tmp("edited.ifc");
        if (File.Exists(output)) File.Delete(output);
        var r = Ifc.Create(src, new object[] {
            new { op = "storey", name = "L1" },
            new { op = "wall", name = "W1", start = new[] { 0, 0 }, end = new[] { 5, 0 }, thickness = 0.2, height = 3, openings = new[] { new { offset = 1, width = 0.9, height = 2.1 } } },
            new { op = "slab", name = "S1", rect = new[] { 0, 0, 5, 4 }, thickness = 0.2 } }, new { overwrite = true });
        long wall = r.GetProperty("results")[1].GetProperty("id").GetInt64(), slab = r.GetProperty("results")[2].GetProperty("id").GetInt64();
        long w2;
        using (var e = Editor.Open(src))
        {
            Assert.Equal("editor", e.Description.GetProperty("kind").GetString());
            e.SetAttributes(slab, new Dictionary<string, object?> { ["Name"] = "Floor", ["Tag"] = "S-01" });
            e.SetProperty(slab, "Pset_SlabCommon", "IsExternal", true);
            e.SetQuantity(slab, "Qto_Custom", "Things", 7, "count");
            Assert.Equal(3, e.Delete(wall).GetProperty("deleted").GetArrayLength());
            w2 = e.Wall([0, 4], [5, 4], 0.2, 3, new { storey = "L1", name = "W2" }).GetProperty("id").GetInt64();
            Assert.Equal(JsonValueKind.Null, e.Get(wall)[0].ValueKind);
            Assert.Equal("not_found", Assert.Throws<IfcException>(() => e.Delete(wall)).Code);
            e.Save(output);
            Assert.Equal("exists", Assert.Throws<IfcException>(() => e.Save(output)).Code);
        }
        using (var m = Model.Open(output))
        {
            Assert.Equal(0, m.Count(new[] { "IfcDoor", "IfcOpeningElement" }));
            Assert.Equal(1, m.Count(new[] { "IfcSlab" }, new[] { "Pset_SlabCommon.IsExternal=true", "name=Floor" }));
            Assert.Equal("IFCWALL", m.Get(w2)[0].GetProperty("type").GetString());
        }
        var one = Ifc.Edit(output, new object[] { new { op = "set_attribute", id = slab, attribute = "Description", value = "x" } });
        Assert.Equal(1, one.GetProperty("saved").GetProperty("changed").GetInt32());
        var err = Assert.Throws<IfcException>(() => Ifc.Edit(output, new object[] { new { op = "delete_element", id = 999999 } }));
        Assert.Contains("ops[0] (delete_element)", err.Detail);
    }

    [Fact]
    public void DisposeCompletesTheFile()
    {
        var file = Tmp("e.ifc");
        var w = Writer.Create(file);
        var e = Assert.Throws<IfcException>(() => w.Wall([0, 0], [0, 0], 0.2, 3));
        Assert.Equal("bad_request", e.Code);
        w.Dispose();
        w.Dispose();
        using var m = Model.Open(file);
        Assert.True(m.Info().GetProperty("entities").GetInt64() > 0);
    }
}
