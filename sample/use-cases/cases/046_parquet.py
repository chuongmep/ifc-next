"""Export flat data for pandas, DuckDB or Power BI

Need: You analyse many models at once and want one flat table per model that loads fast.
From: [IFC flat data](https://forums.buildingsmart.org/t/ifc-flat-data/4044)
"""
from usecase import check, model, output
import ifcnext

path = output("bridge.parquet")
with ifcnext.open(model("buildingsmart/Infra-Bridge.ifc.gz")) as m:
    report = m.convert(path, overwrite=True)
print(report["tables"], report["bytes"], "bytes")
print("read it with: pandas.read_parquet(path)  or  SELECT * FROM 'bridge.parquet' in DuckDB")

data = open(path, "rb").read()
check([data[:4], data[-4:]], [b"PAR1", b"PAR1"])
