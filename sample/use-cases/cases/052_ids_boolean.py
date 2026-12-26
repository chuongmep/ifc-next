"""Check a yes or no property with IDS

Need: IsExternal is checked with true, TRUE or 1, and the checker passes what it should fail.
From: [BlenderBIM IDS boolean value verification](https://community.osarch.org/discussion/comment/17685)
"""
from usecase import check, model
import ifcnext

IDS = """<ids xmlns="http://standards.buildingsmart.org/IDS"><info><title>t</title></info><specifications>
<specification name="external" ifcVersion="IFC4"><applicability minOccurs="1" maxOccurs="unbounded">
<entity><name><simpleValue>IFCDOOR</simpleValue></name></entity></applicability><requirements>
<property dataType="IFCBOOLEAN"><propertySet><simpleValue>Pset_DoorCommon</simpleValue></propertySet>
<baseName><simpleValue>IsExternal</simpleValue></baseName><value><simpleValue>VALUE</simpleValue></value>
</property></requirements></specification></specifications></ids>"""
passed = {}
with ifcnext.open(model("office.ifc")) as m:
    for value in ["true", "false"]:
        rule = m.validate(IDS.replace("VALUE", value))["rules"][0]
        passed[value] = rule["passed"]
        print(f"IsExternal = {value:5}: {rule['passed']} of {rule['applicable']} doors")

check(passed, {"true": 1, "false": 3})
