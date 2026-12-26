"""Open an IFC 4.3 file that other programs refuse

Need: Revit refuses a file whose schema is called IFC4X3_ADD2. You still need to see what is in it.
From: [IFC 4.3 add-on: files are not openable](https://forums.autodesk.com/t5/civil-3d-forum/ifc-4-3-update-2-add-on-with-civil-3d-2023-files-arent-openable/td-p/12834952)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("buildingsmart/Infra-Rail.ifc")) as m:
    rails = m.count(types=["IfcRail"])
    sleepers = m.count(types=["IfcTrackElement"])
    print(m.info()["schema"], "with", rails, "rails and", sleepers, "sleepers")

check([rails, sleepers], [4, 66])
