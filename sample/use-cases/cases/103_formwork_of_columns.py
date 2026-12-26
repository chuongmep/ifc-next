"""Compute the formwork area of columns

Need: Concrete volumes are in the model, but the formwork is priced by the area that touches the concrete.
From: [Calculating contact surface area for formwork scheduling](https://forums.autodesk.com/t5/revit-structure-forum/calculating-contact-surface-area-for-formwork-scheduling/m-p/11835115)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    columns = meshes(m, types=["IfcColumn"]).values()

def side_area(shape):
    """The faces that stand upright: top and bottom of a column need no formwork."""
    area = 0
    for t in shape.triangles:
        a, b, c = (shape.points[i] for i in t)
        u, v = [y - x for x, y in zip(a, b)], [y - x for x, y in zip(a, c)]
        n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        size = sum(x * x for x in n) ** 0.5
        area += size / 2 if abs(n[2]) < 0.1 * size else 0
    return area


formwork = sum(side_area(c) for c in columns)
print(f"{len(columns)} columns, {formwork:.2f} m2 of formwork")

check(formwork, 3 * 4 * 0.3 * 3.0)
