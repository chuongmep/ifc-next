using System;
using System.IO;
using System.Linq;
using System.Text;
using Ifcnext;
using Xunit;

// Conversion tests on crates/ifcnext-core/tests/data/wall_opening.ifc (or IFCNEXT_FIXTURE): seven
// objects, among them Wall 'A' (#100, FireRating REI60) with an opening, and a slab.
public sealed class ConvertTests : IDisposable
{
    static readonly string F = Environment.GetEnvironmentVariable("IFCNEXT_FIXTURE") ?? FindFixture();

    static string FindFixture()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d != null; d = d.Parent)
        {
            var f = Path.Combine(d.FullName, "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc");
            if (File.Exists(f)) return f;
        }
        throw new FileNotFoundException("wall_opening.ifc not found; set IFCNEXT_FIXTURE");
    }

    readonly Model m = Model.Open(F);
    readonly string dir = Directory.CreateTempSubdirectory("ifcnext-dotnet-convert-").FullName;
    public void Dispose()
    {
        m.Dispose();
        Directory.Delete(dir, true);
    }
    string Out(string name) => Path.Combine(dir, name);

    [Fact]
    public void FileFromTheExtension()
    {
        var r = m.Convert(Out("w.csv"));
        Assert.Equal("csv", r.Format);
        Assert.Equal("elements", r.Tables[0].Name);
        Assert.Equal(7, r.Tables[0].Rows);
        Assert.Single(r.Files);
        Assert.StartsWith("id,type,", File.ReadAllText(Out("w.csv")));
    }

    [Fact]
    public void Bytes()
    {
        var (data, report) = m.ConvertBytes("csv", new ConvertOptions { Types = new[] { "IfcWall" }, Select = new[] { "id", "name", "Pset_WallCommon.FireRating" } });
        Assert.Equal("id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", Encoding.UTF8.GetString(data));
        Assert.Empty(report.Files);
        Assert.Equal(data.Length, report.Bytes);
        var glb = m.ConvertBytes("glb");
        Assert.Equal("glTF", Encoding.ASCII.GetString(glb.Data, 0, 4));
        Assert.Equal(2, glb.Report.Geometry!.Products);
        Assert.Equal("bad_request", Assert.Throws<IfcException>(() => m.ConvertBytes("obj")).Code);
    }

    [Fact]
    public void StaticTablesAndOverwrite()
    {
        var r = Ifc.Convert(F, Out("w.sqlite"));
        Assert.Equal(new[] { "elements", "properties", "tree", "model" }, r.Tables.Select(t => t.Name).ToArray());
        Assert.Equal("SQLite format 3\0", Encoding.ASCII.GetString(File.ReadAllBytes(Out("w.sqlite")), 0, 16));
        Assert.Equal("exists", Assert.Throws<IfcException>(() => Ifc.Convert(F, Out("w.sqlite"))).Code);
        // an anonymous object with the JSON names works as well
        var again = Ifc.Convert(F, Out("w.sqlite"), new { overwrite = true, tables = new[] { "elements" }, wide = true });
        Assert.Single(again.Tables);
        Assert.True(again.Tables[0].Columns > 12);
    }

    [Fact]
    public void GeometryAndSchedule()
    {
        var r = m.Convert(Out("w.glb"), new ConvertOptions { Center = true, YUp = true });
        Assert.Equal(2, r.Geometry!.Products);
        Assert.Equal(0, r.Geometry.Failed);
        Assert.Equal("bad_request", Assert.Throws<IfcException>(() => m.Convert(Out("w.xer"))).Code);
        Assert.False(File.Exists(Out("w.xer")));
        var x = m.Convert(Out("w.xer"), new ConvertOptions { Activities = "elements" });
        Assert.Equal(new[] { "CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED" }, x.Tables.Select(t => t.Name).ToArray());
    }

    [Fact]
    public void Formats()
    {
        var names = Ifc.ConvertFormats().Select(f => f.Name).ToList();
        foreach (var n in new[] { "csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd" }) Assert.Contains(n, names);
        Assert.False(Ifc.ConvertFormats().Single(f => f.Name == "obj").InMemory);
    }
}
