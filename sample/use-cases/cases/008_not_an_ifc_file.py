"""Refuse what is not an IFC file

Need: Someone renamed a PDF to .ifc, or the download is an error page. Your script must say so and go on.
From: [A Git LFS pointer stub parses as an empty model instead of failing](https://github.com/bldrs-ai/conway/issues/486)
"""
from usecase import check
import ifcnext

uploads = {
    "pointer.ifc": b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a21\nsize 142311\n",
    "page.ifc": b"<!DOCTYPE html><html><body>404 Not Found</body></html>",
    "empty.ifc": b"",
}
refused = []
for name, data in uploads.items():
    try:
        ifcnext.open_bytes(data, name=name).close()
    except ifcnext.Error as e:
        refused.append(name)
        print(f"{name}: {e.message.splitlines()[0][:90]}")

check(refused, list(uploads))
