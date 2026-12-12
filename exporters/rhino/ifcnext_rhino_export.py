#! python3
# Rhino 8 (CPython 3) script: export Rhino objects to IFC with the ifcnext writer.
# Run with _ScriptEditor or _RunPythonScript. Needs ifcnext_writer.py and
# ifcnext.dll next to this file (or IFCNEXT_LIB).
#
# Mapping:
#   layer path "Level 1::Walls"  -> storey "Level 1" when the top layer matches a storey,
#                                   class from the sub-layer name if it is an IFC class
#   user text  ifc_class / ifc_storey / ifc_predefined  overrides the layer mapping
#   other user text "Pset.Prop" = value                   -> property sets ("Rhino" by default)
# Storeys: user text "ifc_storeys" on the document ("Ground=0;First=3000",
# model units), else one storey per top-level layer at elevation 0.

import os
import sys

import Rhino
import scriptcontext as sc
import System

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ifcnext_writer import IfcWriter  # noqa: E402

UNITS = {
    Rhino.UnitSystem.Millimeters: "mm",
    Rhino.UnitSystem.Centimeters: "cm",
    Rhino.UnitSystem.Meters: "m",
    Rhino.UnitSystem.Feet: "ft",
    Rhino.UnitSystem.Inches: "in",
}
CLASSES = {"wall": "IfcWall", "walls": "IfcWall", "slab": "IfcSlab", "slabs": "IfcSlab", "floor": "IfcSlab", "roof": "IfcRoof",
           "column": "IfcColumn", "columns": "IfcColumn", "beam": "IfcBeam", "beams": "IfcBeam", "door": "IfcDoor", "doors": "IfcDoor",
           "window": "IfcWindow", "windows": "IfcWindow", "stair": "IfcStair", "railing": "IfcRailing", "furniture": "IfcFurniture"}


def meshes_of(obj):
    geo = obj.Geometry
    mp = Rhino.Geometry.MeshingParameters.Default
    if isinstance(geo, Rhino.Geometry.Mesh):
        return [geo]
    if isinstance(geo, Rhino.Geometry.Extrusion):
        geo = geo.ToBrep()
    if isinstance(geo, Rhino.Geometry.SubD):
        geo = geo.ToBrep(Rhino.Geometry.SubDToBrepOptions.Default)
    if isinstance(geo, Rhino.Geometry.Brep):
        return list(Rhino.Geometry.Mesh.CreateFromBrep(geo, mp) or [])
    return []


def export(path, schema="IFC4"):
    doc = sc.doc
    units = UNITS.get(doc.ModelUnitSystem, "m")
    scale = 1.0 if doc.ModelUnitSystem in UNITS else Rhino.RhinoMath.UnitScale(doc.ModelUnitSystem, Rhino.UnitSystem.Meters)
    storeys = []
    spec = doc.Strings.GetValue("ifc_storeys")
    if spec:
        for part in spec.split(";"):
            if "=" in part:
                n, e = part.split("=", 1)
                storeys.append((n.strip(), float(e) * scale))
    if not storeys:
        storeys = [(l.Name, 0.0) for l in doc.Layers if l.ParentLayerId == System.Guid.Empty and not l.IsDeleted] or [("Level 0", 0.0)]
    with IfcWriter(path, schema=schema, units=units, project=doc.Name or "Rhino", application="Rhino 8 (ifcnext exporter)") as w:
        sid = {n: w.storey(n, e) for n, e in storeys}
        mats = {}
        for obj in doc.Objects:
            if obj.IsDeleted or not obj.Visible:
                continue
            meshes = meshes_of(obj)
            if not meshes:
                continue
            layer = doc.Layers[obj.Attributes.LayerIndex]
            names = layer.FullPath.split("::")
            cls = obj.Attributes.GetUserString("ifc_class") or next((CLASSES[n.lower()] for n in reversed(names) if n.lower() in CLASSES), None) \
                or next((n for n in reversed(names) if n.lower().startswith("ifc")), "IfcBuildingElementProxy")
            storey = obj.Attributes.GetUserString("ifc_storey") or next((n for n in names if n in sid), None) or storeys[0][0]
            col = obj.Attributes.DrawColor(doc)
            color = (col.R / 255.0, col.G / 255.0, col.B / 255.0, col.A / 255.0)
            mat = doc.Materials[obj.Attributes.MaterialIndex].Name if obj.Attributes.MaterialIndex >= 0 else None
            if mat and mat not in mats:
                mats[mat] = w.material(mat, color)
            items = []
            for m in meshes:
                m.Faces.ConvertQuadsToTriangles()
                pos = []
                for v in m.Vertices:
                    pos += [v.X * scale, v.Y * scale, v.Z * scale]
                idx = []
                for f in m.Faces:
                    idx += [f.A, f.B, f.C]
                if idx:
                    items.append(w.mesh(pos, idx, color=color))
            if not items:
                continue
            psets = {}
            for k in obj.Attributes.GetUserStrings():
                if k.startswith("ifc_"):
                    continue
                pset, _, name = k.rpartition(".")
                psets.setdefault(pset or "Rhino", {})[name] = obj.Attributes.GetUserString(k)
            w.element(cls, name=obj.Attributes.Name or str(obj.Id), storey=sid.get(storey), items=items, material=mat,
                      predefined_type=obj.Attributes.GetUserString("ifc_predefined"), guid=str(obj.Id), psets=psets or None)
    return w.summary


if __name__ == "__main__":
    import Rhino.UI
    fd = Rhino.UI.SaveFileDialog()
    fd.Filter = "IFC (*.ifc)|*.ifc"
    fd.Title = "Export IFC (ifcnext)"
    if fd.ShowSaveDialog():
        s = export(fd.FileName)
        print("IFC export: {} elements, {} triangles".format(s["elements"], s["triangles"]))
