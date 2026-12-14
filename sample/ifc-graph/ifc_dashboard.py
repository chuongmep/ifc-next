"""IFC model -> one HTML page that shows its relationships in a way people can read:

  * floor plan graph: per storey, walls are nodes and their joins (IfcRelConnectsPathElements)
    are edges, drawn where the walls really are; doors and windows sit on the wall that
    hosts them (IfcRelVoidsElement + IfcRelFillsElement). Unjoined walls and doors or
    windows without a host wall are red: the relationships double as a model check.
  * sunburst: storey > class > type (IfcRelContainedInSpatialStructure, IfcRelDefinesByType).
  * sankey: storey -> class -> material (IfcRelAssociatesMaterial, on the element or its type).
  * relationship health: what is missing a storey, a type, a material, a join, a host.

usage:
    python ifc_dashboard.py model.ifc [--out out/]      # -> out/<model>.dashboard.html

The page is one file with plotly.js inside: it opens offline and can be mailed.
"""
from __future__ import annotations

import argparse
import html
import json
import math
import struct
from collections import Counter, defaultdict
from pathlib import Path

import plotly.graph_objects as go
import plotly.offline

import ifcnext
from ifc_graph import build

WALLS = {"IFCWALL", "IFCWALLSTANDARDCASE", "IFCWALLELEMENTEDCASE"}
OPENINGS = {"IFCDOOR": "door", "IFCWINDOW": "window"}
NOT_PHYSICAL = {"IFCGRID", "IFCANNOTATION", "IFCVIRTUALELEMENT", "IFCOPENINGELEMENT"}

NAMES = {  # upper-case IFC type -> short name for people
    "IFCWALL": "Wall", "IFCWALLSTANDARDCASE": "Wall", "IFCWALLELEMENTEDCASE": "Wall", "IFCCURTAINWALL": "Curtain wall",
    "IFCDOOR": "Door", "IFCWINDOW": "Window", "IFCSLAB": "Slab", "IFCROOF": "Roof", "IFCCOLUMN": "Column",
    "IFCBEAM": "Beam", "IFCMEMBER": "Member", "IFCPLATE": "Plate", "IFCSTAIR": "Stair", "IFCSTAIRFLIGHT": "Stair flight",
    "IFCRAMP": "Ramp", "IFCRAILING": "Railing", "IFCCOVERING": "Covering", "IFCFOOTING": "Footing", "IFCPILE": "Pile",
    "IFCFURNISHINGELEMENT": "Furniture", "IFCFURNITURE": "Furniture", "IFCBUILDINGELEMENTPROXY": "Proxy",
    "IFCFLOWTERMINAL": "Flow terminal", "IFCFLOWSEGMENT": "Flow segment", "IFCFLOWFITTING": "Flow fitting",
    "IFCPIPESEGMENT": "Pipe", "IFCPIPEFITTING": "Pipe fitting", "IFCDUCTSEGMENT": "Duct", "IFCDUCTFITTING": "Duct fitting",
    "IFCSANITARYTERMINAL": "Sanitary", "IFCLIGHTFIXTURE": "Light", "IFCSPACE": "Space", "IFCSITE": "Site",
    "IFCBUILDING": "Building", "IFCBUILDINGSTOREY": "Storey", "IFCDISTRIBUTIONELEMENT": "Distribution element",
    "IFCDISTRIBUTIONCONTROLELEMENT": "Control element", "IFCFLOWCONTROLLER": "Flow controller",
    "IFCENERGYCONVERSIONDEVICE": "Energy device", "IFCFLOWMOVINGDEVICE": "Pump / fan", "IFCTRANSPORTELEMENT": "Transport",
}
INK, MUTED, GRID = "#1f2937", "#9ca3af", "#e5e7eb"
TEAL, RED, ORANGE, BLUE, SLATE = "#0f766e", "#dc2626", "#ea580c", "#2563eb", "#334155"


def pretty(t: str) -> str:
    return NAMES.get(t, t[3:].capitalize() if t.startswith("IFC") else t)


def esc(s) -> str:
    return html.escape(str(s or ""))


# ----------------------------------------------------------------- geometry
#
# The SDK has no "bounding box" or "placement" operation yet, so positions come from the
# 3D export: `convert_bytes("glb")` writes one node per product with its STEP id in
# `extras`, in world coordinates (metres), and glTF stores each mesh's min/max. For walls
# the vertices are read too, to find the wall's axis (works for walls at any angle).
def geometry(m: ifcnext.Model) -> dict[int, dict]:
    data, _ = m.convert_bytes("glb", y_up=False, exclude=["IfcOpeningElement"])
    n = struct.unpack_from("<I", data, 12)[0]
    gltf = json.loads(data[20:20 + n])
    binary = 20 + n + 8
    out: dict[int, dict] = {}
    for node in gltf.get("nodes", []):
        extras, mesh = node.get("extras") or {}, node.get("mesh")
        if "id" not in extras or mesh is None:
            continue
        tx, ty, tz = node.get("translation", (0, 0, 0))
        lo, hi = [math.inf] * 3, [-math.inf] * 3
        points: list[tuple[float, float]] = []
        for prim in gltf["meshes"][mesh]["primitives"]:
            acc = gltf["accessors"][prim["attributes"]["POSITION"]]
            lo = [min(a, b + t) for a, b, t in zip(lo, acc["min"], (tx, ty, tz))]
            hi = [max(a, b + t) for a, b, t in zip(hi, acc["max"], (tx, ty, tz))]
            if extras.get("type") in WALLS:
                bv = gltf["bufferViews"][acc["bufferView"]]
                start = binary + bv.get("byteOffset", 0) + acc.get("byteOffset", 0)
                stride = bv.get("byteStride", 12)
                points += [(x + tx, y + ty) for x, y in
                           (struct.unpack_from("<2f", data, start + i * stride) for i in range(acc["count"]))]
        g = {"min": lo, "max": hi}
        if points:
            g["axis"] = wall_axis(points)
        out[extras["id"]] = g
    return out


def wall_axis(pts: list[tuple[float, float]]):
    """The centre line of a wall seen from above: the main direction of its vertices."""
    cx = sum(p[0] for p in pts) / len(pts)
    cy = sum(p[1] for p in pts) / len(pts)
    sxx = sum((p[0] - cx) ** 2 for p in pts)
    syy = sum((p[1] - cy) ** 2 for p in pts)
    sxy = sum((p[0] - cx) * (p[1] - cy) for p in pts)
    a = 0.5 * math.atan2(2 * sxy, sxx - syy)
    ux, uy = math.cos(a), math.sin(a)
    t = [(p[0] - cx) * ux + (p[1] - cy) * uy for p in pts]
    s = [-(p[0] - cx) * uy + (p[1] - cy) * ux for p in pts]
    mid = (min(s) + max(s)) / 2
    ox, oy = cx - uy * mid, cy + ux * mid
    return (ox + ux * min(t), oy + uy * min(t)), (ox + ux * max(t), oy + uy * max(t))


def storey_elevations(m: ifcnext.Model, ids: list[int]) -> dict[int, float]:
    """IfcBuildingStorey.Elevation (attribute 9 in IFC2X3, IFC4 and IFC4X3)."""
    out = {}
    for rec in m.get(ids) if ids else []:
        if rec and len(rec["args"]) > 9 and isinstance(rec["args"][9], (int, float)):
            out[rec["id"]] = float(rec["args"][9])
    return out


# --------------------------------------------------------------------- facts
def facts(path: str) -> dict:
    g = build(path, hosts=True)
    with ifcnext.open(path) as m:
        geo = geometry(m)
        if geo:  # georeferenced models sit kilometres away: draw them from a local origin
            ox = min(b["min"][0] for b in geo.values())
            oy = min(b["min"][1] for b in geo.values())
            for b in geo.values():
                b["min"] = [b["min"][0] - ox, b["min"][1] - oy, b["min"][2]]
                b["max"] = [b["max"][0] - ox, b["max"][1] - oy, b["max"][2]]
                if "axis" in b:
                    b["axis"] = tuple((x - ox, y - oy) for x, y in b["axis"])
        storeys = {d["name"]: n for n, d in g.nodes(data=True) if d["ifc_type"] == "IFCBUILDINGSTOREY"}
        elev = storey_elevations(m, list(storeys.values()))

    def targets(n, rel):
        return [v for _, v, k in g.out_edges(n, keys=True) if k == rel]

    elements = {}
    for n, d in g.nodes(data=True):
        if d["category"] not in ("element", "door/window") or d["ifc_type"] in NOT_PHYSICAL:
            continue
        types = targets(n, "type")
        mats = targets(n, "material") or [v for t in types for v in targets(t, "material")]
        elements[n] = {
            "name": d["name"] or pretty(d["ifc_type"]), "ifc": d["ifc_type"], "cls": pretty(d["ifc_type"]),
            "storey": d["storey"], "type": g.nodes[types[0]]["label"] if types else None,
            "material": g.nodes[mats[0]]["label"] if mats else None, "geo": geo.get(n),
        }
    joins = defaultdict(set)
    for u, v, k in g.edges(keys=True):
        if k == "connects" and u in elements and v in elements:
            joins[u].add(v)
            joins[v].add(u)
    host = {v: u for u, v, k in g.edges(keys=True) if k == "hosts"}
    order = sorted({e["storey"] for e in elements.values() if e["storey"]},
                   key=lambda s: (elev.get(storeys.get(s), math.inf), s))
    return {"graph": g, "elements": elements, "joins": joins, "host": host, "storeys": order,
            "has_joins": any(k == "connects" for *_, k in g.edges(keys=True)),
            "has_hosts": bool(host) or any(d["ifc_type"] == "IFCOPENINGELEMENT" for _, d in g.nodes(data=True))}


# -------------------------------------------------------------- floor plan
def plan(f: dict) -> go.Figure:
    els, joins, host = f["elements"], f["joins"], f["host"]
    fig = go.Figure()
    per_storey: list[list[int]] = []  # trace indexes of each storey

    def mid(e):
        (x1, y1), (x2, y2) = e["geo"]["axis"]
        return (x1 + x2) / 2, (y1 + y2) / 2

    def centre(e):
        lo, hi = e["geo"]["min"], e["geo"]["max"]
        return (lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2

    for s in f["storeys"]:
        on = {i: e for i, e in els.items() if e["storey"] == s and e["geo"]}
        walls = {i: e for i, e in on.items() if e["ifc"] in WALLS and "axis" in e["geo"]}
        first = len(fig.data)

        # context: slab outlines and every other element as a faint dot
        xs, ys = [], []
        for e in on.values():
            if e["ifc"] == "IFCSLAB":
                lo, hi = e["geo"]["min"], e["geo"]["max"]
                xs += [lo[0], hi[0], hi[0], lo[0], lo[0], None]
                ys += [lo[1], lo[1], hi[1], hi[1], lo[1], None]
        fig.add_trace(go.Scatter(x=xs, y=ys, mode="lines", line=dict(color=GRID, width=1), name="Slab outline",
                                 hoverinfo="skip"))
        other = [e for e in on.values() if e["ifc"] not in WALLS and e["ifc"] not in OPENINGS and e["ifc"] != "IFCSLAB"]
        fig.add_trace(go.Scatter(x=[centre(e)[0] for e in other], y=[centre(e)[1] for e in other], mode="markers",
                                 marker=dict(size=5, color=MUTED, opacity=0.45), name="Other elements",
                                 text=[f"{esc(e['name'])}<br>{e['cls']}" for e in other], hoverinfo="text"))

        # walls drawn as their centre lines: joined in slate, unjoined in red
        for label, color, pick in (("Wall", SLATE, lambda i: joins[i] or not f["has_joins"]),
                                   ("Wall without joins", RED, lambda i: not joins[i] and f["has_joins"])):
            xs, ys = [], []
            for i, e in walls.items():
                if pick(i):
                    (x1, y1), (x2, y2) = e["geo"]["axis"]
                    xs += [x1, x2, None]
                    ys += [y1, y2, None]
            fig.add_trace(go.Scatter(x=xs, y=ys, mode="lines", line=dict(color=color, width=5), name=label,
                                     hoverinfo="skip", opacity=0.8))

        # graph edges: wall -joins- wall, wall -hosts- door/window
        xs, ys = [], []
        for i in walls:
            for j in joins[i]:
                if j in walls and i < j:
                    (ax, ay), (bx, by) = mid(walls[i]), mid(walls[j])
                    xs += [ax, bx, None]
                    ys += [ay, by, None]
        fig.add_trace(go.Scatter(x=xs, y=ys, mode="lines", line=dict(color=TEAL, width=1.2, dash="dot"),
                                 name="Join (IfcRelConnectsPathElements)", hoverinfo="skip"))
        xs, ys = [], []
        for i, e in on.items():
            w = host.get(i)
            if e["ifc"] in OPENINGS and w in walls:
                (ax, ay), (bx, by) = centre(e), mid(walls[w])
                xs += [ax, bx, None]
                ys += [ay, by, None]
        fig.add_trace(go.Scatter(x=xs, y=ys, mode="lines", line=dict(color=ORANGE, width=1), name="Hosted by (voids + fills)",
                                 hoverinfo="skip"))

        # graph nodes: walls sized by how many walls they join
        ids = list(walls)
        fig.add_trace(go.Scatter(
            x=[mid(walls[i])[0] for i in ids], y=[mid(walls[i])[1] for i in ids], mode="markers", name="Wall (node)",
            marker=dict(size=[7 + 2.5 * len(joins[i]) for i in ids], line=dict(color="white", width=1.5),
                        color=[TEAL if joins[i] or not f["has_joins"] else RED for i in ids]),
            text=[wall_hover(i, walls[i], f) for i in ids], hoverinfo="text"))
        for kind, color, symbol, hosted in (("door", ORANGE, "diamond", True), ("window", BLUE, "square", True),
                                            ("door", RED, "diamond", False), ("window", RED, "square", False)):
            pick = [i for i, e in on.items() if OPENINGS.get(e["ifc"]) == kind
                    and (i in host or not f["has_hosts"]) == hosted]
            fig.add_trace(go.Scatter(
                x=[centre(on[i])[0] for i in pick], y=[centre(on[i])[1] for i in pick], mode="markers",
                name=kind.capitalize() + ("s" if hosted else " without a wall"),
                marker=dict(symbol=symbol, size=10, color=color, line=dict(color="white", width=1)),
                text=[f"<b>{esc(on[i]['name'])}</b><br>{kind}<br>"
                      + (f"in wall: {esc(els[host[i]]['name'])}" if i in host else "<b>no host wall</b>") for i in pick],
                hoverinfo="text"))
        per_storey.append(list(range(first, len(fig.data))))

    def counts(s):
        on = [i for i, e in els.items() if e["storey"] == s]
        return sum(els[i]["ifc"] in WALLS for i in on), sum(els[i]["ifc"] in OPENINGS for i in on)

    n = len(fig.data)
    shown = max(range(len(per_storey)), key=lambda k: counts(f["storeys"][k]), default=0)  # the busiest storey
    for k, idx in enumerate(per_storey):
        for t in idx:
            fig.data[t].visible = k == shown
            fig.data[t].showlegend = k == shown

    buttons = []
    for k, (s, idx) in enumerate(zip(f["storeys"], per_storey)):
        vis = [t in idx for t in range(n)]
        w, o = counts(s)
        buttons.append(dict(label=f"{s}  ({w} walls, {o} doors/windows)", method="update",
                            args=[{"visible": vis, "showlegend": vis}]))
    fig.update_layout(
        updatemenus=[dict(buttons=buttons, active=shown, x=0, y=1.12, xanchor="left", yanchor="top", bgcolor="white",
                          bordercolor=GRID, font=dict(size=13))] if buttons else [],
        xaxis=dict(title="x (m)", gridcolor="#f3f4f6", zeroline=False),
        yaxis=dict(title="y (m)", gridcolor="#f3f4f6", zeroline=False, scaleanchor="x", scaleratio=1),
        plot_bgcolor="white", paper_bgcolor="white", height=720, margin=dict(l=50, r=20, t=70, b=40),
        legend=dict(orientation="v", x=1.01, y=1, bgcolor="rgba(255,255,255,0.9)"), hoverlabel=dict(bgcolor="white"),
        font=dict(family="Inter, Segoe UI, sans-serif", color=INK))
    return fig


def wall_hover(i, e, f) -> str:
    els, joins = f["elements"], f["joins"]
    hosted = [j for j, w in f["host"].items() if w == i]
    lines = [f"<b>{esc(e['name'])}</b>", f"type: {esc(e['type'])}" if e["type"] else "type: —",
             f"material: {esc(e['material'])}" if e["material"] else "material: —",
             f"joins {len(joins[i])} wall(s)" + "".join(f"<br>  · {esc(els[j]['name'])}" for j in list(joins[i])[:6])]
    if hosted:
        lines.append(f"hosts {len(hosted)}: " + ", ".join(esc(els[j]["cls"]) for j in hosted))
    return "<br>".join(lines)


# ----------------------------------------------------- sunburst and sankey
def sunburst(f: dict) -> go.Figure:
    count = Counter((e["storey"] or "(no storey)", e["cls"], e["type"] or "(no type)") for e in f["elements"].values())
    ids, labels, parents, values = [], [], [], []

    def add(i, label, parent, value):
        ids.append(i), labels.append(label), parents.append(parent), values.append(value)

    order = f["storeys"] + (["(no storey)"] if any(k[0] == "(no storey)" for k in count) else [])
    for s in order:
        add(s, s, "", sum(v for k, v in count.items() if k[0] == s))
        for c in sorted({k[1] for k in count if k[0] == s}):
            add(f"{s}/{c}", c, s, sum(v for k, v in count.items() if k[:2] == (s, c)))
            for (_, _, t), v in sorted((k, v) for k, v in count.items() if k[:2] == (s, c)):
                add(f"{s}/{c}/{t}", t, f"{s}/{c}", v)
    fig = go.Figure(go.Sunburst(ids=ids, labels=labels, parents=parents, values=values, branchvalues="total",
                                maxdepth=2, insidetextorientation="radial", sort=False,
                                hovertemplate="<b>%{label}</b><br>%{value} elements<br>%{percentParent:.0%} of %{parent}<extra></extra>"))
    fig.update_layout(margin=dict(l=0, r=0, t=10, b=0), height=560, sunburstcolorway=PALETTE,
                      font=dict(family="Inter, Segoe UI, sans-serif"))
    return fig


PALETTE = ["#2563eb", "#0f766e", "#ea580c", "#7c3aed", "#db2777", "#65a30d", "#0891b2", "#ca8a04", "#4b5563", "#dc2626"]


def sankey(f: dict, top: int = 10) -> go.Figure:
    els = list(f["elements"].values())
    top_cls = {c for c, _ in Counter(e["cls"] for e in els).most_common(top)}
    top_mat = {m for m, _ in Counter(e["material"] for e in els if e["material"]).most_common(top)}
    cls = lambda e: e["cls"] if e["cls"] in top_cls else "Other classes"  # noqa: E731
    mat = lambda e: (e["material"] if e["material"] in top_mat else "Other materials") if e["material"] else "(no material)"  # noqa: E731
    sto = lambda e: e["storey"] or "(no storey)"  # noqa: E731

    nodes, color = [], []

    def node(label, c):
        if label not in nodes:
            nodes.append(label)
            color.append(c)
        return nodes.index(label)

    for s in f["storeys"]:
        node("▣ " + s, "#1e3a8a")
    links = Counter()
    for e in els:
        a, b, c = node("▣ " + sto(e), "#1e3a8a"), node(cls(e), TEAL), node("◆ " + mat(e), MUTED if not e["material"] else "#65a30d")
        links[(a, b)] += 1
        links[(b, c)] += 1
    src, dst, val = zip(*((a, b, v) for (a, b), v in links.items())) if links else ((), (), ())
    tint = {"#1e3a8a": "rgba(37,99,235,0.25)", TEAL: "rgba(15,118,110,0.25)"}
    fig = go.Figure(go.Sankey(
        arrangement="snap",
        node=dict(label=[(n[:38] + "…") if len(n) > 39 else n for n in nodes], color=color, pad=10, thickness=14,
                  line=dict(width=0), hovertemplate="<b>%{label}</b><br>%{value} elements<extra></extra>"),
        link=dict(source=src, target=dst, value=val, color=[tint.get(color[s], "rgba(0,0,0,0.1)") for s in src],
                  hovertemplate="%{source.label} → %{target.label}<br>%{value} elements<extra></extra>")))
    fig.update_layout(margin=dict(l=10, r=10, t=10, b=10), height=560, font=dict(family="Inter, Segoe UI, sans-serif", size=12))
    return fig


# --------------------------------------------------------------------- page
def tiles(f: dict) -> str:
    els = f["elements"]
    walls = [i for i, e in els.items() if e["ifc"] in WALLS]
    opens = [i for i, e in els.items() if e["ifc"] in OPENINGS]
    n = len(els) or 1

    def tile(value, label, of=None, bad=False, note=""):
        if value is None:  # the file does not export this relationship at all
            return f'<div class="tile"><div class="v">—</div><div class="l">{label}</div><div class=n>{note}</div></div>'
        pct = f'<span class="pct">{value / of:.0%}</span>' if of else ""
        return (f'<div class="tile{" bad" if bad and value else ""}"><div class="v">{value:,}{pct}</div>'
                f'<div class="l">{label}</div>{f"<div class=n>{note}</div>" if note else ""}</div>')

    no = lambda key: sum(1 for e in els.values() if not e[key])  # noqa: E731
    summary = "".join([
        tile(len(els), "physical elements"), tile(len(f["storeys"]), "storeys"),
        tile(len({e["type"] for e in els.values() if e["type"]}), "types used"),
        tile(len({e["material"] for e in els.values() if e["material"]}), "materials used"),
    ])
    health = "".join([
        tile(no("storey"), "not in a storey", n, True, "IfcRelContainedInSpatialStructure"),
        tile(no("type"), "without a type", n, True, "IfcRelDefinesByType"),
        tile(no("material"), "without a material", n, True, "IfcRelAssociatesMaterial"),
        tile(sum(1 for i in walls if not f["joins"][i]) if f["has_joins"] else None, "walls without joins",
             len(walls) or 1, True, "IfcRelConnectsPathElements" if f["has_joins"] else "not in this file (exporter option)"),
        tile(sum(1 for i in opens if i not in f["host"]) if f["has_hosts"] else None, "doors/windows without a wall",
             len(opens) or 1, True, "IfcRelVoidsElement + IfcRelFillsElement" if f["has_hosts"] else "not in this file"),
    ])
    return summary, health


CSS = """
body{margin:0;font-family:Inter,'Segoe UI',system-ui,sans-serif;color:#1f2937;background:#f8fafc}
header{padding:28px 40px 8px} h1{margin:0;font-size:26px} .sub{color:#6b7280;margin-top:4px}
section{background:white;margin:16px 40px;padding:18px 22px;border-radius:14px;box-shadow:0 1px 3px rgba(0,0,0,.06)}
h2{font-size:17px;margin:0 0 2px} .why{color:#6b7280;font-size:13.5px;margin:0 0 10px;max-width:980px}
.row{display:flex;gap:12px;flex-wrap:wrap} .tile{flex:1;min-width:150px;padding:12px 14px;border-radius:10px;background:#f1f5f9}
.tile .v{font-size:26px;font-weight:650} .tile .l{font-size:13px;color:#475569} .tile .n{font-size:11px;color:#94a3b8;margin-top:3px}
.tile.bad{background:#fef2f2} .tile.bad .v{color:#dc2626} .pct{font-size:13px;font-weight:500;margin-left:6px;color:#64748b}
.two{display:grid;grid-template-columns:1fr 1.3fr;gap:16px} @media(max-width:1100px){.two{grid-template-columns:1fr}}
"""


def page(path: str, f: dict) -> str:
    cfg = {"displaylogo": False, "responsive": True}
    div = lambda fig: fig.to_html(full_html=False, include_plotlyjs=False, config=cfg)  # noqa: E731
    g = f["graph"]
    summary, health = tiles(f)
    return f"""<!DOCTYPE html><html><head><meta charset="utf-8"><title>{esc(Path(path).name)} · relationships</title>
<style>{CSS}</style><script>{plotly.offline.get_plotlyjs()}</script></head><body>
<header><h1>{esc(Path(path).name)}</h1>
<div class="sub">{esc(g.graph.get("schema"))} · {g.number_of_nodes():,} objects and {g.number_of_edges():,} relationships read with ifcnext</div></header>
<section><div class="row">{summary}</div></section>
<section><h2>Relationship health</h2><p class="why">Each tile is a relationship an element should have. Red tiles are
elements that miss it: they drop out of quantity take-offs by storey, type or material, and of the plan below.</p>
<div class="row">{health}</div></section>
<section><h2>Floor plan graph: how walls join and what they host</h2><p class="why">Walls are the nodes, at their real
position; dotted lines are joins between walls, orange lines tie each door and window to its host wall. A node grows with
the number of walls it joins. Red is a wall that joins nothing, or a door or window in no wall: usually a modelling gap.
Pick a storey in the menu; hover a node for its type, material and neighbours.</p>{div(plan(f))}</section>
<section class="two"><div><h2>What is on each storey</h2><p class="why">Storey › class › type, sized by element count.
Click a ring to zoom in.</p>{div(sunburst(f))}</div>
<div><h2>What it is made of</h2><p class="why">Storey → class → material (on the element, else on its type).
Grey is elements with no material.</p>{div(sankey(f))}</div></section>
</body></html>"""


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("model")
    p.add_argument("--out", default="out", help="output folder (default out/)")
    a = p.parse_args()
    f = facts(a.model)
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    target = out / f"{Path(a.model).stem}.dashboard.html"
    target.write_text(page(a.model, f), encoding="utf-8")
    print(f"{len(f['elements'])} elements on {len(f['storeys'])} storeys -> {target}")


if __name__ == "__main__":
    main()
