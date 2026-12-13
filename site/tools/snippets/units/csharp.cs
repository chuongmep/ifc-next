string[] fields = ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"];
var unit = m.Units(fields).Fields; // {"Qto_WallBaseQuantities.Length": "mm"}: text has no unit
foreach (var w in m.Elements(types: ["IfcWall"], select: ["name", .. fields]))
{
    foreach (var f in fields)
    {
        Console.WriteLine($"{w.Name} {f} = {w[f]}");                                           // without unit
        Console.WriteLine($"{w.Name} {f} = {w[f]} {unit.GetValueOrDefault(f, "")}".TrimEnd()); // with unit
    }
}

Console.WriteLine($"length unit: {m.Units().Project["LENGTHUNIT"]}");
