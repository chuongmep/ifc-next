// Tekla Structures → IFC through the ifcnext writer (Tekla Open API).
// Run as a Tekla "application" (exe started while a model is open) or call
// TeklaIfcExport.Run from a plug-in. Geometry: part solids (with cuts and
// fittings applied), each face's loops triangulated by ear clipping.
// Storeys from the first grid's Z levels. Model units are millimetres.

using System;
using System.Collections.Generic;
using System.Linq;
using IfcNext.Exporters;
using Tekla.Structures.Geometry3d;
using Tekla.Structures.Model;
using TSM = Tekla.Structures.Model;

namespace IfcNext.Tekla
{
    public static class TeklaIfcExport
    {
        static string ClassOf(TSM.Part p)
        {
            var name = (p.Name ?? "").ToUpperInvariant();
            if (p is ContourPlate) return name.Contains("SLAB") || name.Contains("FLOOR") ? "IfcSlab" : "IfcPlate";
            if (p is Beam b)
            {
                var d = new Vector(b.EndPoint - b.StartPoint);
                if (name.Contains("COLUMN") || Math.Abs(d.Z) > 0.9 * d.GetLength()) return "IfcColumn";
                if (name.Contains("FOOTING")) return "IfcFooting";
                return name.Contains("BRACE") ? "IfcMember" : "IfcBeam";
            }
            return "IfcMember";
        }

        public static string Run(Model model, IIfcOps w)
        {
            model.GetWorkPlaneHandler().SetCurrentTransformationPlane(new TransformationPlane()); // global coordinates
            // storeys from the first grid
            var storeys = new List<(string name, double z, long id)>();
            var grids = model.GetModelObjectSelector().GetAllObjectsWithType(ModelObject.ModelObjectEnum.GRID);
            if (grids.MoveNext() && grids.Current is Grid g)
            {
                var zs = (g.CoordinateZ ?? "").Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
                var labels = (g.LabelZ ?? "").Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
                double z = 0;
                for (int i = 0; i < zs.Length; i++)
                {
                    // Tekla grid coordinates are cumulative steps; "2*3000" repeats
                    var bits = zs[i].Split('*');
                    int rep = bits.Length == 2 ? int.Parse(bits[0]) : 1;
                    double step = double.Parse(bits[bits.Length - 1], System.Globalization.CultureInfo.InvariantCulture);
                    for (int r = 0; r < rep; r++)
                    {
                        z = (i == 0 && r == 0) ? step : z + step;
                        var name = storeys.Count < labels.Length ? labels[storeys.Count] : "Level " + storeys.Count;
                        storeys.Add((name, z, 0));
                    }
                }
            }
            if (storeys.Count == 0) storeys.Add(("Level 0", 0, 0));
            for (int i = 0; i < storeys.Count; i++)
                storeys[i] = (storeys[i].name, storeys[i].z, w.Id(w.Call("storey", Json.Obj("name", storeys[i].name, "elevation", storeys[i].z))));

            int count = 0, failed = 0;
            var parts = model.GetModelObjectSelector().GetAllObjectsWithType(new[] { typeof(Beam), typeof(PolyBeam), typeof(ContourPlate), typeof(LoftedPlate) });
            while (parts.MoveNext())
            {
                if (!(parts.Current is TSM.Part p)) continue;
                try
                {
                    var solid = p.GetSolid();
                    var pos = new List<double>();
                    var idx = new List<int>();
                    var faces = solid.GetFaceEnumerator();
                    while (faces.MoveNext())
                    {
                        var loops = new List<List<Point>>();
                        var le = faces.Current.GetLoopEnumerator();
                        while (le.MoveNext())
                        {
                            var ring = new List<Point>();
                            var ve = le.Current.GetVertexEnumerator();
                            while (ve.MoveNext()) ring.Add(new Point(ve.Current));
                            if (ring.Count >= 3) loops.Add(ring);
                        }
                        if (loops.Count == 0) continue;
                        int baseIndex = pos.Count / 3;
                        foreach (var pt in loops.SelectMany(l => l)) { pos.Add(pt.X); pos.Add(pt.Y); pos.Add(pt.Z); }
                        idx.AddRange(Triangulator.Triangulate(loops).Select(i => i + baseIndex));
                    }
                    if (idx.Count == 0) continue;
                    double minZ = Enumerable.Range(0, pos.Count / 3).Min(i => pos[3 * i + 2]);
                    var storey = storeys.LastOrDefault(s => s.z <= minZ + 1);
                    if (storey.name == null) storey = storeys[0];
                    var mat = p.Material?.MaterialString;
                    if (!string.IsNullOrEmpty(mat)) w.Call("material", Json.Obj("name", mat));
                    long item = w.Mesh(pos, idx);
                    double weight = 0, length = 0;
                    p.GetReportProperty("WEIGHT", ref weight);
                    p.GetReportProperty("LENGTH", ref length);
                    string assembly = "";
                    p.GetReportProperty("ASSEMBLY_POS", ref assembly);
                    w.Call("element", Json.Obj(
                        "class", ClassOf(p), "name", p.Name, "tag", assembly, "guid", p.Identifier.GUID.ToString(),
                        "storey", storey.id, "items", new[] { item }, "material", string.IsNullOrEmpty(mat) ? null : mat,
                        "object_type", p.Profile?.ProfileString,
                        "psets", Json.Obj("Tekla Common", Json.Obj("Profile", p.Profile?.ProfileString, "Class", p.Class, "Finish", p.Finish,
                                                                     "PartPrefix", p.PartNumber?.Prefix, "AssemblyPos", assembly)),
                        "quantities", Json.Obj("Qto_Tekla", Json.Obj("Weight", Json.Obj("type", "weight", "value", weight), "Length", Json.Obj("type", "length", "value", length)))));
                    count++;
                }
                catch (Exception) { failed++; }
            }
            return $"{count} parts exported, {failed} failed";
        }
    }

    public static class Program
    {
        [STAThread]
        public static int Main(string[] args)
        {
            var model = new Model();
            if (!model.GetConnectionStatus()) { Console.Error.WriteLine("Tekla Structures is not running with a model open"); return 2; }
            var path = args.Length > 0 ? args[0] : System.IO.Path.Combine(model.GetInfo().ModelPath, model.GetInfo().ModelName.Replace(".db1", "") + ".ifc");
            var here = System.IO.Path.GetDirectoryName(typeof(Program).Assembly.Location);
            IfcNextWriter.LoadFrom(System.IO.Path.Combine(here, "ifcnext.dll"));
            using (var w = IfcNextWriter.Create(path, "IFC4", "mm", model.GetProjectInfo().Name, Json.Obj("application", "Tekla Structures (ifcnext exporter)")))
            {
                Console.WriteLine(TeklaIfcExport.Run(model, w));
                Console.WriteLine(w.Call("finish", null));
            }
            Console.WriteLine("wrote " + path);
            return 0;
        }
    }
}
