using System;
using System.IO;
using System.Linq;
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
