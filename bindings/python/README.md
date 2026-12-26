# ifcnext for Python

Fast, low-memory reading, querying and writing of IFC (BIM) files. One wheel per platform
with the native library inside (Windows, Linux, macOS; x64 and ARM64): no compiler, no other
package. Python 3.9+, including notebooks, Blender, FreeCAD and Dynamo CPython.

```
pip install ifcnext
```

## Open a model

```python
import ifcnext

with ifcnext.open("model.ifc") as m:
    print(m.info()["schema"])                  # IFC4
    print(m.count(types=["IfcWall"]))          # 1
```

The file is memory-mapped and indexed once; `count` is answered from the index.

## Properties: values only

Select properties as `"Pset.Property"` fields. Values come back as plain Python values
(`str`, `int`, `float`, `bool`), in the file's units:

```python
fields = ["Pset_WallCommon.IsExternal", "Pset_WallCommon.FireRating", "Qto_WallBaseQuantities.Length"]

for w in m.elements(types=["IfcWall"], select=["name", "storey", *fields]):
    print(w["name"], w["storey"], w["Pset_WallCommon.FireRating"], w["Qto_WallBaseQuantities.Length"])
# Wall 'A' Level 1 REI60 4000
```

## Properties with their units

`m.units(fields)` tells what each field measures in: the project's unit for that
kind of value (a value with a unit of its own is converted to it). Text, booleans and counts have none.

```python
unit = m.units(fields)["fields"]               # {"Qto_WallBaseQuantities.Length": "mm"}

for w in m.elements(types=["IfcWall"], select=["name", *fields]):
    for f in fields:
        print(f"{f} = {w[f]} {unit.get(f, '')}".rstrip())
# Pset_WallCommon.IsExternal = True
# Pset_WallCommon.FireRating = REI60
# Qto_WallBaseQuantities.Length = 4000 mm

print(m.units()["project"])                    # {'LENGTHUNIT': 'mm', 'PLANEANGLEUNIT': 'rad'}
```

## Every property of an element

`select=["props"]` returns all property and quantity sets, type values merged under the
occurrence's own:

```python
wall = next(m.elements(types=["IfcWall"], select=["name", "props"]))
for pset, props in wall["props"].items():
    print(pset, props)
# Pset_WallCommon {'IsExternal': True, 'FireRating': 'REI60'}
# Qto_WallBaseQuantities {'Length': 4000}

# ... and with units
names = [f"{s}.{p}" for s, props in wall["props"].items() for p in props]
unit = m.units(names)["fields"]
for s, props in wall["props"].items():
    for p, v in props.items():
        print(f"{s}.{p} = {v} {unit.get(f'{s}.{p}', '')}".rstrip())
```

## Filter, count and group

```python
m.count(types=["IfcWall"], where=["Pset_WallCommon.IsExternal=true"])       # 1
m.elements(types=["IfcWall"], where=["Qto_WallBaseQuantities.Length>3000", "storey=Level 1"])
m.group(by=["storey"], types=["IfcWall", "IfcSlab"], sum=["Qto_WallBaseQuantities.NetVolume"])
```

Filters are `FIELD OP VALUE` with `= != > >= < <= ~` (`~` contains); all must match.

## Create a file

```python
with ifcnext.Writer("flat.ifc", units="mm", project="Flat") as w:
    w.storey("Level 1")
    w.wall([0, 0], [6000, 0], thickness=200, height=3000, external=True, openings=[
        {"offset": 800, "width": 900, "height": 2100},                  # a door
        {"offset": 3000, "width": 1200, "height": 1200, "sill": 900},   # a window
    ])
    w.slab(200, rect=[0, 0, 6000, 4000])

with ifcnext.open("flat.ifc") as m:
    print(m.count(types=["IfcDoor"]), m.count(types=["IfcWindow"]))    # 1 1
```

Edit an existing file with `ifcnext.Editor`, find clashes with `ifcnext.clash`.

## Links

- Documentation: https://ifcnext.org/docs/sdk-python
- Source and issues: https://github.com/chuongmep/ifc-next

License: LGPL-3.0-or-later (COPYING.LESSER and COPYING). The licenses of the third-party
code in the native library are in THIRD-PARTY-LICENSES.txt.
