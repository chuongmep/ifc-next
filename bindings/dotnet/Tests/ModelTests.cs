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
    public void StaticOps()
    {
        Assert.Equal(new[] { "version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics" }, Ifc.Version().StaticOps);
    }

    [Fact]
    public void Diagnostics()
    {
        var d = Ifc.Diagnostics();
        Assert.Equal(1, d.Abi);
        Assert.False(string.IsNullOrEmpty(d.Version));
        Assert.Equal(JsonValueKind.Array, d["recent"].ValueKind);
        Assert.NotNull(d.Recent);
        Assert.Equal("c-abi", d.Host);
        Assert.True(d.Threads >= 1);
        Assert.True(d.Target.PointerWidth >= 32);
        Assert.True(Ifc.Diagnostics(1).Recent.Count <= 1);
    }

    [Fact]
    public void SetLog()
    {
        var before = Ifc.SetLog();
        try
        {
            var c = Ifc.SetLog(level: "debug");
            Assert.Equal("debug", c.Level);
            Assert.Equal(before.File, c.File); // null: unchanged
            Assert.Equal(500, c.Capacity);
            Ifc.Version();
            var recs = Ifc.LogRecords(c.Seq);
            Assert.Contains(recs, r => r.Op == "version");
            Assert.All(recs, r => Assert.True(r.Seq > c.Seq));
            Assert.Null(Ifc.StopLogFile().File);
        }
        finally
        {
            Ifc.SetLog(before.Level, before.File, before.Stderr);
        }
        Assert.Equal(before.Level, Ifc.SetLog().Level);
    }

    [Fact]
    public void SetLogBadLevel()
    {
        var e = Assert.Throws<IfcException>(() => Ifc.SetLog(level: "loud"));
        Assert.Equal("bad_request", e.Code);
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
    public void StreamsCanBeEnumeratedMoreThanOnce()
    {
        // each enumeration opens its own native stream (it used to reuse a freed one: a hang)
        var all = m.Elements(select: new[] { "id" });
        int n = all.Count();
        Assert.True(n > 0);
        Assert.Equal(n, all.Count());
        var ids = new List<long>();
        foreach (var x in all) ids.Add(x.Id!.Value);
        Assert.Equal(n, ids.Count);
        Assert.Equal(ids, all.Select(x => x.Id!.Value).ToList());

        var raw = m.Stream("elements", new { select = new[] { "id" } });
        Assert.Equal(n, raw.Count());
        Assert.Equal(n, raw.Count());
        var entities = m.Entities("IfcWall");
        Assert.Single(entities);
        Assert.Single(entities);
    }

    [Fact]
    public void BreakThenEnumerateAgain()
    {
        var all = m.Elements();
        for (int i = 0; i < 100; i++)
        {
            foreach (var _ in all) break;
            Assert.NotNull(all.First());
        }
        // interleaved enumerations each have their own stream
        using var a = all.GetEnumerator();
        using var b = all.GetEnumerator();
        Assert.True(a.MoveNext());
        Assert.True(b.MoveNext());
        Assert.Equal(a.Current.GetRawText(), b.Current.GetRawText());
        Assert.Equal(all.Count(), m.Elements().Count());
    }

    [Fact]
    public void UnenumeratedStreamsAreReleased()
    {
        for (int i = 0; i < 200; i++) m.Elements();
        GC.Collect();
        GC.WaitForPendingFinalizers();
        Assert.Equal(1, m.Count(types: new[] { "IfcWall" }));
    }

    [Fact]
    public void EnumeratingAfterDisposeThrowsClosed()
    {
        using var m2 = Model.Open(Fixture.Path);
        var all = m2.Elements();
        Assert.True(all.Any()); // uses the stream opened by Elements()
        m2.Dispose();
        Assert.Equal("closed", Assert.Throws<IfcException>(() => all.Count()).Code);
    }

    [Fact]
    public void Tree()
    {
        var roots = m.Tree();
        var root = Assert.Single(roots);
        Assert.Equal(("IFCPROJECT", "Demo École"), (root.Type, root.Name));
        var storey = root.Children[0].Children[0].Children[0];
        Assert.Equal(("IFCBUILDINGSTOREY", "Level 1"), (storey.Type, storey.Name));
        Assert.Equal(new[] { (100L, "IFCWALL", "Wall 'A'"), (300L, "IFCSLAB", "Slab") },
            storey.Children.Select(c => (c.Id, c.Type, c.Name)).ToArray());
        Assert.Equal(22, storey.Children[0].Guid.Length);
        Assert.Empty(storey.Children[0].Children);
    }

    [Fact]
    public void Units()
    {
        var u = m.Units();
        Assert.False(string.IsNullOrEmpty(u.Project["LENGTHUNIT"]));
        Assert.Empty(u.Fields);
        Assert.Empty(m.Units(new[] { "Pset_NoSuch.Prop" }).Fields);
    }

    [Fact]
    public void DeepRepliesParse()
    {
        // 200 levels: past System.Text.Json's default MaxDepth of 64
        var deep = new string('[', 200) + new string(']', 200);
        var e = Native.Check(0, System.Text.Encoding.UTF8.GetBytes(deep));
        Assert.Equal(JsonValueKind.Array, e.ValueKind);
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
    public void Clash()
    {
        var r = m.Clash(new[] { new { kind = "hard" } });
        Assert.Equal("m", r.Units);
        Assert.Equal(["wall_opening"], r.Models);
        Assert.Equal(2, r.Elements);
        Assert.Equal(0, Assert.Single(r.Tests).Count);
    }

    [Fact]
    public void StaticClash()
    {
        var r = Ifc.Clash(new[] { new { path = Fixture.Path, name = "a" }, new { path = Fixture.Path, name = "b" } },
            new[] { new { kind = "duplicate" } });
        Assert.Equal(["a", "b"], r.Models);
        Assert.Equal(4, r.Elements);
        var t = Assert.Single(r.Tests);
        Assert.Equal(2, t.Count);
        Assert.Equal("duplicate", t.Test.GetProperty("kind").GetString());
        var c = t.Clashes[0];
        Assert.Equal("a", c.A.Model);
        Assert.Equal("b", c.B.Model);
        Assert.Equal("0aS3BCk291UvhgP2a6eflL", c.A.Guid);
        Assert.Equal("0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL", c.Key);
        Assert.Equal(0, c.Distance);
        Assert.Equal(3, c.Point.Length);
        Assert.Equal(2, c.Box.Length);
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
            var f = System.IO.Path.Combine(d.FullName, "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc");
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

    [Fact]
    public void AbortLeavesNoFile()
    {
        var file = Tmp("aborted.ifc");
        if (File.Exists(file)) File.Delete(file);
        var w = Writer.Create(file);
        w.Storey("L1");
        w.Abort();
        Assert.Equal("closed", Assert.Throws<IfcException>(() => w.Storey("L2")).Code);
        w.Dispose(); // no finish after Abort
        Assert.False(File.Exists(file));
    }

    [Fact]
    public void GarbageCollectedWriterIsNotFinished()
    {
        var file = Tmp("gc.ifc");
        if (File.Exists(file)) File.Delete(file);
        Leak(file);
        for (int i = 0; i < 3; i++) { GC.Collect(); GC.WaitForPendingFinalizers(); }
        Assert.False(File.Exists(file));
    }

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    static void Leak(string file) => Writer.Create(file).Storey("L1");

    // Regression: the handle was finalized (ifcnext_close) while ifcnext_call still ran on it
    // once the Model became unreachable mid-call -> AccessViolationException in Release builds.
    [Fact]
    public void UnreachableModelSurvivesGcDuringCall()
    {
        var file = Tmp("race.ifc");
        if (!File.Exists(file))
            using (var w = Writer.Create(file)) { w.Storey("L1"); for (int i = 0; i < 2000; i++) w.Wall([i, 0], [i, 1], 0.2, 3); }
        long expected = CountOnce(file);
        var stop = false;
        var t = new System.Threading.Thread(() => { while (!System.Threading.Volatile.Read(ref stop)) { GC.Collect(); GC.WaitForPendingFinalizers(); } }) { IsBackground = true };
        t.Start();
        try { for (int i = 0; i < 100; i++) Assert.Equal(expected, CountOnce(file)); }
        finally { System.Threading.Volatile.Write(ref stop, true); t.Join(); }
    }

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    static long CountOnce(string file) => Model.Open(file).Count(null, new[] { "name!=zzz" });
}

/// The typed API: replies with properties, options classes (what IntelliSense shows).
public class TypedApiTests
{
    static string Tmp(string name)
    {
        var d = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "ifcnext_dotnet_typed_" + Environment.ProcessId);
        Directory.CreateDirectory(d);
        return System.IO.Path.Combine(d, name);
    }

    [Fact]
    public void VersionIsTyped()
    {
        var v = Ifc.Version();
        Assert.Equal(1, v.Abi);
        Assert.Matches(@"^\d+\.\d+\.\d+", v.Version);
        Assert.Contains("wall", v.WriterOps);
        Assert.Contains("save", v.EditorOps);
        Assert.Contains("editor.open", v.Objects);
    }

    [Fact]
    public void WriteWithOptionsThenReadTyped()
    {
        var file = Tmp("typed.ifc");
        ElementResult south;
        using (var w = Writer.Create(file, new WriterOptions { Project = "Typed", Seed = 7 }, units: "mm"))
        {
            w.Storey("Level 1");
            south = w.Wall([0, 0], [6000, 0], 200, 3000, new WallOptions
            {
                Name = "South",
                External = true,
                LoadBearing = true,
                Openings =
                [
                    new() { Offset = 1000, Width = 900, Height = 2100, Name = "D1" },
                    new() { Offset = 3000, Width = 1500, Height = 1200, Sill = 900 },
                    new() { Offset = 5000, Width = 400, Height = 400, Sill = 2000, Kind = "opening" },
                ],
                Psets = new() { ["Pset_WallCommon"] = new() { ["FireRating"] = "REI60" } },
            });
            Assert.Equal(22, south.Guid!.Length);
            Assert.Equal(3, south.Openings.Count);
            Assert.NotNull(south.Openings[0].Fill);
            Assert.Null(south.Openings[2].Fill);
            var slab = w.Slab(200, new SlabOptions { Name = "Floor", Rect = [0, 0, 6000, 4000], Holes = [[[100, 100], [600, 100], [600, 600], [100, 600]]] });
            var roof = w.Slab(150, new SlabOptions { Class = "IfcRoof", Rect = [0, 0, 6000, 4000], Elevation = 3150 });
            w.Space(3000, new SpaceOptions { Name = "101", LongName = "Living", Rect = [0, 0, 6000, 4000] });
            w.Column([5800, 3800], 3000, new ColumnOptions { Diameter = 300 });
            w.Beam([0, 4000, 3000], [6000, 4000, 3000], 200, 400, new BeamOptions { Justify = "top", Name = "B1" });
            w.Box("IfcFurniture", [1000, 2000, 0], [3000, 3000, 800], new ElementFields { Name = "Sofa", Color = "#884422" });
            w.Element("IfcNoSuchClass", new ElementFields { Name = "Odd", Extrusions = [new { profile = new { type = "rectangle", x = 100, y = 100 }, depth = 100 }] });
            var s = w.Finish();
            Assert.Same(s, w.Summary);
            Assert.Equal(1, s.Storeys);
            Assert.Equal(3, s.Openings);
            Assert.Equal(9, s.Elements);   // wall, door, window, slab, roof, column, beam, sofa, proxy
            Assert.Equal(1, s.Spaces);
            Assert.Contains(s.Warnings, x => x.Contains("IfcNoSuchClass"));
        }

        using var m = Model.Open(file);
        var info = m.Info();
        Assert.Equal("IFC4", info.Schema);
        Assert.True(info.Entities > 0);
        Assert.Equal(1, info.Types["IFCROOF"]);
        Assert.Equal(info.Entities, info.Types.Values.Sum());

        var wall = m.Elements(["IfcWall"], select: ["id", "guid", "type", "name", "storey", "props", "Pset_WallCommon.FireRating"]).Single();
        Assert.Equal(south.Id, wall.Id);
        Assert.Equal(south.Guid, wall.Guid);
        Assert.Equal("IFCWALL", wall.Type);
        Assert.Equal("South", wall.Name);
        Assert.Equal("Level 1", wall.Storey);
        Assert.True(wall.Property("Pset_WallCommon", "IsExternal")!.Value.GetBoolean());
        Assert.True(wall.Props["Pset_WallCommon"]["LoadBearing"].GetBoolean());
        Assert.Equal("REI60", wall.Value("Pset_WallCommon.FireRating")!.Value.GetString());
        Assert.Null(wall.Property("Pset_WallCommon", "Missing"));
        Assert.Null(wall.Value("not selected"));
        Assert.Null(wall.Container);                      // not selected
        Assert.Equal("D1", m.Elements(["IfcDoor"], select: ["name"]).Single().Name);

        var entity = m.GetEntity(south.Id)!;
        Assert.Equal("IFCWALL", entity.Type);
        Assert.Equal(south.Guid, entity.Args[0].GetString());
        Assert.Null(m.GetEntity(99999999));
        Assert.All(m.Entities("IfcBuildingStorey"), e => Assert.Equal("IFCBUILDINGSTOREY", e.Type));

        var g = m.Group(["type"], types: ["IfcWall", "IfcSlab", "IfcRoof"], sum: ["Qto_WallBaseQuantities.Length"]);
        Assert.Equal(["type"], g.By);
        var walls = g.Rows.Single(r => r.Keys[0] == "IFCWALL");
        Assert.Equal(1, walls.Count);
        Assert.Equal(6000, walls.Sums[0], 6);
    }

    [Fact]
    public void EditorRepliesAreTyped()
    {
        string src = Tmp("edit_src.ifc"), output = Tmp("edit_out.ifc");
        if (File.Exists(output)) File.Delete(output);
        var created = Ifc.Create(src, new object[] {
            new { op = "storey", name = "L1" },
            new { op = "wall", name = "W1", start = new[] { 0, 0 }, end = new[] { 5, 0 }, thickness = 0.2, height = 3, openings = new[] { new { offset = 1, width = 0.9, height = 2.1 } } },
            new { op = "slab", name = "S1", rect = new[] { 0, 0, 5, 4 }, thickness = 0.2 } }, new { overwrite = true });
        Assert.Equal(src, created.Path);
        Assert.Equal(3, created.Summary.Elements);        // wall, door, slab
        long wall = created.Results[1].GetProperty("id").GetInt64(), slab = created.Results[2].GetProperty("id").GetInt64();

        using (var e = Editor.Open(src))
        {
            var a = e.SetAttribute(slab, "Name", "Floor");
            Assert.Equal(slab, a.Id);
            Assert.True(a.Set.ContainsKey("Name"));
            var p = e.SetProperty(slab, "Pset_SlabCommon", "IsExternal", true);
            Assert.Equal(slab, p.Element);
            Assert.True(p.SetId > 0);
            var q = e.SetQuantity(slab, "Qto_Custom", "Things", 7, "count");
            Assert.True(q.Created);
            Assert.True(q.SetId > 0);
            var d = e.Delete(wall);
            Assert.Equal(3, d.Deleted.Count);      // wall, opening, door
            Assert.Contains(wall, d.Deleted);
            Assert.Null(e.GetEntity(wall));
            Assert.Equal("IFCSLAB", e.GetEntity(slab)!.Type);
            var added = e.Wall([0, 4], [5, 4], 0.2, 3, new WallOptions { Storey = "L1", Name = "W2" });
            var st = e.Status();
            Assert.Equal(src, st.Path);
            Assert.Equal("IFC4", st.Schema);
            Assert.True(st.Added > 0 && st.Changed > 0 && st.Deleted > 0);
            Assert.True(st.NextId > added.Id);
            var saved = e.Save(output);
            Assert.Equal(output, saved.Path);
            Assert.True(saved.Bytes > 0);
            Assert.Equal(new FileInfo(output).Length, saved.Bytes);
        }

        var one = Ifc.Edit(output, new object[] { new { op = "set_attribute", id = slab, attribute = "Description", value = "x" } });
        Assert.Equal(1, one.Saved.Changed);
        Assert.Single(one.Results);
        using var m = Model.Open(output);
        Assert.Equal("Floor", m.Elements(["IfcSlab"], select: ["name"]).Single().Name);
    }

    [Fact]
    public void RepliesStillConvertToJson()
    {
        using var m = Model.Open(Fixture.Path);
        JsonElement raw = m.Info();                       // implicit conversion
        Assert.Equal(m.Info().Schema, raw.GetProperty("schema").GetString());
        Assert.Equal(m.Info()["entities"].GetInt64(), m.Info().Entities);
        foreach (JsonElement rec in m.Elements(limit: 1)) Assert.Equal(JsonValueKind.Object, rec.ValueKind);
        Assert.StartsWith("{", m.Info().ToString());
    }

    [Fact]
    public void ExtraFieldsPassThrough()
    {
        var file = Tmp("extra.ifc");
        using (var w = Writer.Create(file, units: "mm"))
        {
            w.Storey("L1");
            // a field without a property: sent by its JSON name
            w.Wall([0, 0], [3000, 0], 200, 3000, new WallOptions { Name = "X", Extra = new() { ["object_type"] = "Partition" } });
        }
        using var m = Model.Open(file);
        Assert.Equal(1, m.Count(["IfcWall"], ["name=X"]));
        var id = m.Elements(["IfcWall"], select: ["id"]).Single().Id!.Value;
        Assert.Equal("Partition", m.GetEntity(id)!.Args[4].GetString());
    }
}
