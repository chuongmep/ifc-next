# Host exporters

Every exporter takes geometry from the host application's own API and hands it
to one IFC writer (`crates/ifcnext-write`) through the C ABI operations
documented in [docs/ABI.md](../docs/ABI.md#writer) (`writer.new`, `storey`,
`material`, `type`, `mesh`, `extrusion`, `element`, `pset`, `finish`). The
native exporters of the hosts are not used. One writer, so every host gets the
same IFC4 / IFC2X3 output, GlobalId rules, property mapping and validation.

```
host API geometry ──▶ exporter (C#, Python, Ruby) ──JSON ops + binary meshes──▶ ifcnext.dll ──▶ .ifc
```

Need: a release build of the library (`cargo build -p ifcnext-ffi --release`, then
`target/release/ifcnext.dll`, `libifcnext.so` or `libifcnext.dylib`) next to the exporter, or
on `IFCNEXT_LIB` for the Python clients. Check every export with
`ifcnext validate out.ifc` and `ifcnext info out.ifc`.

No exporter at all? Export glTF / OBJ from the host and run
`ifcnext write model.glb model.ifc --meta model.json` (see `ifcnext write --help`).

## Shared clients (`common/`)

| File | What it is |
|---|---|
| `ifcnext_writer.py` | Python client (ctypes, standard library only): Blender, Rhino 8, ArchiCAD, any Python |
| `IfcNext.cs` | C# client (P/Invoke, no dependencies, .NET Framework 4.8 and .NET 6+): Revit, Tekla. Also `OpsRecorder`, which records the operations to `ops.ndjson` + `ops.bin` instead of running them |
| `replay_ops.py` | Replays an `OpsRecorder` recording through the real writer |
| `test_python_client.py` | End-to-end test of the Python client |

## Status

"Tested" means run for real and the IFC read back with `ifcnext` (validate
clean, elements, storeys, property sets, geometry tessellated). "Compiles"
means built against the host's real SDK, not run inside the host.

| Host | Path | Language / API | Status |
|---|---|---|---|
| any (glTF, GLB, OBJ) | `ifcnext write` | CLI | **Tested**: unit + CLI tests (`crates/ifcnext-cli/tests/write.rs`): hand-made glTF (data URI, TRS, shared and scaled meshes), GLB from `ifcnext convert` (classes, names, GlobalIds kept), OBJ + MTL |
| Python hosts | `common/ifcnext_writer.py` | ctypes | **Tested** against the real library: `py exporters/common/test_python_client.py` (f64 / f32 meshes, extrusions, types, materials, psets, quantities, errors) |
| .NET hosts | `common/IfcNext.cs` | P/Invoke | **Tested** outside any host with .NET 8 against the real library (writer, errors, `OpsRecorder` → `replay_ops.py` → validate clean) |
| Revit | `revit/` | C#, Revit API (add-in, ribbon button) | **Compiles** against the Revit 2027 API (.NET 10); the csproj also targets 2025-2026 (.NET 8) and 2024 (net48). In-Revit run: see "Revit verification" below |
| Tekla Structures | `tekla/` | C#, Tekla Open API (exe) | **Compiles** against `Tekla.Structures.Model` 2024.0.0 (NuGet). Face triangulator (holes, concave faces) and grid levels **tested** by `tekla/TriangulatorTest` (15 cases). Not run inside Tekla (not installed here) |
| Blender | `blender/` | Python add-on (`bpy`) | **Tested** in Blender 5.3 without a window (`bpy` from PyPI) by `blender/test_in_blender.py`: classes, storeys, materials, properties, mirrored objects, modifiers, collection instances. The export dialog itself was not clicked |
| Rhino 8 | `rhino/` | Python 3 + RhinoCommon | **Untested** (Rhino not installed). Uses the tested Python client; run against a stand-in for the Rhino API only |
| SketchUp | `sketchup/` | Ruby extension (Fiddle) | **Untested** (SketchUp / Ruby not installed). Has its own Fiddle binding; note the Windows x64 by-value struct rule for `ifcnext_free` handled in the code |
| ArchiCAD | `archicad/` | Python, ArchiCAD JSON API (`pip install archicad`) | **Untested** (ArchiCAD not installed). The official JSON API has no element meshes: elements are written as bounding-box extrusions unless an OBJ 3D export with element GUIDs is supplied (`--obj`). Real meshes need a C++ add-on (ACAPI model access) or a GDL-side export; not written yet |

### Revit verification

Revit is verified in two halves so that no native code has to be loaded into a
running Revit session holding a user's model:

1. Inside Revit (read-only, transaction rolled back), the exporter's own code
   (`RevitIfcExport.Export`) runs against the open model with `OpsRecorder`,
   which records every writer operation and mesh. `py exporters/revit/verify_in_revit.py`
   builds that script (`IfcNext.cs` + `RevitIfcExport.cs` + `VerifyEntry.cs.txt`, which
   picks a few walls, doors, windows and floors).
2. Outside Revit, `py exporters/common/replay_ops.py revit_ops.ndjson out.ifc`
   replays the recording through the real writer, then
   `ifcnext validate` / `elements` / `convert` check the result.

Result of the run: see the bottom of this file.

## Mapping summary

| | Revit | Tekla | Blender | Rhino | SketchUp | ArchiCAD |
|---|---|---|---|---|---|---|
| Elements | model-category instances (top-level), rooms as `IfcSpace` | parts (beams, poly beams, plates) | mesh objects, and each instance (collection instances, geometry nodes, ...) | objects with Brep / mesh / extrusion / SubD, block instances (one element each) | top-level groups and components | all elements |
| Class | category table, `IfcExportAs` parameter | plate / beam / column by direction and name | `ifc_class` custom property | `ifc_class` user text, layer name | IFC classification, `ifc` attribute, tag | element type |
| Storeys | levels (`ProjectElevation`) | first grid's Z levels | export option, collections | `ifc_storeys` document text, top layers | `ifc`/`storeys` model attribute | home story |
| Geometry | `get_Geometry`, faces triangulated by Revit, one item per material | `GetSolid()` faces, ear clipping | evaluated mesh, one item per material slot | `Mesh.CreateFromBrep` | `Face#mesh` | bounding box or OBJ |
| Properties | parameters grouped by parameter group, `Pset_*Common` Reference / IsExternal, base quantities | profile, class, finish, weight, length | custom properties | user text | attribute dictionaries | element type / ID |
| GlobalId | `IfcGUID` parameter or `ExportUtils.GetExportId` (same as Revit's IFC exporter) | part GUID | stable key from the object name (an instance: the object that places it and the object it shows) | object id | `persistent_id` key | element GUID |
| Units | mm (configurable) | mm | m | document units | mm | m |

## Revit verification result

Not run yet: during this work the Revit session on the test machine never
answered (`revit_status` timed out six times over the session), so the
in-Revit half above is pending. What is verified: the add-in and the
verification script compile against the Revit 2027 API; the C# client, the
recorder and the replay were run for real outside Revit and the IFC validated.
To finish: `py exporters/revit/verify_in_revit.py revit_verify.cs`, run it in
Revit (transaction rolled back), replay, validate.
