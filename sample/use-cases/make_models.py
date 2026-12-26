"""Writes the example building in models/ (office, its MEP model, steel, rebar, a schedule,
a workshop with every kind of material, a cabin in feet, a file with mixed units).

    python make_models.py

The models are committed, so you only need this to change them. Every size is written here in
plain numbers: that is where the expected answers of the cases come from. Files in
models/buildingsmart and models/questions are not made by this script (see README.md).
"""
import hashlib
import os
import re

import ifcnext

HERE = os.path.dirname(os.path.abspath(__file__))
MODELS = os.path.join(HERE, "models")
OPTIONS = {"units": "mm", "seed": "2026", "timestamp": 1798243200, "author": "ifcnext samples", "organization": "ifcnext"}


def guid(key):
    """The same GlobalId on every run, for entities added as plain STEP lines."""
    digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$"
    n = int.from_bytes(hashlib.sha256(key.encode()).digest()[:16], "big")
    text = ""
    for _ in range(22):
        text = digits[n % 64] + text
        n //= 64
    return text


def add_lines(path, lines):
    """Adds STEP lines the writer has no operation for. `{0}`, `{1}`, ... are ids of the new lines."""
    with open(path, encoding="utf-8") as f:
        text = f.read()
    first = max(int(n) for n in re.findall(r"^#(\d+)=", text, re.M)) + 1
    ids = [f"#{first + k}" for k in range(len(lines))]
    new = "".join(f"{ids[k]}={line.format(*ids)};\n" for k, line in enumerate(lines))
    head, tail = text.rsplit("ENDSEC;", 1)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(head + new + "ENDSEC;" + tail)


def refs(ids):
    return "(" + ",".join(f"#{i}" for i in ids) + ")"


STOREYS = [("Ground floor", 0), ("Level 1", 3200), ("Level 2", 6400)]


def office(path):
    """12.3 x 8.3 m outside, three storeys. Walls 3.0 m high, slabs 0.2 m thick."""
    outer, inner = [], []
    with ifcnext.Writer(path, project="Office", building="Office", **OPTIONS) as w:
        w.material("Concrete C30/37", "#B0B0B0")
        w.material("Brick", "#B5563C")
        w.type("IfcWallType", "Exterior 300", predefined_type="SOLIDWALL")
        w.type("IfcWallType", "Interior 200", predefined_type="SOLIDWALL", material="Brick")
        w.type("IfcDoorType", "Door 900x2100", psets={"Pset_ManufacturerTypeInformation": {"Manufacturer": "Doors & Co"}})
        for n, (name, elevation) in enumerate(STOREYS):
            w.storey(name, elevation)
            w.slab(rect=[-150, -150, 12150, 8150], thickness=200, name=f"Slab {n}", material="Concrete C30/37", key=f"slab{n}")

            def wall(side, start, end, openings):
                rating = {"Pset_WallCommon": {"FireRating": "REI120"}}
                r = w.wall(start, end, 300, 3000, name=f"Wall {side} {n}", type="Exterior 300", external=True, load_bearing=True,
                           openings=openings, psets=rating, color="#D9D2C5", key=f"wall{side}{n}")
                outer.append(r["id"])

            def window(offset, k):
                return {"offset": offset, "width": 1500, "height": 1200, "sill": 900, "name": f"Window {n}{k}",
                        "fill": {"key": f"window{n}{k}", "color": "#88BBEE80"}}

            front = [window(2000, "a"), window(8500, "b")]
            if n == 0:
                front.append({"offset": 5000, "width": 1000, "height": 2100, "name": "Front door",
                              "fill": {"key": "front", "psets": {"Pset_DoorCommon": {"IsExternal": True, "FireRating": "EI30"}}}})
            wall("S", [-150, 0], [12150, 0], front)
            wall("N", [-150, 8000], [12150, 8000], [window(2000, "c"), window(8500, "d")])
            wall("W", [0, 150], [0, 7850], [])
            wall("E", [12000, 150], [12000, 7850], [])
            door = {"IsExternal": False}
            if n < 2:  # the door on Level 2 has no fire rating: a gap to find
                door["FireRating"] = "EI30"
            r = w.wall([7000, 150], [7000, 7850], 200, 3000, name=f"Wall I {n}", type="Interior 200", material="Brick", external=False,
                       psets={"Pset_WallCommon": {"FireRating": "EI60"}}, key=f"wallI{n}",
                       openings=[{"offset": 3000, "width": 900, "height": 2100, "name": f"Door {n}01",
                                  "fill": {"key": f"door{n}", "type": "Door 900x2100", "psets": {"Pset_DoorCommon": door}}}])
            inner.append(r["id"])
            w.space(rect=[150, 150, 6900, 7850], height=3000, name=f"{n}01", long_name="Open office", key=f"room{n}1")
            w.space(rect=[7100, 150, 11850, 7850], height=3000, name=f"{n}02", long_name="Meeting room", key=f"room{n}2")
            w.column([3500, 4000], 3000, width=300, depth=300, name=f"Column {n}", material="Concrete C30/37", key=f"column{n}")
            for d in range(n + 1):
                w.box("IfcFurniture", [500 + 2000 * d, 500, 0], [2100 + 2000 * d, 1300, 740], name=f"Desk {n}{d}", key=f"desk{n}{d}")
    # layers, classification and a zone: the writer has no operation for these
    add_lines(path, [
        "IFCMATERIAL('Render',$,$)", "IFCMATERIAL('Mineral wool',$,$)", "IFCMATERIAL('Concrete C30/37 wall',$,$)",
        "IFCMATERIALLAYER({0},20.,$,'Render',$,$,$)", "IFCMATERIALLAYER({1},100.,$,'Insulation',$,$,$)", "IFCMATERIALLAYER({2},180.,$,'Core',$,$,$)",
        "IFCMATERIALLAYERSET(({3},{4},{5}),'Exterior 300',$)", "IFCMATERIALLAYERSETUSAGE({6},.AXIS2.,.POSITIVE.,-150.,$)",
        f"IFCRELASSOCIATESMATERIAL('{guid('layers')}',$,$,$,{refs(outer)},{{7}})",
        "IFCCLASSIFICATION('NBS','2015',$,'Uniclass 2015',$,$,$)",
        "IFCCLASSIFICATIONREFERENCE($,'EF_25_10_25','External walls',{9},$,$)", "IFCCLASSIFICATIONREFERENCE($,'EF_25_10_40','Internal walls',{9},$,$)",
        f"IFCRELASSOCIATESCLASSIFICATION('{guid('class outer')}',$,$,$,{refs(outer)},{{10}})",
        f"IFCRELASSOCIATESCLASSIFICATION('{guid('class inner')}',$,$,$,{refs(inner)},{{11}})",
    ])


def office_v2(path, before):
    """The next issue of the office: one window gone, one rating changed, one column added."""
    with ifcnext.open(before) as m:
        ids = {r["name"]: r["id"] for r in m.elements(select=["id", "name"]) if r.get("name")}
    ifcnext.edit(before, [
        {"op": "delete_element", "id": ids["Window 1a"]},
        {"op": "set_property", "element": ids["Wall I 1"], "pset": "Pset_WallCommon", "name": "FireRating", "value": "EI90"},
        {"op": "column", "storey": "Level 1", "at": [9500, 4000], "width": 300, "depth": 300, "height": 3000, "name": "Column 1b",
         "material": "Concrete C30/37", "key": "column1b"},
    ], output=path, overwrite=True)


def mep(path):
    """A duct through the inner wall, a riser through two slabs, a pipe 30 mm off the north wall."""
    ids = {}
    with ifcnext.Writer(path, project="Office MEP", building="Office", **OPTIONS) as w:
        for name, elevation in STOREYS:
            w.storey(name, elevation)
        w.material("Copper", "#B87333")
        w.material("Galvanised steel", "#9FB4C7")

        def pipe(name, start, direction, length, radius, storey):
            along = {"origin": start, "z_axis": direction, "x_axis": [0, 0, 1] if direction[2] == 0 else [1, 0, 0]}
            r = w.element("IfcPipeSegment", name=name, storey=storey, material="Copper", key=name, placement=along,
                          extrusion={"profile": {"type": "circle", "radius": radius}, "depth": length},
                          quantities={"Qto_PipeSegmentBaseQuantities": {"Length": length}})
            ids[name] = r["id"]

        w.box("IfcDuctSegment", [1000, 1800, 2400], [11000, 2200, 2650], storey="Ground floor", name="Supply duct", material="Galvanised steel", key="duct",
              quantities={"Qto_DuctSegmentBaseQuantities": {"Length": 10000}})
        pipe("Riser", [6000, 7000, 100], [0, 0, 1], 8900, 50, "Ground floor")
        pipe("Branch A", [2000, 7770, 2500], [1, 0, 0], 4000, 50, "Ground floor")  # wall face at y = 7850
        pipe("Branch B", [6000, 7770, 2500], [1, 0, 0], 800, 50, "Ground floor")
        ids["Pump"] = w.box("IfcPump", [1400, 7600, 2400], [2000, 7840, 2600], storey="Ground floor", name="Pump", key="pump")["id"]
        w.box("IfcAirTerminal", [10800, 1800, 2350], [11200, 2200, 2400], storey="Ground floor", name="Diffuser", key="diffuser")
    order = ["Pump", "Branch A", "Branch B"]
    lines = [f"IFCDISTRIBUTIONSYSTEM('{guid('heating')}',$,'Heating',$,$,$,.HEATING.)",
             f"IFCRELASSIGNSTOGROUP('{guid('in heating')}',$,$,$,{refs(ids.values())},$,{{0}})"]
    for a, b in zip(order, order[1:]):  # an outlet of a, joined to an inlet of b
        k = len(lines)
        lines += [f"IFCDISTRIBUTIONPORT('{guid(a + ' out')}',$,'{a} out',$,$,$,$,.SOURCE.,.PIPE.,$)",
                  f"IFCDISTRIBUTIONPORT('{guid(b + ' in')}',$,'{b} in',$,$,$,$,.SINK.,.PIPE.,$)",
                  f"IFCRELNESTS('{guid(a + ' has out')}',$,$,$,#{ids[a]},({{{k}}}))",
                  f"IFCRELNESTS('{guid(b + ' has in')}',$,$,$,#{ids[b]},({{{k + 1}}}))",
                  f"IFCRELCONNECTSPORTS('{guid(a + b)}',$,$,$,{{{k}}},{{{k + 1}}},$)"]
    add_lines(path, lines)


def steel(path):
    """Two steel assemblies, each a beam (IPE 300, 42.2 kg/m) with two end plates (4.71 kg)."""
    parts = {}
    with ifcnext.Writer(path, project="Steel", building="Hall", **OPTIONS) as w:
        w.storey("Ground floor", 0)
        w.material("S355", "#7A8B99")
        for k, (mark, length) in enumerate([("B1", 6000), ("B2", 4000)]):
            y = 3000 * k
            beam = w.beam([0, y, 3000], [length, y, 3000], 150, 300, name="IPE300", tag=mark, material="S355", key=mark,
                          quantities={"Qto_BeamBaseQuantities": {"NetWeight": 42.2 * length / 1000}})
            parts[mark] = [beam["id"]]
            for end, x in enumerate([-20, length]):
                plate = w.box("IfcPlate", [x, y - 100, 2850], [x + 20, y + 100, 3150], name="PL20", tag=mark, material="S355", key=f"{mark}{end}",
                              quantities={"Qto_PlateBaseQuantities": {"NetWeight": 4.71}})
                parts[mark].append(plate["id"])
    lines = []
    for mark, ids in parts.items():
        lines += [f"IFCELEMENTASSEMBLY('{guid('assembly ' + mark)}',$,'{mark}',$,$,$,$,'{mark}',.FACTORY.,.NOTDEFINED.)",
                  f"IFCRELAGGREGATES('{guid('parts ' + mark)}',$,$,$,{{{len(lines)}}},{refs(ids)})"]
    with open(path, encoding="utf-8") as f:
        text = f.read()
    # parts belong to their assembly, and only the assembly to the storey
    storey = re.search(r"IFCRELCONTAINEDINSPATIALSTRUCTURE\([^;]*,(#\d+)\);", text).group(1)
    text = re.sub(r"^#\d+=IFCRELCONTAINEDINSPATIALSTRUCTURE\([^;]*;\n", "", text, flags=re.M)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    lines.append(f"IFCRELCONTAINEDINSPATIALSTRUCTURE('{guid('on storey')}',$,$,$,({{0}},{{2}}),{storey})")
    add_lines(path, lines)


def rebar(path):
    """Bars of 16 and 12 mm. One entity stands for a group of 4 bars, as Tekla Structures writes it."""
    with ifcnext.Writer(path, project="Rebar", building="Foundation", **OPTIONS) as w:
        w.storey("Foundation", 0)
        for name, d, length, count, z in [("Bottom bars", 16, 6000, 4, 50), ("Top bar", 12, 6000, 1, 450)]:
            meshes = [{"profile": {"type": "circle", "radius": d / 2}, "depth": length,
                       "position": {"origin": [0, 200 * k, z], "z_axis": [1, 0, 0], "x_axis": [0, 0, 1]}} for k in range(count)]
            one = round(7850 * 3.141592653589793 * (d / 2000) ** 2 * length / 1000, 3)  # kg of one bar
            w.element("IfcReinforcingBar", name=name, key=name, extrusions=meshes, color="#884422",
                      attributes={"NominalDiameter": d, "BarLength": length, "SteelGrade": "B500B"},
                      quantities={"Qto_ReinforcingElementBaseQuantities": {"Count": {"type": "count", "value": count}, "Weight": one}})


def schedule(path):
    """Three tasks for the ground floor of a small building, each after the one before."""
    walls, slab = [], None
    with ifcnext.Writer(path, project="Schedule", building="Garage", **OPTIONS) as w:
        w.storey("Ground floor", 0)
        slab = w.slab(rect=[0, 0, 6000, 4000], thickness=200, name="Floor", key="floor")["id"]
        for k, (a, b) in enumerate([([0, 0], [6000, 0]), ([0, 4000], [6000, 4000])]):
            walls.append(w.wall(a, b, 200, 2500, name=f"Garage wall {k}", key=f"gw{k}")["id"])
        roof = w.slab(rect=[0, 0, 6000, 4000], thickness=150, elevation=2650, ifc_class="IfcRoof", name="Roof", key="roof")["id"]
    tasks = [("Pour floor", "2027-03-01", "2027-03-03", 3, [slab]), ("Build walls", "2027-03-04", "2027-03-10", 5, walls),
             ("Place roof", "2027-03-11", "2027-03-12", 2, [roof])]
    lines = [f"IFCWORKSCHEDULE('{guid('plan')}',$,'Construction',$,$,'1','2027-01-01T00:00:00',$,$,$,$,'2027-03-01T08:00:00','2027-03-12T17:00:00',.PLANNED.)"]
    at = []
    for name, start, finish, days, products in tasks:
        k = len(lines)
        at.append(k + 1)
        lines += [f"IFCTASKTIME($,$,$,.WORKTIME.,'P{days}D','{start}T08:00:00','{finish}T17:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$)",
                  f"IFCTASK('{guid(name)}',$,'{name}',$,$,'T{len(at)}',$,$,$,.F.,$,{{{k}}},.CONSTRUCTION.)",
                  *[f"IFCRELASSIGNSTOPRODUCT('{guid(f'{name} {p}')}',$,$,$,({{{k + 1}}}),$,#{p})" for p in products]]
    lines.append(f"IFCRELASSIGNSTOCONTROL('{guid('tasks')}',$,$,$,({','.join('{%d}' % k for k in at)}),$,{{0}})")
    for n, (a, b) in enumerate(zip(at, at[1:])):
        lines.append(f"IFCRELSEQUENCE('{guid(f'sequence {n}')}',$,$,$,{{{a}}},{{{b}}},$,.FINISH_START.,$)")
    add_lines(path, lines)


def workshop(path):
    """One room of 6 x 4 m that has every kind of material IFC knows: layers with an air gap, constituents, a profile, a list, none."""
    with ifcnext.Writer(path, project="Workshop", building="Workshop", **OPTIONS) as w:
        w.storey("Ground floor", 0)
        for name in ["Brick", "Mineral wool", "Timber", "Glass", "Steel S355", "Concrete C25/30"]:
            w.material(name)
        w.type("IfcWallType", "Cavity wall 300", predefined_type="SOLIDWALL", key="cavity")
        for k, y in enumerate([0, 4300]):
            w.wall([0, y], [6000, y], 300, 3000, name=f"Cavity wall {k}", type="Cavity wall 300", external=True, key=f"cavity{k}")
        w.slab(rect=[0, 150, 6000, 4150], thickness=200, name="Floor", material="Concrete C25/30", key="floor")
        roof = w.slab(rect=[0, 150, 6000, 4150], thickness=250, elevation=3000, name="Roof", key="roof")["id"]
        post = w.column([3000, 2000], 3000, width=200, depth=200, name="Post", key="post")["id"]
        window = w.box("IfcWindow", [7000, 0, 900], [8500, 100, 2100], name="Window", key="window")["id"]
        w.box("IfcFurniture", [500, 500, 0], [2500, 1300, 900], name="Workbench", key="bench")
    with ifcnext.open(path) as m:
        cavity = next(m.elements(types=["IfcWallType"], select=["id"]))["id"]
        ids = {e["args"][0]: e["id"] for e in m.entities("IfcMaterial")}
    brick, wool, timber, glass, steel_, concrete = (f"#{ids[n]}" for n in ["Brick", "Mineral wool", "Timber", "Glass", "Steel S355", "Concrete C25/30"])
    lines = [
        f"IFCMATERIALLAYER({brick},100.,$,'Outer leaf',$,$,$)", "IFCMATERIALLAYER($,50.,.T.,'Air gap',$,$,$)",
        f"IFCMATERIALLAYER({wool},100.,$,'Insulation',$,$,$)", f"IFCMATERIALLAYER({brick},50.,$,'Inner leaf',$,$,$)",
        "IFCMATERIALLAYERSET(({0},{1},{2},{3}),'Cavity wall 300',$)",
        f"IFCRELASSOCIATESMATERIAL('{guid('cavity layers')}',$,$,$,(#{cavity}),{{4}})",
        f"IFCMATERIALCONSTITUENT('Frame',$,{timber},0.2,'Framing')", f"IFCMATERIALCONSTITUENT('Glazing',$,{glass},0.8,'Glazing')",
        "IFCMATERIALCONSTITUENTSET('Window',$,({6},{7}))", f"IFCRELASSOCIATESMATERIAL('{guid('window parts')}',$,$,$,(#{window}),{{8}})",
        "IFCRECTANGLEPROFILEDEF(.AREA.,'200x200',$,200.,200.)", f"IFCMATERIALPROFILE('200x200',$,{steel_},{{10}},$,$)",
        "IFCMATERIALPROFILESET('Post',$,({11}),$)", f"IFCRELASSOCIATESMATERIAL('{guid('post profile')}',$,$,$,(#{post}),{{12}})",
        f"IFCMATERIALLIST(({timber},{wool}))", f"IFCRELASSOCIATESMATERIAL('{guid('roof list')}',$,$,$,(#{roof}),{{14}})",
    ]
    for material, density in [(brick, 1800), (wool, 40), (steel_, 7850), (concrete, 2400)]:
        lines += [f"IFCPROPERTYSINGLEVALUE('MassDensity',$,IFCMASSDENSITYMEASURE({density}.),$)",
                  f"IFCMATERIALPROPERTIES('Pset_MaterialCommon',$,({{{len(lines)}}}),{material})"]
    add_lines(path, lines)


def cabin(path):
    """A cabin of 20 x 12 feet: every number in the file is in feet, square feet or cubic feet."""
    sizes = {}
    with ifcnext.Writer(path, project="Cabin", building="Cabin", **{**OPTIONS, "units": "ft"}) as w:
        w.storey("Ground floor", 0)
        w.material("Timber")
        w.material("Concrete C25/30")
        for k, y in enumerate([0, 12]):
            r = w.wall([0, y], [20, y], 0.5, 9, name=f"Cabin wall {k}", external=True, material="Timber", key=f"cabin{k}")
            sizes[r["id"]] = "Qto_WallBaseQuantities", {"GrossSideArea": 180, "NetSideArea": 180, "GrossVolume": 90, "NetVolume": 90}
        r = w.slab(rect=[0, 0, 20, 12], thickness=0.75, name="Cabin floor", material="Concrete C25/30", key="cabinfloor")
        sizes[r["id"]] = "Qto_SlabBaseQuantities", {"GrossArea": 240, "NetArea": 240, "GrossVolume": 180, "NetVolume": 180}
    # the writer gives areas and volumes in metric units: declare feet, then write the numbers in feet
    add_lines(path, [
        "IFCDIMENSIONALEXPONENTS(2,0,0,0,0,0,0)", "IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE. )",
        "IFCMEASUREWITHUNIT(IFCAREAMEASURE(0.09290304),{1})", "IFCDIMENSIONALEXPONENTS(3,0,0,0,0,0,0)",
        "IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE. )", "IFCMEASUREWITHUNIT(IFCVOLUMEMEASURE(0.028316846592),{4})",
    ])
    with open(path, encoding="utf-8") as f:
        text = f.read()
    ids = [int(n) for n in re.findall(r"^#(\d+)=", text, re.M)][-6:]
    text = text.replace("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)", f"IFCCONVERSIONBASEDUNIT(#{ids[0]},.AREAUNIT.,'SQUARE FOOT',#{ids[2]})")
    text = text.replace("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)", f"IFCCONVERSIONBASEDUNIT(#{ids[3]},.VOLUMEUNIT.,'CUBIC FOOT',#{ids[5]})")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text.replace("METRE. )", "METRE.)"))
    ifcnext.edit(path, [{"op": "set_quantity", "element": i, "qto": name, "quantities": q} for i, (name, q) in sizes.items()])


def mixed(path):
    """A model in millimetres where some quantities have a unit of their own, as several exporters write them."""
    with ifcnext.Writer(path, project="Mixed units", building="Shed", **OPTIONS) as w:
        w.storey("Ground floor", 0)
        door = w.box("IfcDoor", [0, 0, 0], [900, 100, 2100], name="Door in metres", key="mixdoor")["id"]
        slab = w.box("IfcSlab", [0, 0, -200], [6000, 4000, 0], name="Slab in cubic feet", key="mixslab")["id"]
        w.box("IfcSlab", [7000, 0, -200], [13000, 4000, 0], name="Slab in cubic metres", key="mixslab2", quantities={"Qto_SlabBaseQuantities": {"NetVolume": 4.8}})
        w.box("IfcDoor", [2000, 0, 0], [2800, 100, 2100], name="Door in millimetres", key="mixdoor2", quantities={"Qto_DoorBaseQuantities": {"Width": 800, "Height": 2100}})
    add_lines(path, [
        "IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)", "IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)",
        "IFCDIMENSIONALEXPONENTS(3,0,0,0,0,0,0)", "IFCMEASUREWITHUNIT(IFCVOLUMEMEASURE(0.028316846592),{1})",
        "IFCCONVERSIONBASEDUNIT({2},.VOLUMEUNIT.,'cubic foot',{3})",
        "IFCQUANTITYLENGTH('Width',$,{0},0.9,$)", "IFCQUANTITYLENGTH('Height',$,{0},2.1,$)",
        f"IFCELEMENTQUANTITY('{guid('door qto')}',$,'Qto_DoorBaseQuantities',$,$,({{5}},{{6}}))",
        f"IFCRELDEFINESBYPROPERTIES('{guid('door has qto')}',$,$,$,(#{door}),{{7}})",
        "IFCQUANTITYVOLUME('NetVolume',$,{4},169.51040,$)",
        f"IFCELEMENTQUANTITY('{guid('slab qto')}',$,'Qto_SlabBaseQuantities',$,$,({{9}}))",
        f"IFCRELDEFINESBYPROPERTIES('{guid('slab has qto')}',$,$,$,(#{slab}),{{10}})",
    ])


if __name__ == "__main__":
    def at(name):
        return os.path.join(MODELS, name)

    office(at("office.ifc"))
    office_v2(at("office-v2.ifc"), at("office.ifc"))
    mep(at("mep.ifc"))
    steel(at("steel.ifc"))
    rebar(at("rebar.ifc"))
    schedule(at("schedule.ifc"))
    workshop(at("workshop.ifc"))
    cabin(at("cabin.ifc"))
    mixed(at("mixed-units.ifc"))
    for name in sorted(os.listdir(MODELS)):
        if name.endswith(".ifc"):
            print(name, os.path.getsize(at(name)))
