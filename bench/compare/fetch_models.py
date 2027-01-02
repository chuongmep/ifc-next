"""Download the public models of the comparison (about 170 MB).

Five are test files of web-ifc (https://github.com/ThatOpen/engine_web-ifc), one is the Revit sample
project of Autodesk that three.js (https://github.com/mrdoob/three.js) shows in its IFC example. Both
come from one fixed commit or tag. They stay out of this repository: the folder is in .gitignore.

    python bench/compare/fetch_models.py            # into bench/compare/models/
"""
from __future__ import annotations

import sys
import urllib.request
from pathlib import Path

COMMIT = "44429747f6d4037c481681b0e3ed94b712f8e9fb"
BASE = f"https://raw.githubusercontent.com/ThatOpen/engine_web-ifc/{COMMIT}/tests/ifcfiles/public/"
THREE = "https://raw.githubusercontent.com/mrdoob/three.js/r150/examples/models/ifc/"
# file name -> size in bytes, to notice a download that was cut off
MODELS = {
    "duplex.ifc": 2380763,
    "C20-Institute-Var-2.ifc": 10934237,
    "dental_clinic.ifc": 13003205,
    "schependomlaan.ifc": 49286967,
    "ISSUE_068_ARK_NUS_skolebygg.ifc": 57304675,
    "rac_advanced_sample_project.ifc": 42831859,
}
OTHER_SOURCE = {"rac_advanced_sample_project.ifc": THREE}


def main():
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent / "models"
    folder.mkdir(parents=True, exist_ok=True)
    for name, size in MODELS.items():
        path = folder / name
        if path.exists() and path.stat().st_size == size:
            print("have", name)
            continue
        data = urllib.request.urlopen(OTHER_SOURCE.get(name, BASE) + name, timeout=300).read()
        if len(data) != size:
            sys.exit(f"{name}: {len(data)} bytes instead of {size}")
        path.write_bytes(data)
        print("got ", name, f"{size / 2**20:.1f} MB")


if __name__ == "__main__":
    main()
