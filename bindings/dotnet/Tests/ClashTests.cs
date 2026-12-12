using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Ifcnext;
using Xunit;

// Clash detection tests on crates/ifcnext-core/tests/data/clash.ifc (or IFCNEXT_CLASH_FIXTURE).
public sealed class ClashTests : IDisposable
{
    const string W = "1imbKJ$rbU8vnC6J$fTCGl";
    const string C = "0o_W5bz5zHfQHZwkLdRPL2";
    const string B = "01GrTtnQ5V0f7ZzvXeFVBS";
    const string R = "3lK0iS1APSpRN6RGjhSvyT";
    const double Eps = 1e-6;

    static readonly string F = Environment.GetEnvironmentVariable("IFCNEXT_CLASH_FIXTURE") ?? FindFixture();

    static string FindFixture()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d != null; d = d.Parent)
        {
            var f = Path.Combine(d.FullName, "crates", "ifcnext-core", "tests", "data", "clash.ifc");
            if (File.Exists(f)) return f;
        }
        throw new FileNotFoundException("clash.ifc not found; set IFCNEXT_CLASH_FIXTURE");
    }

    readonly Model m = Model.Open(F);
    public void Dispose() => m.Dispose();

    static void Near(double want, double got) =>
        Assert.True(Math.Abs(want - got) <= Eps, $"expected {want}, got {got}");

    static void NearVec(double[] want, double[] got)
    {
        Assert.Equal(want.Length, got.Length);
        for (int i = 0; i < want.Length; i++) Near(want[i], got[i]);
    }

    static void NearBox(double[] min, double[] max, double[][] box)
    {
        Assert.Equal(2, box.Length);
        NearVec(min, box[0]);
        NearVec(max, box[1]);
    }

    static HashSet<string?> Names(Clash c) => new() { c.A.Name, c.B.Name };

    static void BadRequest(Action act, string text)
    {
        var e = Assert.Throws<IfcException>(act);
        Assert.Equal("bad_request", e.Code);
        Assert.Contains(text, e.Message);
    }

    [Fact]
    public void ClashReportShape()
    {
        var r = m.Clash(new[] { new { kind = "hard" } });
        Assert.Equal("m", r.Units);
        Assert.Equal(new[] { "clash" }, r.Models);
        Assert.Equal(5, r.Elements);
        Assert.Equal(60, r.Triangles);
        Assert.Empty(r.Errors);
        Assert.True(r.MeshMs >= 0);
        var t = Assert.Single(r.Tests);
        var test = t.Test;
        Assert.Equal("hard", test.GetProperty("kind").GetString());
        Assert.Equal("hard", test.GetProperty("name").GetString());
        Near(0.001, test.GetProperty("tolerance").GetDouble());
        Assert.Equal(10000, test.GetProperty("limit").GetInt64());
        Assert.True(!test.TryGetProperty("b", out var b) || b.ValueKind == JsonValueKind.Null);
        Assert.True(test.GetProperty("ignore").GetProperty("related").GetBoolean());
        Assert.False(test.GetProperty("ignore").GetProperty("same_model").GetBoolean());
        Assert.Equal(3, t.Count);
        Assert.Equal(3, t.Listed);
        Assert.Equal(3, t.Candidates);
        Assert.Equal(3, t.Checked);
        Assert.True(t.Ms >= 0);
    }

    [Fact]
    public void ClashHardDetails()
    {
        var cs = m.Clash(new[] { new { kind = "hard" } }).Tests[0].Clashes;
        Assert.Equal(3, cs.Count);

        Assert.Equal("Wall A", cs[0].A.Name);
        Assert.Equal("Wall A copy", cs[0].B.Name);
        Near(-0.2, cs[0].Distance);
        NearVec(new[] { 2, 0.1, 1.5 }, cs[0].Point);
        NearBox(new double[] { 0, 0, 0 }, new[] { 4, 0.2, 3 }, cs[0].Box);
        Assert.Equal($"{C}|{W}", cs[0].Key);

        var a = cs[1].A;
        Assert.Equal("clash", a.Model);
        Assert.Equal(36L, a.Id);
        Assert.Equal(W, a.Guid);
        Assert.Equal("IFCWALL", a.Type);
        Assert.Equal("Wall A", a.Name);
        Assert.Equal("Level 1", a.Storey);
        var bb = cs[1].B;
        Assert.Equal("clash", bb.Model);
        Assert.Equal(52L, bb.Id);
        Assert.Equal(B, bb.Guid);
        Assert.Equal("IFCBEAM", bb.Type);
        Assert.Equal("Beam 1", bb.Name);
        Assert.Equal("Level 1", bb.Storey);
        Near(-0.2, cs[1].Distance);
        NearVec(new[] { 1.15, 0.1, 2.15 }, cs[1].Point);
        NearBox(new double[] { 1, 0, 2 }, new[] { 1.3, 0.2, 2.3 }, cs[1].Box);
        Assert.Equal($"{B}|{W}", cs[1].Key);

        Assert.Equal("Wall A copy", cs[2].A.Name);
        Assert.Equal("Beam 1", cs[2].B.Name);
        Near(-0.2, cs[2].Distance);
        Assert.Equal($"{B}|{C}", cs[2].Key);

        Assert.All(cs, c => Assert.True(c.A.Id != 68 && c.B.Id != 68));
    }

    [Fact]
    public void ClashClearance()
    {
        var t = m.Clash(new[] { new { kind = "clearance", tolerance = 0.05 } }).Tests[0];
        Assert.Equal(5, t.Count);
        var rails = t.Clashes.Where(c => c.A.Name == "Rail 1" || c.B.Name == "Rail 1").ToList();
        Assert.Equal(2, rails.Count);
        Assert.Equal(new[] { "Wall A", "Wall A copy" },
            rails.Select(c => c.A.Name == "Rail 1" ? c.B.Name : c.A.Name).OrderBy(n => n, StringComparer.Ordinal));
        foreach (var c in rails)
        {
            Near(0.03, c.Distance);
            Near(0.215, c.Point[1]);
            Near(0.2, c.Box[0][1]);
            Near(0.23, c.Box[1][1]);
        }

        var sa = new { types = new[] { "IfcMember" } };
        var sb = new { types = new[] { "IfcWall" } };
        Assert.Equal(0, m.Clash(new[] { new { kind = "clearance", tolerance = 0.02, a = sa, b = sb } }).Tests[0].Count);
        var r = m.Clash(new[] { new { kind = "clearance", tolerance = 0.05, a = sa, b = sb } });
        Assert.Equal(3, r.Elements);
        Assert.Equal(2, r.Tests[0].Count);
        var c0 = r.Tests[0].Clashes[0];
        Assert.Equal("Wall A", c0.A.Name);
        Assert.Equal("Rail 1", c0.B.Name);
        Assert.Equal($"{W}|{R}", c0.Key);
    }

    [Fact]
    public void ClashDuplicate()
    {
        var t = m.Clash(new[] { new { kind = "duplicate" } }).Tests[0];
        Assert.Equal(1, t.Count);
        Assert.Equal(3, t.Candidates);
        Assert.Equal(3, t.Checked);
        var c = Assert.Single(t.Clashes);
        Assert.Equal(new HashSet<string?> { "Wall A", "Wall A copy" }, Names(c));
        Near(0, c.Distance);
    }

    [Fact]
    public void ClashSelectionsByType()
    {
        var r = m.Clash(new[] { new { kind = "hard", name = "beam x wall",
            a = new { types = new[] { "IfcBeam" } }, b = new { types = new[] { "IfcWall" } } } });
        Assert.Equal(3, r.Elements);
        var t = r.Tests[0];
        Assert.Equal(2, t.Count);
        Assert.Equal("beam x wall", t.Test.GetProperty("name").GetString());
        Assert.Equal(new HashSet<string?> { "Wall A", "Beam 1" }, Names(t.Clashes[0]));
        Assert.Equal(new HashSet<string?> { "Wall A copy", "Beam 1" }, Names(t.Clashes[1]));
        Assert.Equal(2, m.Clash(new[] { new { kind = "hard",
            a = new { types = new[] { "ifcbe*" } }, b = new { types = new[] { "IfcWall" } } } }).Tests[0].Count);
    }

    [Fact]
    public void ClashSelectionsByWhere()
    {
        Assert.Equal(2, m.Clash(new[] { new { kind = "hard",
            a = new { where = new[] { "name=Beam 1" } }, b = new { types = new[] { "IfcWall" } } } }).Tests[0].Count);
        var r = m.Clash(new[] { new { kind = "hard", a = new { where = new[] { "name=Beam 1" } } } });
        Assert.Equal(1, r.Elements);
        Assert.Equal(0, r.Tests[0].Count);
    }

    [Fact]
    public void ClashLimit()
    {
        var t = m.Clash(new[] { new { kind = "hard", limit = 1 } }).Tests[0];
        Assert.Equal(3, t.Count);
        Assert.Equal(1, t.Listed);
        Assert.Single(t.Clashes);
    }

    [Fact]
    public void ClashIgnoreSame()
    {
        var t = m.Clash(new[] { new { kind = "hard", ignore = new { same = new[] { "type" } } } }).Tests[0];
        Assert.Equal(2, t.Count);
        Assert.Equal(3, t.Candidates);
        Assert.Equal(2, t.Checked);
        Assert.All(t.Clashes, c => Assert.False(Names(c).SetEquals(new[] { "Wall A", "Wall A copy" })));
    }

    [Fact]
    public void ClashSeveralTestsInOrder()
    {
        var r = m.Clash(new[] { new { kind = "hard", name = "first" }, new { kind = "duplicate", name = "second" } });
        Assert.Equal(2, r.Tests.Count);
        Assert.Equal("first", r.Tests[0].Test.GetProperty("name").GetString());
        Assert.Equal(3, r.Tests[0].Count);
        Assert.Equal("second", r.Tests[1].Test.GetProperty("name").GetString());
        Assert.Equal(1, r.Tests[1].Count);
    }

    [Fact]
    public void ClashModelName()
    {
        var r = m.Clash(new[] { new { kind = "hard" } }, "site");
        Assert.Equal(new[] { "site" }, r.Models);
        Assert.NotEmpty(r.Tests[0].Clashes);
        Assert.All(r.Tests[0].Clashes, c => { Assert.Equal("site", c.A.Model); Assert.Equal("site", c.B.Model); });
    }

    [Fact]
    public void ClashStaticTwoModels()
    {
        var r = Ifc.Clash(new[] { new { path = F, name = "arch" }, new { path = F, name = "mep" } },
            new[] { new { kind = "hard",
                a = new { models = new[] { "arch" }, types = new[] { "IfcWall" } },
                b = new { models = new[] { "mep" }, types = new[] { "IfcBeam" } } } });
        Assert.Equal(new[] { "arch", "mep" }, r.Models);
        Assert.Equal(3, r.Elements);
        Assert.Equal(2, r.Tests[0].Count);
        var c = r.Tests[0].Clashes[0];
        Assert.Equal("arch", c.A.Model);
        Assert.Equal(36L, c.A.Id);
        Assert.Equal("Wall A", c.A.Name);
        Assert.Equal("mep", c.B.Model);
        Assert.Equal(52L, c.B.Id);
        Assert.Equal("Beam 1", c.B.Name);
        Near(-0.2, c.Distance);
        Assert.Equal($"{B}|{W}", c.Key);
    }

    [Fact]
    public void ClashStaticPlainPath()
    {
        var r = Ifc.Clash(new[] { F }, new[] { new { kind = "duplicate" } });
        Assert.Equal(new[] { "clash" }, r.Models);
        Assert.Equal(1, r.Tests[0].Count);
    }

    [Fact]
    public void ClashErrors()
    {
        BadRequest(() => m.Clash(new[] { new { kind = "nope" } }), "unknown kind \"nope\"");
        BadRequest(() => m.Clash(Array.Empty<object>()), "no tests given");
        BadRequest(() => m.Clash(new[] { new { kind = "clearance", tolerance = -1.0 } }), "tolerance");
        BadRequest(() => m.Clash(new[] { new { kind = "hard", a = new { where = new[] { "bad filter" } } } }), "bad filter");
        BadRequest(() => Ifc.Clash(new[] { new { path = F }, new { path = F } }, new[] { new { kind = "hard" } }),
            "two models are named");
        BadRequest(() => Ifc.Clash(Array.Empty<string>(), new[] { new { kind = "hard" } }), "models");
        var e = Assert.Throws<IfcException>(() => Ifc.Clash(new[] { F + ".missing" }, new[] { new { kind = "hard" } }));
        Assert.NotEqual("bad_request", e.Code);
        Assert.Equal(1, m.Clash(new[] { new { kind = "duplicate" } }).Tests[0].Count);
    }

    [Fact]
    public void ClashTypedViews()
    {
        var r = m.Clash(new[] { new { kind = "hard" } });
        Assert.Equal(JsonValueKind.Number, r["elements"].ValueKind);
        Assert.Equal(r["elements"].GetInt64(), r.Elements);
        foreach (var c in r.Tests[0].Clashes)
        {
            Assert.Equal(3, c.Point.Length);
            Assert.Equal(2, c.Box.Length);
            Assert.All(c.Box, p => Assert.Equal(3, p.Length));
            Assert.Equal(c["distance"].GetDouble(), c.Distance);
            Assert.Equal(c["a"].GetProperty("id").GetInt64(), c.A.Id);
            Assert.False(string.IsNullOrEmpty(c.A.Guid));
            Assert.False(string.IsNullOrEmpty(c.B.Type));
            var sorted = new[] { c.A.Guid!, c.B.Guid! }.OrderBy(g => g, StringComparer.Ordinal);
            Assert.Equal(string.Join("|", sorted), c.Key);
        }
    }
}
