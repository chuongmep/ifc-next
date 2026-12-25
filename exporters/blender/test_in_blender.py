"""Run the add-on in a real Blender without a window, then read the IFC file back with the ifcnext CLI.

    pip install bpy        (Blender as a Python module, for the Python version it asks for)
    IFCNEXT_LIB=target/release/libifcnext.so python exporters/blender/test_in_blender.py target/release/ifcnext
"""

import json
import math
import os
import subprocess
import sys
import tempfile

import bpy

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, "..", "common")]
import ifcnext_export  # noqa: E402

cli = os.path.abspath(sys.argv[1])


def ifcnext(*args):
    return subprocess.run([cli, *args], check=True, capture_output=True, text=True).stdout


def cube(name, size, location, **props):
    bpy.ops.mesh.primitive_cube_add(size=1, location=location)
    obj = bpy.context.object
    obj.name, obj.scale = name, size
    for k, v in props.items():
        obj[k] = v
    return obj


bpy.ops.wm.read_factory_settings(use_empty=True)
wall = cube("Wall", (4, 0.2, 3), (0, 0, 1.5), ifc_class="IfcWall", ifc_predefined="SOLIDWALL")
wall["Pset_WallCommon.IsExternal"] = True
brick = bpy.data.materials.new("Brick")
brick.diffuse_color = (0.8, 0.3, 0.2, 1)
wall.data.materials.append(brick)
cube("Mirrored", (-1, 1, 1), (3, 0, 3.5))  # stays the right way out, goes to the storey at its height
rounded = cube("Subdivided", (1, 1, 1), (6, 0, 0.5))
rounded.modifiers.new("Subdivision", "SUBSURF").levels = 2

# a collection of one object, placed twice
leaf = cube("Leaf", (1, 0.1, 2), (0, 0, 0))
doors = bpy.data.collections.new("Door")
doors.objects.link(leaf)
bpy.context.scene.collection.objects.unlink(leaf)
for k in range(2):
    empty = bpy.data.objects.new(f"Door.{k + 1}", None)
    empty.instance_type, empty.instance_collection = "COLLECTION", doors
    empty.location = (k * 2, 5, 1)
    empty["ifc_class"] = "IfcDoor"
    bpy.context.scene.collection.objects.link(empty)
bpy.context.view_layer.update()

# through the operator, as the menu does it
ifcnext_export.register()
out = os.path.join(tempfile.mkdtemp(), "blender.ifc")
assert bpy.ops.export_scene.ifcnext(filepath=out, storeys="Ground=0, First=3") == {"FINISHED"}
ifcnext_export.unregister()

fields = "name,type,storey,material,Pset_WallCommon.IsExternal"
got = {e["name"]: e for e in map(json.loads, ifcnext("-f", "ndjson", "elements", out, "-t", "IfcWall,IfcDoor,IfcBuildingElementProxy", "-s", fields).splitlines())}
assert sorted(got) == ["Door.1/Leaf", "Door.2/Leaf", "Mirrored", "Subdivided", "Wall"], got
assert got["Wall"] == {"name": "Wall", "type": "IFCWALL", "storey": "Ground", "material": "Brick", "Pset_WallCommon.IsExternal": True}, got["Wall"]
assert got["Mirrored"]["storey"] == "First" and got["Door.1/Leaf"]["type"] == "IFCDOOR", got

# the solids: volume by the signed tetrahedra of the triangles (negative when inside out)
obj_file = out.replace(".ifc", ".obj")
ifcnext("convert", out, obj_file)
points, volumes = [], []
for line in open(obj_file, encoding="utf-8"):
    word, *rest = line.split() or [""]
    if word == "g":  # one per element
        volumes.append(0.0)
    elif word == "v":
        points.append(tuple(map(float, rest[:3])))
    elif word == "f":
        (ax, ay, az), (bx, by, bz), (cx, cy, cz) = (points[int(i.split("/")[0]) - 1] for i in rest)
        volumes[-1] += (ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx)) / 6
rounded_volume = next(v for v in volumes if not any(math.isclose(v, w, rel_tol=1e-4) for w in (2.4, 1, 0.2)))
assert sorted(round(v, 3) for v in volumes if v != rounded_volume) == [0.2, 0.2, 1, 2.4], volumes
assert 0.3 < rounded_volume < 0.7, "the modifier is applied"

ifcnext("validate", out)
print(f"Blender {bpy.app.version_string}: 5 elements, ok")
