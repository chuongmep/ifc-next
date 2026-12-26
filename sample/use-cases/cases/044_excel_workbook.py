"""Export the whole model to an Excel workbook

Need: The quantity surveyor works in Excel: one sheet of elements, one of properties, one of the structure.
From: [IFC based quantity takeoff](https://community.graphisoft.com/t5/Project-data-BIM/IFC-based-Quantity-takeoff/td-p/376683)
"""
import zipfile

from usecase import check, model, output
import ifcnext

path = output("office.xlsx")
with ifcnext.open(model("office.ifc")) as m:
    report = m.convert(path, overwrite=True)
for table in report["tables"]:
    print(f"sheet {table['name']:11} {table['rows']:4} rows, {table['columns']} columns")

check([t["name"] for t in report["tables"]], ["elements", "properties", "tree", "model"])
check("xl/workbook.xml" in zipfile.ZipFile(path).namelist(), True)
