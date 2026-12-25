"""A picture of a model from the GLB file that ifcnext writes, with Blender (pip install bpy).

    python render.py MODEL.ifc OUT.jpg [AZIMUTH ELEVATION ZOOM [FRAMED_TYPE EXCLUDED_TYPES]]

FRAMED_TYPE: the camera looks at the elements of this type. EXCLUDED_TYPES: left out of the picture.
"""
import math
import subprocess
import sys
import tempfile

import bpy
from mathutils import Vector

from common import CLI

src, out = sys.argv[1:3]
az, el, zoom = [float(x) for x in sys.argv[3:6]] if len(sys.argv) > 3 else (-50, 28, 1.0)
framed, excluded = (sys.argv[6:8] + ["", ""])[:2]
bpy.ops.wm.read_factory_settings(use_empty=True)
with tempfile.TemporaryDirectory() as d:
    subprocess.run([CLI, "convert", src, f"{d}/m.glb", "--no-index", *(["--exclude", f"IfcOpeningElement,IfcSpace,{excluded}"] if excluded else [])], check=True, capture_output=True)
    bpy.ops.import_scene.gltf(filepath=f"{d}/m.glb")
sc = bpy.context.scene
objs = [o for o in sc.objects if o.type == "MESH"]
pts = [o.matrix_world @ Vector(c) for o in objs if not framed or str(o.get("type", "")).upper() == framed.upper() for c in o.bound_box]
# a few objects may lie far away from the building: frame the middle 98 % of the corners
q = lambda k, f: sorted(p[k] for p in pts)[int(f * (len(pts) - 1))]
lo, hi = Vector([q(k, 0.01) for k in range(3)]), Vector([q(k, 0.99) for k in range(3)])
mid, r = (lo + hi) / 2, (hi - lo).length / 2
for m in bpy.data.materials:
    b = m.node_tree and m.node_tree.nodes.get("Principled BSDF")
    if b:
        b.inputs["Roughness"].default_value, b.inputs["Metallic"].default_value = 0.8, 0.0
cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
sc.collection.objects.link(cam)
a, e = math.radians(az), math.radians(el)
d = Vector((math.cos(a) * math.cos(e), math.sin(a) * math.cos(e), math.sin(e)))
cam.data.lens, cam.data.clip_end = 60, r * 50
cam.location = mid + d * r * 3.4 / zoom
cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
sc.camera = cam
sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
sun.data.energy, sun.data.angle = 3.2, math.radians(3)
sun.rotation_euler = (math.radians(48), 0, a + math.radians(125))
sc.collection.objects.link(sun)
sc.world = bpy.data.worlds.new("w")
sc.world.use_nodes = True
bg = sc.world.node_tree.nodes["Background"]
bg.inputs[0].default_value, bg.inputs[1].default_value = (0.9, 0.94, 1, 1), 0.7
sc.render.engine = "CYCLES"
sc.cycles.samples, sc.cycles.use_denoising, sc.cycles.max_bounces = 48, True, 4
sc.render.film_transparent = True
sc.render.resolution_x, sc.render.resolution_y = 1400, 950
sc.view_settings.view_transform = "Standard"
sc.render.image_settings.file_format = "PNG"
sc.render.filepath = out + ".png"
bpy.ops.render.render(write_still=True)
from PIL import Image  # noqa: E402

im = Image.open(out + ".png")
w = Image.new("RGB", im.size, "white")
w.paste(im, mask=im.split()[-1])
w.save(out, quality=88)
import os  # noqa: E402

os.remove(out + ".png")
