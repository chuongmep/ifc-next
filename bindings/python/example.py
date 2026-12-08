"""ifcnext from Python: the example used in the docs (site/docs/sdk-python.html).

usage: IFCNEXT_LIB=<path to ifcnext library> python example.py <model.ifc>
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # or copy ifcnext.py next to your code
import ifcnext

path = sys.argv[1]

with ifcnext.open(path) as m:                      # closes the model at the end
    info = m.info()
    print(f"schema {info['schema']}, {info['entities']} entities")

    print("walls:", m.count(types=["IfcWall"]))  # answered from the index

    # elements: a lazy stream of flat records (dicts)
    for rec in m.elements(types=["IfcWall", "IfcSlab"], select=["id", "name", "storey"]):
        print(rec["id"], rec["name"], rec["storey"])

    # any operation by name: group by storey and count
    for row in m.call("group", types=["IfcWall", "IfcSlab"], by=["storey"])["rows"]:
        print(f"{row['keys'][0]}: {row['count']} elements")

    # errors are exceptions with a machine-readable code
    try:
        list(m.elements(where=["bad filter"]))
    except ifcnext.Error as e:
        print("error:", e.code)
