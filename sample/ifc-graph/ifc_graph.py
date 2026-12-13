"""IFC model -> relationship graph (networkx). The data layer of ifc_dashboard.py; run on its
own it writes the graph as GraphML (Gephi, yEd, Cytoscape) and node-link JSON (D3, Sigma,
Cytoscape.js, Neo4j import).

usage:
    python ifc_graph.py model.ifc                          # all relationships -> out/
    python ifc_graph.py model.ifc --rels contains,type,material
    python ifc_graph.py model.ifc --hosts                  # wall -> door/window, no opening nodes

Nodes are the model's elements, spatial structure, types, groups, ports (all read with
`Model.elements`), plus materials and classifications (read as raw entities). Edges are
the IfcRel* relationships, read with `Model.entities` from their raw STEP attributes.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from collections import Counter
from pathlib import Path

import networkx as nx

import ifcnext

# ------------------------------------------------------------ relationship table
#
# The SDK has no "relationships" operation yet, so each IfcRel* is read raw: `args` are the
# STEP attributes in schema order and references are strings like "#12". The positions
# below are the same in IFC2X3, IFC4 and IFC4X3 (0-3 are GlobalId, OwnerHistory, Name,
# Description from IfcRoot). Each row: IFC class, short key, label, index of the source,
# index of the target. A source or target can be one reference or a list of them.
RELS = [
    ("IfcRelAggregates", "aggregates", "aggregates", 4, 5),
    ("IfcRelNests", "nests", "nests", 4, 5),
    ("IfcRelContainedInSpatialStructure", "contains", "contains", 5, 4),
    ("IfcRelReferencedInSpatialStructure", "references", "references", 5, 4),
    ("IfcRelDefinesByType", "type", "is of type", 4, 5),
    ("IfcRelAssociatesMaterial", "material", "has material", 4, 5),
    ("IfcRelAssociatesClassification", "classification", "classified as", 4, 5),
    ("IfcRelVoidsElement", "voids", "has opening", 4, 5),
    ("IfcRelFillsElement", "fills", "filled by", 4, 5),
    ("IfcRelConnectsElements", "connects", "connects", 5, 6),
    ("IfcRelConnectsPathElements", "connects", "connects", 5, 6),
    ("IfcRelConnectsWithRealizingElements", "connects", "connects", 5, 6),
    ("IfcRelConnectsPortToElement", "ports", "port of", 4, 5),
    ("IfcRelConnectsPorts", "ports", "flows to", 4, 5),
    ("IfcRelAssignsToGroup", "group", "in group", 4, 6),
    ("IfcRelServicesBuildings", "services", "services", 4, 5),
    ("IfcRelSpaceBoundary", "boundary", "bounded by", 4, 5),
    ("IfcRelCoversBldgElements", "covers", "covered by", 4, 5),
]
REL_KEYS = sorted({r[1] for r in RELS} | {"hosts"})  # hosts: made by --hosts from voids + fills

SPATIAL = {"IFCPROJECT", "IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY", "IFCSPACE", "IFCFACILITY",
           "IFCFACILITYPART", "IFCBRIDGE", "IFCROAD", "IFCRAILWAY", "IFCMARINEFACILITY"}


def category(ifc_type: str) -> str:
    t = ifc_type.upper()
    if t in SPATIAL:
        return "spatial"
    if t == "IFCOPENINGELEMENT":
        return "opening"
    if t in ("IFCDOOR", "IFCWINDOW"):
        return "door/window"
    if t.endswith("TYPE") or t.endswith("STYLE") or t == "IFCTYPEPRODUCT":
        return "type"
    if t.startswith("IFCMATERIAL"):
        return "material"
    if t.startswith("IFCCLASSIFICATION"):
        return "classification"
    if t in ("IFCGROUP", "IFCSYSTEM", "IFCDISTRIBUTIONSYSTEM", "IFCZONE", "IFCBUILDINGSYSTEM"):
        return "group"
    if t.endswith("PORT"):
        return "port"
    return "element"


def refs(value) -> list[int]:
    """'#12' -> [12]; ['#1', '#2'] -> [1, 2]; anything else -> []."""
    if isinstance(value, str) and value.startswith("#"):
        return [int(value[1:])]
    if isinstance(value, list):
        return [i for v in value for i in refs(v)]
    return []


# --------------------------------------------------- names of non-element nodes
#
# Materials and classifications are not IfcRoot objects, so `elements` does not return
# them: their name is read from the raw record, following IfcMaterialLayerSetUsage ->
# IfcMaterialLayerSet -> layers -> IfcMaterial where needed.
def raw_label(m: ifcnext.Model, rec: dict, depth: int = 0) -> str:
    t, a = rec["type"], rec["args"]

    def follow(v):
        ids = refs(v)
        if not ids or depth > 3:
            return None
        names = [raw_label(m, r, depth + 1) for r in m.get(ids) if r]
        return " | ".join(n for n in names if n) or None

    if t == "IFCMATERIAL":
        return a[0]
    if t in ("IFCMATERIALLAYERSETUSAGE", "IFCMATERIALPROFILESETUSAGE"):
        return follow(a[0])
    if t == "IFCMATERIALLAYERSET":
        return a[1] or follow(a[0])
    if t == "IFCMATERIALLAYER":
        return follow(a[0])
    if t == "IFCMATERIALLIST":
        return follow(a[0])
    if t in ("IFCMATERIALCONSTITUENTSET", "IFCMATERIALPROFILESET"):  # Name, Description, items
        return a[0] or follow(a[2])
    if t == "IFCCLASSIFICATIONREFERENCE":  # Location, ItemReference/Identification, Name
        return " ".join(x for x in (a[1], a[2]) if isinstance(x, str)) or None
    if t == "IFCCLASSIFICATION":  # Source, Edition, EditionDate, Name
        return a[3]
    return next((x for x in a if isinstance(x, str) and not x.startswith("#")), None)


# ------------------------------------------------------------------------ build
def build(path: str, rels: set[str] | None = None, hosts: bool = False) -> nx.MultiDiGraph:
    g = nx.MultiDiGraph(source=os.path.basename(path))
    with ifcnext.open(path) as m:
        info = m.info()
        g.graph["schema"] = info["schema"]
        present = set(info["types"])  # upper-case type names in the file

        # 1. nodes: everything with a GlobalId (elements, spatial, types, groups, ports)
        for r in m.elements(select=["id", "guid", "type", "name", "storey"]):
            g.add_node(r["id"], guid=r["guid"], ifc_type=r["type"], name=r["name"] or "",
                       storey=r["storey"] or "", category=category(r["type"]))

        # 2. edges: one per (relationship, source, target)
        for cls, key, label, src, dst in RELS:
            if cls.upper() not in present or (rels and key not in rels):
                continue
            for rec in m.entities(cls):
                a = rec["args"]
                for s in refs(a[src]):
                    for d in refs(a[dst]):
                        g.add_edge(s, d, key=key, rel=key, label=label, ifc_rel=cls, rel_id=rec["id"])

        # 3. nodes the relationships point at that `elements` did not return
        missing = [n for n in g.nodes if "ifc_type" not in g.nodes[n]]
        for rec in m.get(missing) if missing else []:
            if rec is None:
                continue
            g.nodes[rec["id"]].update(ifc_type=rec["type"], name=raw_label(m, rec) or "", guid="",
                                      storey="", category=category(rec["type"]))

    if hosts:
        collapse_openings(g)
    merge_materials(g)
    for n, d in g.nodes(data=True):  # labels for the views
        d.setdefault("ifc_type", "?")
        d.setdefault("category", "other")
        d["label"] = d.get("name") or d["ifc_type"]
    return g


def merge_materials(g: nx.MultiDiGraph) -> None:
    """One node per material name: exporters such as Revit write one IfcMaterialLayerSetUsage
    per element, which would give thousands of nodes all called "Concrete"."""
    first: dict[str, int] = {}
    for n, d in list(g.nodes(data=True)):
        if d.get("category") != "material" or not d.get("name"):
            continue
        keep = first.setdefault(d["name"], n)
        if keep != n:
            for u, _, k, e in list(g.in_edges(n, keys=True, data=True)):
                if not g.has_edge(u, keep, key=k):
                    g.add_edge(u, keep, key=k, **e)
            g.remove_node(n)


def collapse_openings(g: nx.MultiDiGraph) -> None:
    """wall -has opening-> opening -filled by-> door  =>  wall -hosts-> door; drop the openings."""
    for o, d in list(g.nodes(data=True)):
        if d.get("ifc_type") != "IFCOPENINGELEMENT":
            continue
        walls = [u for u, _, k in g.in_edges(o, keys=True) if k == "voids"]
        fills = [v for _, v, k in g.out_edges(o, keys=True) if k == "fills"]
        for w in walls:
            for f in fills:
                g.add_edge(w, f, key="hosts", rel="hosts", label="hosts", ifc_rel="IfcRelVoidsElement+IfcRelFillsElement")
        g.remove_node(o)


# ------------------------------------------------------------------------ write
def write_graphml(g: nx.MultiDiGraph, out: Path) -> None:
    h = nx.MultiDiGraph()
    h.add_nodes_from((n, {k: ("" if v is None else v) for k, v in d.items()}) for n, d in g.nodes(data=True))
    h.add_edges_from((u, v, k, d) for u, v, k, d in g.edges(keys=True, data=True))
    nx.write_graphml(h, out)


def write_json(g: nx.MultiDiGraph, out: Path) -> None:
    data = nx.node_link_data(g)  # {"nodes": [...], "links": [...]}: D3 / Cytoscape.js / Sigma
    out.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")


def summary(g: nx.MultiDiGraph) -> str:
    nodes = Counter(d["category"] for _, d in g.nodes(data=True))
    edges = Counter(d["rel"] for _, _, d in g.edges(data=True))
    return (f"{g.number_of_nodes()} nodes, {g.number_of_edges()} edges\n"
            f"  nodes: {dict(nodes.most_common())}\n  edges: {dict(edges.most_common())}")


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("model")
    p.add_argument("--out", default="out", help="output folder (default out/)")
    p.add_argument("--rels", help=f"comma list of relationships to keep: {','.join(REL_KEYS)}")
    p.add_argument("--hosts", action="store_true", help="replace opening nodes with wall -hosts-> door/window edges")
    a = p.parse_args()

    rels = set(a.rels.split(",")) if a.rels else None
    if rels and not rels <= set(REL_KEYS):
        sys.exit(f"unknown relationship(s): {', '.join(sorted(rels - set(REL_KEYS)))}")
    if rels and "hosts" in rels:  # hosts is built from the openings
        a.hosts = True
        rels |= {"voids", "fills"}
    g = build(a.model, rels, a.hosts)
    print("model:", summary(g))

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    stem = Path(a.model).stem
    write_graphml(g, out / f"{stem}.graphml")
    write_json(g, out / f"{stem}.json")
    print(f"wrote {out / (stem + '.graphml')} and {stem}.json")


if __name__ == "__main__":
    main()
