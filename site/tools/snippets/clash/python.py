tests = [
    {"name": "beam in wall", "kind": "hard", "a": {"types": ["IfcBeam"]}, "b": {"types": ["IfcWall"]}},
    {"name": "rail near wall", "kind": "clearance", "tolerance": 0.05,
     "a": {"types": ["IfcMember"]}, "b": {"types": ["IfcWall"]}},
]
report = m.clash(tests)
for t in report["tests"]:
    print(f'{t["test"]["name"]}: {t["count"]} clashes')
    for c in t["clashes"]:
        print(f'  {c["a"]["name"]} x {c["b"]["name"]}, distance {c["distance"]} m')
