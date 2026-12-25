var tests = new object[]
{
    new { name = "beam in wall", kind = "hard", a = new { types = new[] { "IfcBeam" } }, b = new { types = new[] { "IfcWall" } } },
    new { name = "rail near wall", kind = "clearance", tolerance = 0.05,
          a = new { types = new[] { "IfcMember" } }, b = new { types = new[] { "IfcWall" } } },
};
var report = m.Clash(tests);
foreach (var t in report.Tests)
{
    Console.WriteLine($"{t.Test.GetProperty("name").GetString()}: {t.Count} clashes");
    foreach (var c in t.Clashes)
        Console.WriteLine(FormattableString.Invariant($"  {c.A.Name} x {c.B.Name}, distance {c.Distance} m"));
}
