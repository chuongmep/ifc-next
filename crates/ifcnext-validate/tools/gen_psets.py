"""Write src/schema/psets/*.txt: the standard property and quantity sets
(Pset_*, Qto_*) of IFC2X3 TC1, IFC4 ADD2 TC1 and IFC4X3 ADD2, from the XML
definitions that buildingSMART publishes. Standard library only.

Run from the crate folder:

    python tools/gen_psets.py            # download the official files
    python tools/gen_psets.py FOLDER     # keep them in FOLDER, and read them from there

One line per set, then one per property, with tabs between the fields:

    Pset_WallCommon     IFCWALL IFCWALLTYPE         (the classes it is for)
    <tab>FireRating     single      IfcLabel
    <tab>Status         enum        NEW     EXISTING ...

A property is `single`, `bounded` or `list` (with the type of the value),
`table` (defining and defined type), `enum` (the values), `reference` (the
entity), `complex` (the usage name), `any`, or for a quantity `length`,
`area`, `volume`, `weight`, `count` or `time`.
"""

import io
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RELEASES = "https://standards.buildingsmart.org/IFC/RELEASE/"
IFC2X3 = RELEASES + "IFC2x3/TC1/HTML/psd/"
IFC4 = RELEASES + "IFC4/ADD2_TC1/HTML/"
IFC4X3 = RELEASES + "IFC4_3/HTML/annex-a-psd.zip"
KINDS = {
    "TypePropertySingleValue": "single",
    "TypePropertyBoundedValue": "bounded",
    "TypePropertyListValue": "list",
    "TypePropertyTableValue": "table",
}


def fetch(url, folder):
    """The file at `url`, from `folder` when it was kept there."""
    kept = folder and Path(folder) / re.sub(r"\W+", "_", url.removeprefix(RELEASES))
    if kept and kept.exists():
        return kept.read_bytes()
    with urllib.request.urlopen(url, timeout=60) as r:
        data = r.read()
    if kept:
        kept.parent.mkdir(parents=True, exist_ok=True)
        kept.write_bytes(data)
    return data


def documents(name, folder):
    """The XML files of a schema."""
    if name == "ifc4x3":
        with zipfile.ZipFile(io.BytesIO(fetch(IFC4X3, folder))) as z:
            return [z.read(n) for n in sorted(z.namelist()) if n.endswith(".xml")]
    if name == "ifc2x3":
        index = fetch(IFC2X3 + "psd_index.htm", folder).decode("latin-1")
        urls = [IFC2X3 + path for path in re.findall(r'href="\./([^"]+\.xml)"', index)]
    else:
        urls = []
        for page, where in (("psets", "psd"), ("qsets", "qto")):
            index = fetch(f"{IFC4}annex/annex-b/alphabeticalorder_{page}.htm", folder).decode("utf-8")
            urls += [f"{IFC4}{where}/{n}.xml" for n in sorted(set(re.findall(r">((?:Pset|Qto)_\w+)<", index)))]
    with ThreadPoolExecutor(6) as pool:
        return list(pool.map(lambda url: fetch(url, folder), urls))


def parse(data):
    """The root of an XML file; the quantity sets of IFC4 have a namespace the others lack."""
    return ET.fromstring(re.sub(rb'\sxmlns="[^"]*"', b"", data, count=1))


def data_type(node):
    found = None if node is None else node.find(".//DataType")
    return ("" if found is None else found.get("type") or "").strip()


def definition(prop):
    """Kind of a property and what goes with it."""
    quantity = prop.findtext("QtoType")
    if quantity:
        return [quantity.strip().removeprefix("Q_").lower()]
    kind = next(iter(prop.find("PropertyType")), None)
    if kind is None:
        return ["any"]
    if kind.tag == "TypePropertyEnumeratedValue":
        # IFC4 lists them twice, and not always the same: either is right
        values = [i.text for i in kind.iter("EnumItem")] + [c.findtext("Name") for c in kind.iter("ConstantDef")]
        values = [" ".join(v.split()) for v in values if v and v.strip()]
        return ["enum", *{v.upper(): v for v in values}.values()]
    if kind.tag == "TypePropertyReferenceValue":
        return ["reference", (kind.get("reftype") or "").strip()]
    if kind.tag == "TypeComplexProperty":
        return ["complex", (kind.get("name") or "").strip()]
    if kind.tag == "TypePropertyTableValue":
        return ["table", data_type(kind.find("DefiningValue")), data_type(kind.find("DefinedValue"))]
    return [KINDS[kind.tag], data_type(kind)] if kind.tag in KINDS else ["any"]


def lines(root):
    classes = {(c.text or "").split("/")[0].strip().upper() for c in root.iter("ClassName")} - {""}
    yield "\t".join([root.findtext("Name").strip(), " ".join(sorted(classes))])
    # the direct children only: a complex property has properties of its own
    for prop in [*root.findall("PropertyDefs/PropertyDef"), *root.findall("QtoDefs/QtoDef")]:
        yield "\t".join(["", prop.findtext("Name").strip(), *definition(prop)])


def main():
    folder = sys.argv[1] if len(sys.argv) > 1 else None
    out = Path(__file__).resolve().parent.parent / "src" / "schema" / "psets"
    out.mkdir(exist_ok=True)
    for name, source in (("ifc2x3", IFC2X3), ("ifc4", IFC4), ("ifc4x3", IFC4X3)):
        roots = sorted((parse(d) for d in documents(name, folder)), key=lambda r: r.findtext("Name").strip())
        text = [f"# from {source}, copyright buildingSMART International Limited, by tools/gen_psets.py"]
        text += [line for root in roots for line in lines(root)]
        (out / f"{name}.txt").write_text("\n".join(text) + "\n", encoding="utf-8", newline="\n")
        print(name, len(roots), "sets", sum(line.startswith("\t") for line in text), "properties")


if __name__ == "__main__":
    main()
