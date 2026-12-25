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
#   a block instance              -> one element with all the block's geometry (nested blocks too),
#                                   named after the block; the layer and user text of the instance count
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


def color_of(attributes, doc, parent):
    if parent is not None and attributes.ColorSource == Rhino.DocObjects.ObjectColorSource.ColorFromParent:
        return parent  # the color of the block instance
    col = attributes.DrawColor(doc)
    return (col.R / 255.0, col.G / 255.0, col.B / 255.0, col.A / 255.0)


def parts_of(obj, doc, xform=None, parent=None):
    """(mesh, transform or None, color) of an object; of every object in it for a block instance."""
    color = color_of(obj.Attributes, doc, parent)
    if isinstance(obj, Rhino.DocObjects.InstanceObject):
        xform = obj.InstanceXform if xform is None else xform * obj.InstanceXform
        definition = obj.InstanceDefinition
        return [p for o in (definition.GetObjects() if definition else []) for p in parts_of(o, doc, xform, color)]
    return [(m, xform, color) for m in meshes_of(obj)]


def points_of(mesh, x):
    if x is None:
        return [(v.X, v.Y, v.Z) for v in mesh.Vertices]
    return [(x.M00 * v.X + x.M01 * v.Y + x.M02 * v.Z + x.M03,
             x.M10 * v.X + x.M11 * v.Y + x.M12 * v.Z + x.M13,
             x.M20 * v.X + x.M21 * v.Y + x.M22 * v.Z + x.M23) for v in mesh.Vertices]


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
            parts = parts_of(obj, doc)
            if not parts:
                continue
            layer = doc.Layers[obj.Attributes.LayerIndex]
            names = layer.FullPath.split("::")
            cls = obj.Attributes.GetUserString("ifc_class") or next((CLASSES[n.lower()] for n in reversed(names) if n.lower() in CLASSES), None) \
                or next((n for n in reversed(names) if n.lower().startswith("ifc")), "IfcBuildingElementProxy")
            storey = obj.Attributes.GetUserString("ifc_storey") or next((n for n in names if n in sid), None) or storeys[0][0]
            mat = doc.Materials[obj.Attributes.MaterialIndex].Name if obj.Attributes.MaterialIndex >= 0 else None
            if mat and mat not in mats:
                mats[mat] = w.material(mat, color_of(obj.Attributes, doc, None))
            items = []
            for m, xform, color in parts:
                m.Faces.ConvertQuadsToTriangles()
                pos = []
                for x, y, z in points_of(m, xform):
                    pos += [x * scale, y * scale, z * scale]
                idx = []
                for f in m.Faces:
                    # a mirrored block would come out with its faces inside out
                    idx += [f.A, f.C, f.B] if xform is not None and xform.Determinant < 0 else [f.A, f.B, f.C]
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
            block = obj.InstanceDefinition.Name if isinstance(obj, Rhino.DocObjects.InstanceObject) else None
            w.element(cls, name=obj.Attributes.Name or block or str(obj.Id), storey=sid.get(storey), items=items, material=mat,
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
