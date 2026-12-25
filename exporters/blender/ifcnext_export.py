bl_info = {
    "name": "IFC export (ifcnext)",
    "author": "ifcnext",
    "version": (0, 1, 0),
    "blender": (3, 6, 0),
    "location": "File > Export > IFC (ifcnext)",
    "description": "Export mesh objects to IFC4 / IFC2X3 with the ifcnext writer",
    "category": "Import-Export",
}

# Mapping (all optional, per object):
#   custom property  ifc_class        e.g. "IfcWall"            (default: IfcBuildingElementProxy)
#   custom property  ifc_predefined   e.g. "SOLIDWALL"
#   custom property  ifc_storey       storey name               (default: top-level collection name
#                                                               if it is listed under "Storeys", else by height)
#   other custom properties           -> property set "Blender" (or "Pset.Prop" names -> that set)
# An instance (collection instance, geometry nodes, ...) is an element of its own; it takes these
# properties from the object that places it, then from the object it shows.
# Storeys come from the export options ("Ground=0, First=3.0", metres) or one
# storey per top-level collection whose name starts with the storey prefix.
# Requires ifcnext_writer.py and ifcnext.dll / libifcnext.so next to this file
# (or IFCNEXT_LIB). Install: Edit > Preferences > Add-ons > Install (zip the folder).

import os
import sys

import bpy
from bpy.props import BoolProperty, EnumProperty, StringProperty
from bpy_extras.io_utils import ExportHelper

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ifcnext_writer import IfcWriter  # noqa: E402


def _storeys(text):
    out = []
    for part in (text or "").split(","):
        if "=" in part:
            n, e = part.split("=", 1)
            try:
                out.append((n.strip(), float(e)))
            except ValueError:
                pass
    return out


def _props(*objs):
    sets = {}
    for obj in reversed(objs):  # the first object wins
        for k in obj.keys():
            if k.startswith("ifc_") or k.startswith("_") or k in ("cycles",):
                continue
            v = obj[k]
            if not isinstance(v, (str, int, float, bool)):
                continue
            pset, _, name = k.rpartition(".")
            sets.setdefault(pset or "Blender", {})[name] = v
    return sets


def _sources(context, depsgraph, selected_only, apply_modifiers):
    """What to export: (object, object to take the mesh from, world matrix, instancer, name, key).

    First the mesh objects, then what is placed as an instance: collection instances (assets),
    instances on vertices / faces, geometry nodes, particles. An instance is named and keyed
    after its instancer: "Door.001/Leaf".
    """
    objs = [o for o in (context.selected_objects if selected_only else context.scene.objects) if o.visible_get()]
    for o in objs:
        if o.type == "MESH":
            src = o.evaluated_get(depsgraph) if apply_modifiers else o
            yield o, src, o.matrix_world, None, o.name, "blender:" + o.name
    shown, seen = set(objs), {}
    for inst in depsgraph.object_instances:
        # the instance and its object are only valid until the next step of this loop
        if not inst.is_instance or inst.object.type != "MESH" or inst.parent is None:
            continue
        parent = inst.parent.original
        if parent not in shown or (not apply_modifiers and parent.instance_type == "NONE"):
            continue  # "NONE": placed by a modifier (geometry nodes, particles)
        obj = inst.object.original
        name = parent.name if obj == parent else f"{parent.name}/{obj.name}"
        n = seen[name] = seen.get(name, 0) + 1
        key = f"blender-instance:{name}" + (f"#{n}" if n > 1 else "")
        yield obj, inst.object if apply_modifiers else obj, inst.matrix_world.copy(), parent, name, key


def export(context, path, schema="IFC4", selected_only=False, storeys_text="", apply_modifiers=True):
    scene = context.scene
    depsgraph = context.evaluated_depsgraph_get()
    unit = scene.unit_settings.scale_length or 1.0  # Blender units -> metres
    storeys = _storeys(storeys_text) or [("Level 0", 0.0)]
    storeys.sort(key=lambda s: s[1])
    n_tris = 0
    with IfcWriter(path, schema=schema, units="m", project=bpy.path.basename(bpy.data.filepath) or "Blender",
                   application="Blender " + bpy.app.version_string + " (ifcnext exporter)") as w:
        sid = {name: w.storey(name, elev) for name, elev in storeys}
        mats = {}
        for obj, src, mw, parent, name, key in _sources(context, depsgraph, selected_only, apply_modifiers):
            # the slots of an instance made by geometry nodes are those of the instance
            slots = src.material_slots if parent else obj.material_slots
            owners = [parent, obj] if parent else [obj]  # the properties of the instancer win
            get = lambda k: next((o[k] for o in owners if k in o), None)
            mesh = src.to_mesh()
            try:
                mesh.calc_loop_triangles()
                pos = []
                for v in mesh.vertices:
                    p = mw @ v.co
                    pos += [p.x * unit, p.y * unit, p.z * unit]
                # one geometry item per material slot
                by_mat = {}
                for t in mesh.loop_triangles:
                    a, b, c = t.vertices
                    # a mirrored object would come out with its faces inside out
                    by_mat.setdefault(t.material_index, []).extend((a, c, b) if mw.is_negative else (a, b, c))
                items, material = [], None
                for mi, idx in by_mat.items():
                    m = slots[mi].material if mi < len(slots) else None
                    color = tuple(m.diffuse_color) if m else None
                    if m is not None and m.name not in mats:
                        mats[m.name] = w.material(m.name, color)
                    if m is not None and material is None:
                        material = m.name
                    # compact the vertex list for this part
                    remap, part_pos, part_idx = {}, [], []
                    for i in idx:
                        if i not in remap:
                            remap[i] = len(part_pos) // 3
                            part_pos += pos[3 * i:3 * i + 3]
                        part_idx.append(remap[i])
                    if part_idx:
                        items.append(w.mesh(part_pos, part_idx, color=color))
                        n_tris += len(part_idx) // 3
                if not items:
                    continue
                min_z = min(pos[2::3])
                storey = get("ifc_storey")
                if storey not in sid:
                    storey = None
                    for c in (parent or obj).users_collection:
                        if c.name in sid:
                            storey = c.name
                    if storey is None:
                        storey = [n for n, e in storeys if e <= min_z + 1e-3][-1:] or [storeys[0][0]]
                        storey = storey[0]
                w.element(get("ifc_class") or "IfcBuildingElementProxy", name=name, storey=sid[storey], items=items,
                          predefined_type=get("ifc_predefined"), material=material, key=key,
                          psets=_props(*owners) or None)
            finally:
                src.to_mesh_clear()
    return w.summary, n_tris


class EXPORT_OT_ifcnext(bpy.types.Operator, ExportHelper):
    bl_idname = "export_scene.ifcnext"
    bl_label = "Export IFC (ifcnext)"
    filename_ext = ".ifc"
    filter_glob: StringProperty(default="*.ifc", options={"HIDDEN"})
    schema: EnumProperty(name="Schema", items=[("IFC4", "IFC4", ""), ("IFC2X3", "IFC2X3", "")], default="IFC4")
    selected_only: BoolProperty(name="Selected only", default=False)
    apply_modifiers: BoolProperty(name="Apply modifiers", default=True)
    storeys: StringProperty(name="Storeys", description="name=elevation (m), comma separated", default="Level 0=0")

    def execute(self, context):
        try:
            summary, tris = export(context, self.filepath, self.schema, self.selected_only, self.storeys, self.apply_modifiers)
        except Exception as e:  # report instead of a traceback dialog
            self.report({"ERROR"}, str(e))
            return {"CANCELLED"}
        self.report({"INFO"}, f"IFC: {summary['elements']} elements, {tris} triangles")
        return {"FINISHED"}


def menu(self, context):
    self.layout.operator(EXPORT_OT_ifcnext.bl_idname, text="IFC (ifcnext) (.ifc)")


def register():
    bpy.utils.register_class(EXPORT_OT_ifcnext)
    bpy.types.TOPBAR_MT_file_export.append(menu)


def unregister():
    bpy.types.TOPBAR_MT_file_export.remove(menu)
    bpy.utils.unregister_class(EXPORT_OT_ifcnext)


if __name__ == "__main__":
    register()
