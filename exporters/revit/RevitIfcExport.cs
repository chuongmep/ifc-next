// Revit → IFC through the ifcnext writer. Geometry comes from the Revit API
// (element.get_Geometry, faces triangulated by Revit), so the result does not
// depend on Revit's own IFC exporter. Written for Revit 2024+ (ForgeTypeId
// parameter groups and specs); ElementIds are read through ToString() so the
// code also compiles against the 64-bit ElementId of 2024+.
//
// Output: storeys from levels (ProjectElevation), elements in world
// coordinates, one geometry item per Revit material, types with type
// parameters, materials with colours, parameters as property sets grouped by
// Revit parameter group, base quantities, GlobalIds from
// ExportUtils.GetExportId (the same ids Revit's IFC exporter uses) unless the
// element carries an IfcGUID parameter.

using System;
using System.Collections.Generic;
using System.Linq;
using Autodesk.Revit.DB;
using Autodesk.Revit.DB.Architecture;
using IfcNext.Exporters;

namespace IfcNext.Revit
{
    public class ExportSettings
    {
        public string Schema = "IFC4";
        /// <summary>IFC length unit: mm, m, ft, ...</summary>
        public string Units = "mm";
        public bool Properties = true;
        public bool TypeProperties = true;
        public bool Rooms = true;
        /// <summary>Only elements visible in this view (null: whole model).</summary>
        public View View;
        /// <summary>Only these elements (null: all).</summary>
        public ICollection<ElementId> Only;
        public ViewDetailLevel DetailLevel = ViewDetailLevel.Fine;
    }

    public class ExportReport
    {
        public int Elements, Skipped, Failed, Triangles, Types, Materials, Storeys;
        public List<string> Errors = new List<string>();
        public override string ToString() =>
            $"{Elements} elements, {Triangles} triangles, {Types} types, {Materials} materials, {Storeys} storeys, {Skipped} without geometry, {Failed} failed";
    }

    /// <summary>One single-material triangle mesh in world feet.</summary>
    public class MeshPart
    {
        public ElementId Material = ElementId.InvalidElementId;
        public List<double> Positions = new List<double>();
        public List<int> Indices = new List<int>();
        readonly Dictionary<(long, long, long), int> _weld = new Dictionary<(long, long, long), int>();

        public int Vertex(XYZ p)
        {
            // weld on a 1/1000 mm grid so faces share vertices (closed shells)
            const double q = 304.8 * 1000.0;
            var key = ((long)Math.Round(p.X * q), (long)Math.Round(p.Y * q), (long)Math.Round(p.Z * q));
            if (_weld.TryGetValue(key, out int i)) return i;
            i = Positions.Count / 3;
            Positions.Add(p.X); Positions.Add(p.Y); Positions.Add(p.Z);
            _weld[key] = i;
            return i;
        }

        public void Triangle(int a, int b, int c)
        {
            if (a == b || b == c || a == c) return;
            Indices.Add(a); Indices.Add(b); Indices.Add(c);
        }
    }

    public static class RevitGeometry
    {
        public static long IdValue(ElementId id) => long.Parse(id.ToString());

        /// <summary>Triangulated geometry of an element in world coordinates (feet), split by material.</summary>
        public static List<MeshPart> Extract(Element e, Options opt)
        {
            var parts = new Dictionary<long, MeshPart>();
            var ge = e.get_Geometry(opt);
            if (ge != null) Walk(ge, Transform.Identity, parts, e.Document, 0);
            return parts.Values.Where(p => p.Indices.Count > 0).ToList();
        }

        static MeshPart Part(Dictionary<long, MeshPart> parts, ElementId mat)
        {
            long k = IdValue(mat);
            if (!parts.TryGetValue(k, out var p)) parts[k] = p = new MeshPart { Material = mat };
            return p;
        }

        static bool Hidden(GeometryObject g, Document doc)
        {
            if (g.Visibility != Visibility.Visible) return true;
            if (doc.GetElement(g.GraphicsStyleId) is GraphicsStyle gs && gs.GraphicsStyleCategory != null)
            {
                var n = gs.GraphicsStyleCategory.Name ?? "";
                if (n.IndexOf("Light Source", StringComparison.OrdinalIgnoreCase) >= 0) return true;
            }
            return false;
        }

        static void Walk(GeometryElement ge, Transform tf, Dictionary<long, MeshPart> parts, Document doc, int depth)
        {
            if (depth > 16) return;
            foreach (GeometryObject g in ge)
            {
                if (Hidden(g, doc)) continue;
                switch (g)
                {
                    case Solid s when s.Faces.Size > 0:
                        foreach (Face f in s.Faces)
                        {
                            Mesh m;
                            try { m = f.Triangulate(); } catch { continue; }
                            if (m != null) AddMesh(Part(parts, f.MaterialElementId), m, tf);
                        }
                        break;
                    case Mesh m:
                        AddMesh(Part(parts, m.MaterialElementId), m, tf);
                        break;
                    case GeometryInstance gi:
                        // symbol geometry + the instance transform (shared symbol geometry is not world-placed)
                        var sym = gi.GetSymbolGeometry();
                        if (sym != null) Walk(sym, tf.Multiply(gi.Transform), parts, doc, depth + 1);
                        break;
                    case GeometryElement sub:
                        Walk(sub, tf, parts, doc, depth + 1);
                        break;
                }
            }
        }

        static void AddMesh(MeshPart p, Mesh m, Transform tf)
        {
            var map = new int[m.Vertices.Count];
            for (int i = 0; i < map.Length; i++) map[i] = p.Vertex(tf.OfPoint(m.Vertices[i]));
            // a mirrored family instance would come out with its faces inside out
            bool mirrored = tf.HasReflection;
            for (int ti = 0; ti < m.NumTriangles; ti++)
            {
                var tri = m.get_Triangle(ti);
                int a = map[tri.get_Index(0)], b = map[tri.get_Index(1)], c = map[tri.get_Index(2)];
                if (mirrored) p.Triangle(a, c, b); else p.Triangle(a, b, c);
            }
        }
    }

    public static class RevitIfcExport
    {
        static readonly Dictionary<BuiltInCategory, (string cls, string pt)> Classes = new Dictionary<BuiltInCategory, (string, string)>
        {
            [BuiltInCategory.OST_Walls] = ("IfcWall", null),
            [BuiltInCategory.OST_Floors] = ("IfcSlab", "FLOOR"),
            [BuiltInCategory.OST_Roofs] = ("IfcRoof", null),
            [BuiltInCategory.OST_Ceilings] = ("IfcCovering", "CEILING"),
            [BuiltInCategory.OST_Doors] = ("IfcDoor", "DOOR"),
            [BuiltInCategory.OST_Windows] = ("IfcWindow", "WINDOW"),
            [BuiltInCategory.OST_Columns] = ("IfcColumn", "COLUMN"),
            [BuiltInCategory.OST_StructuralColumns] = ("IfcColumn", "COLUMN"),
            [BuiltInCategory.OST_StructuralFraming] = ("IfcBeam", "BEAM"),
            [BuiltInCategory.OST_StructuralFoundation] = ("IfcFooting", null),
            [BuiltInCategory.OST_Stairs] = ("IfcStair", null),
            [BuiltInCategory.OST_StairsRailing] = ("IfcRailing", null),
            [BuiltInCategory.OST_Railings] = ("IfcRailing", null),
            [BuiltInCategory.OST_Ramps] = ("IfcRamp", null),
            [BuiltInCategory.OST_CurtainWallPanels] = ("IfcPlate", "CURTAIN_PANEL"),
            [BuiltInCategory.OST_CurtainWallMullions] = ("IfcMember", "MULLION"),
            [BuiltInCategory.OST_Furniture] = ("IfcFurniture", null),
            [BuiltInCategory.OST_FurnitureSystems] = ("IfcFurniture", null),
            [BuiltInCategory.OST_Casework] = ("IfcFurniture", null),
            [BuiltInCategory.OST_PlumbingFixtures] = ("IfcSanitaryTerminal", null),
            [BuiltInCategory.OST_LightingFixtures] = ("IfcLightFixture", null),
            [BuiltInCategory.OST_DuctTerminal] = ("IfcAirTerminal", null),
            [BuiltInCategory.OST_GenericModel] = ("IfcBuildingElementProxy", null),
            [BuiltInCategory.OST_Rooms] = ("IfcSpace", null),
        };

        static readonly HashSet<BuiltInCategory> NotExported = new HashSet<BuiltInCategory>
        {
            BuiltInCategory.OST_Levels, BuiltInCategory.OST_Grids, BuiltInCategory.OST_Cameras,
            BuiltInCategory.OST_Lines, BuiltInCategory.OST_SketchLines, BuiltInCategory.OST_RvtLinks,
            BuiltInCategory.OST_ProjectBasePoint, BuiltInCategory.OST_SharedBasePoint, BuiltInCategory.OST_IOSModelGroups,
            BuiltInCategory.OST_Viewers, BuiltInCategory.OST_Matchline, BuiltInCategory.OST_VolumeOfInterest,
            BuiltInCategory.OST_Topography, BuiltInCategory.OST_Massing, BuiltInCategory.OST_RoomSeparationLines,
        };

        static BuiltInCategory Bic(Element e) => e.Category == null ? BuiltInCategory.INVALID : (BuiltInCategory)(int)RevitGeometry.IdValue(e.Category.Id);

        /// <summary>IFC class and predefined type; honours the IfcExportAs parameter used by Revit's IFC exporter.</summary>
        public static (string cls, string pt) ClassOf(Element e)
        {
            var over = e.LookupParameter("IfcExportAs")?.AsString();
            if (string.IsNullOrWhiteSpace(over) && e.Document.GetElement(e.GetTypeId()) is ElementType et)
                over = et.LookupParameter("IfcExportAs")?.AsString();
            if (!string.IsNullOrWhiteSpace(over))
            {
                var bits = over.Split('.');
                var c = bits[0].Trim();
                if (c.EndsWith("Type", StringComparison.OrdinalIgnoreCase)) c = c.Substring(0, c.Length - 4);
                return (c, bits.Length > 1 ? bits[1].Trim() : null);
            }
            return Classes.TryGetValue(Bic(e), out var m) ? m : ("IfcBuildingElementProxy", null);
        }

        /// <summary>Elements worth exporting (model categories, instances, top-level).</summary>
        public static List<Element> Collect(Document doc, ExportSettings s)
        {
            var col = s.View != null ? new FilteredElementCollector(doc, s.View.Id) : new FilteredElementCollector(doc);
            IEnumerable<Element> els = col.WhereElementIsNotElementType().WhereElementIsViewIndependent().ToElements();
            if (s.Only != null)
            {
                var only = new HashSet<long>(s.Only.Select(RevitGeometry.IdValue));
                els = els.Where(e => only.Contains(RevitGeometry.IdValue(e.Id)));
            }
            return els.Where(e =>
            {
                var cat = e.Category;
                if (cat == null || cat.CategoryType != CategoryType.Model || NotExported.Contains(Bic(e))) return false;
                if (e is FamilyInstance fi && fi.SuperComponent != null) return false; // inside its parent's geometry
                if (e is SpatialElement && !(e is Room)) return false;
                if (e is Room r && (!s.Rooms || r.Area <= 0)) return false;
                return true;
            }).ToList();
        }

        static double Len(double ft, double k) => ft * k;

        static Dictionary<string, object> Props(Element e, double k)
        {
            var sets = new Dictionary<string, Dictionary<string, object>>();
            foreach (Parameter p in e.Parameters)
            {
                if (!p.HasValue || p.Definition == null) continue;
                object v = null;
                try
                {
                    switch (p.StorageType)
                    {
                        case StorageType.String:
                            var s = p.AsString();
                            if (!string.IsNullOrEmpty(s)) v = s;
                            break;
                        case StorageType.Integer:
                            v = p.Definition.GetDataType() == SpecTypeId.Boolean.YesNo ? (object)(p.AsInteger() != 0) : p.AsInteger();
                            break;
                        case StorageType.Double:
                            var spec = p.Definition.GetDataType();
                            double d = p.AsDouble();
                            if (spec == SpecTypeId.Length) v = Json.Obj("type", "IfcLengthMeasure", "value", Len(d, k));
                            else if (spec == SpecTypeId.Area) v = Json.Obj("type", "IfcAreaMeasure", "value", d * 0.09290304);
                            else if (spec == SpecTypeId.Volume) v = Json.Obj("type", "IfcVolumeMeasure", "value", d * 0.028316846592);
                            else if (spec == SpecTypeId.Angle) v = Json.Obj("type", "IfcPlaneAngleMeasure", "value", d);
                            else
                            {
                                try { v = UnitUtils.ConvertFromInternalUnits(d, p.GetUnitTypeId()); } catch { v = d; }
                            }
                            break;
                        case StorageType.ElementId:
                            var vs = p.AsValueString();
                            if (!string.IsNullOrEmpty(vs)) v = vs;
                            break;
                    }
                }
                catch { continue; }
                if (v == null) continue;
                string group;
                try { group = LabelUtils.GetLabelForGroup(p.Definition.GetGroupTypeId()); } catch { group = "Other"; }
                if (string.IsNullOrEmpty(group)) group = "Other";
                var name = "Revit_" + group;
                if (!sets.TryGetValue(name, out var set)) sets[name] = set = new Dictionary<string, object>();
                set[p.Definition.Name] = v;
            }
            return sets.ToDictionary(x => x.Key, x => (object)x.Value);
        }

        static double? Param(Element e, BuiltInParameter bip)
        {
            var p = e?.get_Parameter(bip);
            return p != null && p.HasValue && p.StorageType == StorageType.Double ? p.AsDouble() : (double?)null;
        }

        static string Guid(Element e)
        {
            var g = e.LookupParameter("IfcGUID")?.AsString() ?? e.get_Parameter(BuiltInParameter.IFC_GUID)?.AsString();
            if (!string.IsNullOrWhiteSpace(g) && g.Length == 22) return g;
            try { return ExportUtils.GetExportId(e.Document, e.Id).ToString(); } catch { return null; }
        }

        /// <summary>Export into any writer (native or recorder). The writer must be new.</summary>
        public static ExportReport Export(Document doc, IIfcOps w, ExportSettings s)
        {
            var rep = new ExportReport();
            double k = UnitUtils.ConvertFromInternalUnits(1.0, s.Units == "m" ? UnitTypeId.Meters : s.Units == "cm" ? UnitTypeId.Centimeters : s.Units == "ft" ? UnitTypeId.Feet : s.Units == "in" ? UnitTypeId.Inches : UnitTypeId.Millimeters);
            var opt = new Options { DetailLevel = s.DetailLevel, ComputeReferences = false, IncludeNonVisibleObjects = false };
            if (s.View != null) opt.View = s.View;

            // storeys
            var levels = new FilteredElementCollector(doc).OfClass(typeof(Level)).Cast<Level>().OrderBy(l => l.ProjectElevation).ToList();
            var storeyOf = new Dictionary<long, long>();
            foreach (var l in levels)
            {
                storeyOf[RevitGeometry.IdValue(l.Id)] = w.Id(w.Call("storey", Json.Obj("name", l.Name, "elevation", Len(l.ProjectElevation, k), "guid", Guid(l))));
                rep.Storeys++;
            }
            long? LevelStorey(Element e, double minZft)
            {
                var lid = e.LevelId;
                if (lid == null || lid == ElementId.InvalidElementId)
                {
                    foreach (var bip in new[] { BuiltInParameter.INSTANCE_REFERENCE_LEVEL_PARAM, BuiltInParameter.FAMILY_LEVEL_PARAM, BuiltInParameter.SCHEDULE_LEVEL_PARAM, BuiltInParameter.STAIRS_BASE_LEVEL_PARAM, BuiltInParameter.ROOF_BASE_LEVEL_PARAM })
                    {
                        var p = e.get_Parameter(bip);
                        if (p != null && p.StorageType == StorageType.ElementId && p.AsElementId() != ElementId.InvalidElementId) { lid = p.AsElementId(); break; }
                    }
                }
                if (lid != null && storeyOf.TryGetValue(RevitGeometry.IdValue(lid), out var sid)) return sid;
                var below = levels.LastOrDefault(l => l.ProjectElevation <= minZft + 1e-3) ?? levels.FirstOrDefault();
                return below == null ? (long?)null : storeyOf[RevitGeometry.IdValue(below.Id)];
            }

            // materials (on first use)
            var mats = new Dictionary<long, (long id, double[] color)>();
            (long id, double[] color)? Mat(ElementId mid)
            {
                if (mid == null || mid == ElementId.InvalidElementId) return null;
                long key = RevitGeometry.IdValue(mid);
                if (mats.TryGetValue(key, out var m)) return m;
                if (!(doc.GetElement(mid) is Material mat)) return null;
                double[] c = mat.Color != null && mat.Color.IsValid ? new[] { mat.Color.Red / 255.0, mat.Color.Green / 255.0, mat.Color.Blue / 255.0, 1.0 - mat.Transparency / 100.0 } : null;
                var id = w.Id(w.Call("material", Json.Obj("name", mat.Name, "color", c, "category", string.IsNullOrEmpty(mat.MaterialCategory) ? null : mat.MaterialCategory)));
                rep.Materials++;
                return mats[key] = (id, c);
            }

            // types (on first use)
            var types = new Dictionary<long, long>();
            long? TypeOf(Element e, string cls, string pt)
            {
                var tid = e.GetTypeId();
                if (tid == ElementId.InvalidElementId || !(doc.GetElement(tid) is ElementType t)) return null;
                long key = RevitGeometry.IdValue(tid);
                if (types.TryGetValue(key, out var id)) return id;
                var name = string.IsNullOrEmpty(t.FamilyName) ? t.Name : t.FamilyName + ": " + t.Name;
                id = w.Id(w.Call("type", Json.Obj("class", cls, "name", name, "predefined_type", pt, "guid", Guid(t),
                    "psets", s.TypeProperties ? Props(t, k) : null)));
                rep.Types++;
                return types[key] = id;
            }

            foreach (var e in Collect(doc, s))
            {
                try
                {
                    var (cls, pt) = ClassOf(e);
                    var parts = RevitGeometry.Extract(e, opt);
                    if (e is Room room && parts.Count == 0 && room.ClosedShell != null)
                    {
                        // rooms have no regular geometry: use the room's closed shell
                        var mp = new MeshPart();
                        foreach (var go in room.ClosedShell)
                        {
                            if (!(go is Solid so)) continue;
                            foreach (Face f in so.Faces)
                            {
                                var m = f.Triangulate();
                                if (m == null) continue;
                                for (int ti = 0; ti < m.NumTriangles; ti++)
                                {
                                    var tr = m.get_Triangle(ti);
                                    mp.Triangle(mp.Vertex(tr.get_Vertex(0)), mp.Vertex(tr.get_Vertex(1)), mp.Vertex(tr.get_Vertex(2)));
                                }
                            }
                        }
                        if (mp.Indices.Count > 0) parts.Add(mp);
                    }
                    if (parts.Count == 0) { rep.Skipped++; continue; }
                    var items = new List<long>();
                    double minZ = double.MaxValue;
                    long? material = null;
                    int bestTris = -1;
                    foreach (var p in parts)
                    {
                        var pos = new List<double>(p.Positions.Count);
                        for (int i = 0; i < p.Positions.Count; i += 3)
                        {
                            minZ = Math.Min(minZ, p.Positions[i + 2]);
                            pos.Add(p.Positions[i] * k); pos.Add(p.Positions[i + 1] * k); pos.Add(p.Positions[i + 2] * k);
                        }
                        var m = Mat(p.Material);
                        items.Add(w.Mesh(pos, p.Indices, m?.color));
                        rep.Triangles += p.Indices.Count / 3;
                        if (m != null && p.Indices.Count > bestTris) { material = m.Value.id; bestTris = p.Indices.Count; }
                    }
                    var type = e is Room ? null : TypeOf(e, cls, pt);
                    var t = doc.GetElement(e.GetTypeId());
                    var psets = s.Properties ? Props(e, k) : new Dictionary<string, object>();
                    var common = new Dictionary<string, object>();
                    if (t != null) common["Reference"] = t.Name;
                    if (e is Wall wall && wall.WallType != null)
                    {
                        var fn = wall.WallType.get_Parameter(BuiltInParameter.FUNCTION_PARAM);
                        if (fn != null && fn.HasValue) common["IsExternal"] = fn.AsInteger() == 1;
                    }
                    if (common.Count > 0 && cls != "IfcSpace") psets["Pset_" + cls.Substring(3) + "Common"] = common;
                    var q = new Dictionary<string, object>();
                    var vol = Param(e, BuiltInParameter.HOST_VOLUME_COMPUTED);
                    var area = Param(e, BuiltInParameter.HOST_AREA_COMPUTED);
                    var len = e is Wall || cls == "IfcBeam" ? Param(e, BuiltInParameter.CURVE_ELEM_LENGTH) : null;
                    if (vol > 0) q["NetVolume"] = Json.Obj("type", "volume", "value", vol.Value * 0.028316846592);
                    if (area > 0) q[cls == "IfcWall" ? "NetSideArea" : "NetArea"] = Json.Obj("type", "area", "value", area.Value * 0.09290304);
                    if (len > 0) q["Length"] = Json.Obj("type", "length", "value", len.Value * k);
                    var el = Json.Obj(
                        "class", cls,
                        "predefined_type", type == null ? pt : null,
                        "name", e is Room rm ? rm.Number : e.Name,
                        "long_name", e is Room rm2 ? rm2.Name : null,
                        "tag", RevitGeometry.IdValue(e.Id).ToString(),
                        "guid", Guid(e),
                        "storey", LevelStorey(e, minZ),
                        "items", items,
                        "type", type,
                        "material", material,
                        "overall_height", (Param(e, BuiltInParameter.DOOR_HEIGHT) ?? Param(t, BuiltInParameter.FAMILY_HEIGHT_PARAM)) * k,
                        "overall_width", (Param(e, BuiltInParameter.DOOR_WIDTH) ?? Param(t, BuiltInParameter.FAMILY_WIDTH_PARAM)) * k,
                        "psets", psets.Count > 0 ? psets : null,
                        "quantities", q.Count > 0 ? Json.Obj("Qto_" + cls.Substring(3) + "BaseQuantities", q) : null);
                    if (!(cls == "IfcDoor" || cls == "IfcWindow")) { el.Remove("overall_height"); el.Remove("overall_width"); }
                    w.Call("element", el);
                    rep.Elements++;
                }
                catch (Exception ex)
                {
                    rep.Failed++;
                    if (rep.Errors.Count < 50) rep.Errors.Add(RevitGeometry.IdValue(e.Id) + ": " + ex.Message);
                }
            }
            return rep;
        }

        /// <summary>Writer options from the document.</summary>
        public static Dictionary<string, object> WriterOptions(Document doc, ExportSettings s, string appVersion)
        {
            var pi = doc.ProjectInformation;
            return Json.Obj(
                "schema", s.Schema, "units", s.Units,
                "project", string.IsNullOrEmpty(pi?.Name) ? doc.Title : pi.Name,
                "building", string.IsNullOrEmpty(pi?.BuildingName) ? null : pi.BuildingName,
                "author", pi?.Author, "organization", pi?.OrganizationName,
                "application", "Revit " + appVersion + " (ifcnext exporter)",
                "project_key", pi != null ? pi.UniqueId : null);
        }
    }
}
