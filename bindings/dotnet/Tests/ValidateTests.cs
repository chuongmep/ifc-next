using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using Ifcnext;
using Xunit;

// Validation tests on crates/ifcnext-core/tests/data/wall_opening.ifc (or IFCNEXT_FIXTURE): Wall 'A'
// (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
public sealed class ValidateTests : IDisposable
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

    static readonly object[] Rules =
    {
        @"IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'",
        new { id = "T", types = "IfcWall", check = "[Tag] is not null", message = "{[Name]} has no tag" },
    };

    readonly Model m = Model.Open(F);
    public void Dispose() => m.Dispose();

    [Fact]
    public void RulesPassAndFail()
    {
        var r = m.Validate(Rules);
        Assert.False(r.Ok);
        Assert.Equal("passed", r.Rules[0].Status);
        var t = r.Rules[1];
        Assert.Equal(("T", "failed", 1L), (t.Id, t.Status, t.Failed));
        var f = t.Failures[0];
        Assert.Equal((100L, "IFCWALL", "fail"), (f.Id, f.Type, f.Result));
        Assert.Equal("Wall 'A' has no tag", f.Message);
    }

    [Fact]
    public void TextRuleSetsAndOptions()
    {
        var r = m.Validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1");
        Assert.True(r.Ok);
        Assert.Equal(2, r.Rules.Count);
        r = m.Validate(new { name = "set", rules = Rules }, new ValidateOptions { MaxFailures = 0, Only = new[] { "T" } });
        Assert.Equal("set", r.Name);
        Assert.Single(r.Rules);
        Assert.Equal(1, r.Rules[0].Failed);
        Assert.Empty(r.Rules[0].Failures);
        var csv = m.Validate(Rules, new ValidateOptions { Format = "csv" });
        Assert.StartsWith("rule,severity,id,guid,type,name,result,message\n", csv.Text);
        Assert.True(m.Validate(new[] { new { types = "IfcWall", check = "false", severity = "warning" } }).Ok);
    }

    [Fact]
    public void Evaluate()
    {
        var v = m.Evaluate("upper([Name])", types: new[] { "IfcWall" });
        Assert.Equal("WALL 'A'", v[0].Value!.Value.GetString());
        Assert.Equal(100, v[0].Id);
        v = m.Evaluate("count(elements('IfcWall'))");
        Assert.Equal(0, v[0].Id);
        Assert.Equal(1, v[0].Value!.Value.GetInt64());
        Assert.Equal("1", v[0].Value!.Value.GetRawText());
        Assert.Contains("not a number", m.Evaluate("[Name] + 1", types: new[] { "IfcWall" })[0].Error);
    }

    [Fact]
    public void ErrorsAndCheckFormula()
    {
        Assert.Equal("bad_request", Assert.Throws<IfcException>(() => m.Validate(new[] { "IfcWall: [Name] ==" })).Code);
        var ok = Ifc.CheckFormula("[A] > 1");
        Assert.True(ok.Ok);
        Assert.Equal(new[] { "A" }, ok.Fields);
        var p = Ifc.CheckFormula("lenn(1)");
        Assert.False(p.Ok);
        Assert.Contains("did you mean \"len\"", p.Problem!.Message);
        Assert.Contains("regex_replace", Ifc.CheckFormula().Functions);
    }

    [Fact]
    public void WithoutKeepingTheModelOpen()
    {
        var r = Ifc.Validate(F, Rules);
        Assert.Equal(1, r.Rules[1].Failed);
    }
}
