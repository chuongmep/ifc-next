"""Questions answered on the relationship graph with networkx (no viewer needed).

usage: python queries.py model.ifc
"""
import sys
from collections import Counter

import networkx as nx

from ifc_graph import build

g = build(sys.argv[1], hosts=True)
name = lambda n: g.nodes[n]["label"]  # noqa: E731


def out(n, rel):
    return [v for _, v, k in g.out_edges(n, keys=True) if k == rel]


# 1. which doors and windows does each wall host (IfcRelVoidsElement + IfcRelFillsElement)
print("== walls hosting doors/windows")
for n, d in g.nodes(data=True):
    hosted = out(n, "hosts")
    if hosted:
        print(f"  {d['label']}: {', '.join(name(h) for h in hosted)}")

# 2. elements per material (IfcRelAssociatesMaterial)
print("== elements per material")
per = Counter(name(m) for n in g for m in out(n, "material") if g.nodes[n]["category"] != "type")
for mat, c in per.most_common(10):
    print(f"  {c:4}  {mat}")

# 3. groups of walls joined to each other (IfcRelConnectsPathElements)
walls = nx.Graph((u, v) for u, v, k in g.edges(keys=True) if k == "connects")
parts = sorted(nx.connected_components(walls), key=len, reverse=True)
print(f"== {len(parts)} groups of connected walls; largest has {len(parts[0]) if parts else 0}")

# 4. path from the project to an element: the spatial chain
spatial = nx.DiGraph((u, v) for u, v, k in g.edges(keys=True) if k in ("aggregates", "contains"))
project = next((n for n, d in g.nodes(data=True) if d["ifc_type"] == "IFCPROJECT"), None)
door = next((n for n, d in g.nodes(data=True) if d["ifc_type"] == "IFCDOOR"), None)
if project and door and nx.has_path(spatial, project, door):
    print("== spatial path:", " > ".join(name(n) for n in nx.shortest_path(spatial, project, door)))

# 5. the most connected elements (degree), a quick look at "hubs"
print("== most connected")
for n, deg in sorted(g.degree, key=lambda x: x[1], reverse=True)[:5]:
    print(f"  {deg:4}  {g.nodes[n]['ifc_type']}  {name(n)}")
