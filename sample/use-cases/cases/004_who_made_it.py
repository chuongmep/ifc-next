"""Find which program and version wrote the file

Need: A model looks wrong and you must tell its author which exporter and version to update.
From: [IFC file conversion fails, previously worked](https://community.trimble.com/question/ifc-file-conversion-fails-previously-worked-with-same-file-app-update-this-morning)
Limit: The Python SDK does not give the file header (author, time, description). The command `ifcnext info` does.
"""
from usecase import check, limit, model
import ifcnext

with ifcnext.open(model("buildingsmart/Building-Architecture.ifc")) as m:
    # IfcApplication: developer, version, full name, identifier
    _, version, name, _ = next(m.entities("IfcApplication"))["args"]
    print(name, version)
    limit("m.info() has no header: author, organization and time stamp are only in `ifcnext info`", "header" in m.info())

check(version, "5.6.0")
