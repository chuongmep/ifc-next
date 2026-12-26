"""Draw a bent pipe as an arc, not as a full ring

Need: A 45 degree bend shows up as a complete ring in several viewers.
From: [IfcSweptDiskSolid is not displayed correctly in any of the viewers](https://forums.buildingsmart.org/t/ifcsweptdisksolid-is-not-displayed-correctly-in-any-of-the-viewers-i-tried/2915)
"""
import math

from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("questions/pipe-bend-45.ifc")) as m:
    bend = next(iter(meshes(m, segments=96).values()))
arc = math.pi / 4 * 1.0  # 45 degrees of a circle with a radius of 1 m
print(f"{bend.volume:.6f} m3, {bend.volume / (math.pi * 0.05**2):.3f} m long")

check(bend.volume, math.pi * 0.05**2 * arc, 3e-5)
