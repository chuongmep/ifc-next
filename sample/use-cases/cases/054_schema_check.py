"""Check a file against the IFC standard

Need: The validation service of buildingSMART rejects the file. You want the reason on your own machine.
From: [Can a file be validated if the validation service is a moving target?](https://forums.buildingsmart.org/t/can-a-file-be-validated-if-the-validation-service-is-a-moving-target/6650)
"""
from usecase import check, model
import ifcnext

report = ifcnext.validate(model("questions/wrong-quantities.ifc"), "schema")
errors = [r for r in report["rules"] if r["status"] == "failed" and r["severity"] == "error"]
for r in errors:
    print(r["id"], "at", [f"#{f['id']}" for f in r["failures"]], r["failures"][0]["message"])

check([r["id"] for r in errors], ["IFCQUANTITYLENGTH.WR22"])  # a height of -3 m
