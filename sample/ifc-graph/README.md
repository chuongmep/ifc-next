# IFC relationships you can read (Python)

Reads an IFC model's relationships with the ifcnext Python SDK, keeps them as a
[networkx](https://networkx.org) graph, and draws them as one HTML page with
[plotly](https://plotly.com/python/). The page answers questions instead of showing every
relationship at once:

| View | Question it answers | Relationships behind it |
|---|---|---|
| Relationship health | What is missing a storey, a type, a material, a join, a host wall? | all of the below |
| Floor plan graph | How do the walls of a storey join, and which wall holds each door and window? | IfcRelConnectsPathElements, IfcRelVoidsElement + IfcRelFillsElement |
| Sunburst | What is on each storey? | IfcRelContainedInSpatialStructure, IfcRelDefinesByType |
| Sankey | What is each storey made of? | IfcRelAssociatesMaterial (on the element, else on its type) |

In the floor plan the walls are the graph's nodes, placed where they are in the model;
the edges are wall joins and door/window hosting. A wall that joins nothing or a door in no
wall is red: usually a modelling gap.

```
pip install -r requirements.txt
python ifc_dashboard.py model.ifc         # -> out/model.dashboard.html (one file, works offline)
python ifc_graph.py model.ifc --hosts     # the graph as GraphML (Gephi, yEd) and JSON (D3, Neo4j)
python queries.py model.ifc               # questions answered in code with networkx
```

## How the data is read

| Data | SDK call |
|---|---|
| elements, storeys, types, groups | `Model.elements(select=["id", "guid", "type", "name", "storey"])` |
| relationships | `Model.entities("IfcRel...")`: raw STEP attributes, `ifc_graph.py` knows which one is the source and which the target |
| materials, classifications, storey elevations | `Model.get(ids)`, raw attributes |
| positions (plan) | `Model.convert_bytes("glb")`: each glTF node carries the element's id; its min/max is the bounding box, and a wall's vertices give its axis |

Material nodes are merged by name (Revit writes one material usage per element).
Georeferenced models are drawn from a local origin (the model's lowest x and y).

Tried on the models in `models/`: `revit/snowdon.ifc` (117 MB, 6,741 elements, 18 storeys),
`revit/rac.ifc` and `apartment/CanHo_1PN.ifc`, each in a few seconds. The page embeds
plotly.js, so it is about 5 MB whatever the model.

Needs ifcnext 0.4.0 (for `convert_bytes`). Until it is on PyPI, use the build from this
repository: set `IFCNEXT_LIB` to `target/release/ifcnext.dll` (or `.so`, `.dylib`) and put
`bindings/python` on `PYTHONPATH`.
