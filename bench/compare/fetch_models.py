"""Download the public models of the comparison (about 130 MB).

They are test files of web-ifc (https://github.com/ThatOpen/engine_web-ifc), taken from
one fixed commit. They stay out of this repository: the folder is in .gitignore.

    python bench/compare/fetch_models.py            # into bench/compare/models/
"""
from __future__ import annotations

import sys
import urllib.request
from pathlib import Path

COMMIT = "44429747f6d4037c481681b0e3ed94b712f8e9fb"
BASE = f"https://raw.githubusercontent.com/ThatOpen/engine_web-ifc/{COMMIT}/tests/ifcfiles/public/"
# file name -> size in bytes, to notice a download that was cut off
MODELS = {
    "duplex.ifc": 2380763,
    "C20-Institute-Var-2.ifc": 10934237,
    "dental_clinic.ifc": 13003205,
    "schependomlaan.ifc": 49286967,
    "ISSUE_068_ARK_NUS_skolebygg.ifc": 57304675,
}


def main():
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent / "models"
    folder.mkdir(parents=True, exist_ok=True)
    for name, size in MODELS.items():
        path = folder / name
        if path.exists() and path.stat().st_size == size:
            print("have", name)
            continue
        data = urllib.request.urlopen(BASE + name, timeout=300).read()
        if len(data) != size:
            sys.exit(f"{name}: {len(data)} bytes instead of {size}")
        path.write_bytes(data)
        print("got ", name, f"{size / 2**20:.1f} MB")


if __name__ == "__main__":
    main()
