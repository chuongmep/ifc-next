"""ArchiCAD → IFC through the ifcnext writer, via ArchiCAD's JSON/Python API.

    pip install archicad
    py ifcnext_archicad_export.py out.ifc [--obj model.obj]     (ArchiCAD running, project open)

LIMITATION (read this): ArchiCAD's official JSON API exposes elements,
classifications, properties and 3D bounding boxes, but not element meshes.
So this exporter has two geometry modes:

1. default: every element is written with its 3D bounding box as an
   extruded box (correct position and size, simplified shape). Good for
   coordination / quantity checks, not for visual fidelity.
2. --obj FILE: geometry from ArchiCAD's own 3D export (File > Save As in the
   3D window, Wavefront .obj, "one object per element" naming by element
   GUID). Objects whose name contains an element GUID replace the box.

A GDL / C++ add-on route (ACAPI_ModelAccess / Exporter API gives real
meshes) would remove the limitation; see README.md.
Needs ifcnext_writer.py (exporters/common) and ifcnext.dll on IFCNEXT_LIB.
"""

import argparse
import os
import re
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "common"))
from ifcnext_writer import IfcWriter  # noqa: E402

CLASSES = {
    "Wall": "IfcWall", "Slab": "IfcSlab", "Column": "IfcColumn", "Beam": "IfcBeam", "Door": "IfcDoor",
    "Window": "IfcWindow", "Skylight": "IfcWindow", "Roof": "IfcRoof", "Stair": "IfcStair", "Railing": "IfcRailing",
    "CurtainWall": "IfcCurtainWall", "Object": "IfcFurnishingElement", "Lamp": "IfcLightFixture", "Zone": "IfcSpace",
    "Shell": "IfcBuildingElementProxy", "Morph": "IfcBuildingElementProxy", "Mesh": "IfcBuildingElementProxy",
}
GUID_RE = re.compile(r"[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}")


def read_obj(path):
    """{guid: (positions, indices)} from an OBJ whose object names contain element GUIDs."""
    out, verts, cur = {}, [], None
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            if line.startswith("v "):
                verts.append([float(x) for x in line.split()[1:4]])
            elif line.startswith(("o ", "g ")):
                m = GUID_RE.search(line)
                cur = out.setdefault(m.group(0).upper(), ([], [], {})) if m else None
            elif line.startswith("f ") and cur is not None:
                pos, idx, remap = cur
                ids = []
                for t in line.split()[1:]:
                    g = int(t.split("/")[0])
                    g = g - 1 if g > 0 else len(verts) + g
                    if g not in remap:
                        remap[g] = len(pos) // 3
                        pos += verts[g]
                    ids.append(remap[g])
                for k in range(2, len(ids)):
                    idx += [ids[0], ids[k - 1], ids[k]]
    return {k: (v[0], v[1]) for k, v in out.items()}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("output")
    ap.add_argument("--obj", help="ArchiCAD 3D export (.obj) with element GUIDs in object names")
    ap.add_argument("--port", type=int, default=None)
    ap.add_argument("--schema", default="IFC4")
    a = ap.parse_args()

    from archicad import ACConnection  # pip install archicad

    conn = ACConnection.connect(a.port) if a.port else ACConnection.connect()
    if not conn:
        raise SystemExit("ArchiCAD is not running (or the JSON API is disabled)")
    acc, act, acu = conn.commands, conn.types, conn.utilities
    meshes = read_obj(a.obj) if a.obj else {}

    elements = acc.GetAllElements()
    types = acc.GetTypesOfElements(elements)
    boxes = acc.Get3DBoundingBoxes(elements)
    # element ID and home story through built-in properties (names as in ArchiCAD 26+)
    prop_names = ["General_ElementID", "General_HomeStoryName", "General_HomeStoryLevel"]
    prop_ids = []
    for n in prop_names:
        try:
            prop_ids.append(acu.GetBuiltInPropertyId(n))
        except Exception:
            prop_ids.append(None)
    pids = [p for p in prop_ids if p is not None]
    values = acc.GetPropertyValuesOfElements(elements, pids) if pids else []

    def prop(i, name):
        if prop_ids[prop_names.index(name)] is None or not values:
            return None
        k = pids.index(prop_ids[prop_names.index(name)])
        try:
            return values[i].propertyValues[k].propertyValue.value
        except Exception:
            return None

    with IfcWriter(a.output, schema=a.schema, units="m", application="ArchiCAD (ifcnext exporter)") as w:
        storeys = {}
        n_box = n_mesh = 0
        for i, el in enumerate(elements):
            guid = str(el.elementId.guid).upper()
            ty = types[i].typeOfElement.elementType if hasattr(types[i], "typeOfElement") else "Object"
            b = getattr(boxes[i], "boundingBox3D", None)
            story = prop(i, "General_HomeStoryName") or "Level 0"
            if story not in storeys:
                storeys[story] = w.storey(story, float(prop(i, "General_HomeStoryLevel") or 0.0))
            items = []
            if guid in meshes and meshes[guid][1]:
                items.append(w.mesh(*meshes[guid]))
                n_mesh += 1
            elif b is not None and b.zMax > b.zMin:
                dx, dy, dz = b.xMax - b.xMin, b.yMax - b.yMin, b.zMax - b.zMin
                if dx > 0 and dy > 0:
                    items.append(w.extrusion({"type": "rectangle", "x": dx, "y": dy}, dz,
                                             position={"origin": [(b.xMin + b.xMax) / 2, (b.yMin + b.yMax) / 2, b.zMin]}))
                    n_box += 1
            w.element(CLASSES.get(ty, "IfcBuildingElementProxy"), name=prop(i, "General_ElementID") or ty, guid=guid,
                      storey=storeys[story], items=items or None, object_type=ty,
                      psets={"ArchiCAD": {"ElementType": ty, "ElementID": prop(i, "General_ElementID")}})
    print(f"{len(elements)} elements: {n_mesh} with meshes, {n_box} as bounding boxes -> {a.output}")


if __name__ == "__main__":
    main()
