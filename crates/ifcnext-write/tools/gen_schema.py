"""Write src/schema/*.txt: every entity and type of the IFC schemas, from the
EXPRESS files that buildingSMART publishes. Standard library only.

Run from the crate folder:

    python tools/gen_schema.py            # download the official files
    python tools/gen_schema.py FOLDER     # read them from FOLDER instead

One line per entity, then one line per type:

    [*]ENTITY SUPERTYPE attr attr ...
    =TYPE:kind[:NAMED] value value ...

`*` marks an abstract entity; the supertype is `-` for a root entity. Each
`attr` is `Name:kind`, `Name:kind:NAMED` or `Name?:...` when it is OPTIONAL.

Kinds:

    s text   r real   i integer   b boolean   l logical   e enumeration
    n entity   x select   a aggregate   y binary

NAMED is the type as the schema names it: the defined type or enumeration of a
value, the entity or select of a reference, and for an aggregate the type of
its innermost items (nothing for plain REAL, INTEGER, ...).

`!Name` marks an inherited attribute that this entity redeclares as derived
(`*` in a file), `~Name` an inverse attribute. The values of an enumeration
or the members of a select follow its type line. WHERE rules, functions and
the bounds of aggregates are left out.
"""

import hashlib
import re
import sys
import urllib.request
from pathlib import Path

RELEASES = "https://standards.buildingsmart.org/IFC/RELEASE/"

# output name, EXPRESS file, SHA-256 of the file the tables were made from
SCHEMAS = [
    ("ifc2x3", "IFC2x3/TC1/EXPRESS/IFC2X3_TC1.exp", "bf89eda341bccec041df37dffb79f0b8d4e3d5411d07541560d05bf69d53fc3a"),
    ("ifc4", "IFC4/ADD2_TC1/EXPRESS/IFC4.exp", "a3e46d39a85c2b683e7167572165d74b4ff6f8ef7e7c1e7f314a4980a63c9edb"),
    ("ifc4x3", "IFC4_3/HTML/IFC4X3_ADD2.exp", "f67c8762b13a099c28082061e6f16b9ef1284ceec34069792afc702725675860"),
]

SIMPLE = {"STRING": "s", "REAL": "r", "NUMBER": "r", "INTEGER": "i", "BOOLEAN": "b", "LOGICAL": "l", "BINARY": "y"}
AGGREGATE = re.compile(r"(?:LIST|SET|ARRAY|BAG)\s*(?:\[[^\]]*\])?\s*OF\s+(?:UNIQUE\s+)?(?:OPTIONAL\s+)?(.*)", re.S | re.I)
SECTIONS = re.compile(r"^\s*(DERIVE|INVERSE|UNIQUE|WHERE)\b", re.M)


def names(text):
    """The names of a parenthesised list, upper case."""
    return [n.strip().upper() for n in text[text.index("(") + 1 : text.rindex(")")].split(",")]


class Express:
    """The entities and types of one EXPRESS schema."""

    def __init__(self, text):
        text = re.sub(r"\(\*.*?\*\)", " ", text, flags=re.S)
        text = re.sub(r"--[^\n]*", " ", text)
        self.types = {}
        for name, body in re.findall(r"^\s*TYPE\s+(\w+)\s*=\s*(.*?)END_TYPE\s*;", text, re.S | re.M):
            # the type ends at the first `;`, WHERE rules follow
            self.types[name.upper()] = " ".join(body.split(";")[0].split())
        self.entities = {}
        for name, body in re.findall(r"^\s*ENTITY\s+(\w+)(.*?)END_ENTITY\s*;", text, re.S | re.M):
            self.entities[name.upper()] = self.entity(body)

    @staticmethod
    def entity(body):
        head, rest = body.split(";", 1)
        parts = SECTIONS.split(rest)
        sections = {"EXPLICIT": parts[0]} | dict(zip(parts[1::2], parts[2::2]))
        sup = re.search(r"SUBTYPE\s+OF\s*\(\s*(\w+)\s*\)", head)
        explicit = []
        for stmt in filter(str.strip, sections["EXPLICIT"].split(";")):
            name, ty = stmt.split(":", 1)
            # `SELF\\Super.Name : Narrower` narrows an inherited attribute, it adds none
            if "\\" in name:
                continue
            optional = re.match(r"\s*OPTIONAL\s+", ty)
            ty = ty[optional.end() :] if optional else ty
            explicit += [(n.strip(), bool(optional), ty.strip()) for n in name.split(",")]
        return {
            "abstract": bool(re.search(r"\bABSTRACT\b", head)),
            "sup": sup.group(1).upper() if sup else None,
            "explicit": explicit,
            "derived": re.findall(r"^\s*SELF\\\w+\.(\w+)\s*:", sections.get("DERIVE", ""), re.M),
            "inverse": re.findall(r"^\s*(\w+)\s*:", sections.get("INVERSE", ""), re.M),
        }

    def kind(self, ty):
        """(kind, name of the type) of a type expression."""
        aggregate = AGGREGATE.fullmatch(ty)
        if aggregate:
            inner = aggregate.group(1).strip()
            while AGGREGATE.fullmatch(inner):
                inner = AGGREGATE.fullmatch(inner).group(1).strip()
            named = re.fullmatch(r"\w+", inner) and inner.upper() not in SIMPLE
            return "a", inner.upper() if named else None
        word = re.match(r"\w+", ty).group(0).upper()
        if word in SIMPLE:
            return SIMPLE[word], None
        if word in self.entities:
            return "n", word
        body = self.types[word]
        if body.upper().startswith("ENUMERATION"):
            return "e", word
        if body.upper().startswith("SELECT"):
            return "x", word
        return self.kind(body)[0], word

    def attribute(self, name, optional, ty):
        kind, named = self.kind(ty)
        return f"{name}{'?' if optional else ''}:{kind}" + (f":{named}" if named else "")

    def lines(self):
        for name, e in sorted(self.entities.items()):
            yield " ".join(
                [("*" if e["abstract"] else "") + name, e["sup"] or "-"]
                + [self.attribute(*a) for a in e["explicit"]]
                + ["!" + d for d in e["derived"]]
                + ["~" + i for i in sorted(e["inverse"])]
            )
        for name, body in sorted(self.types.items()):
            kind = self.kind(name)[0]
            if kind in "ex":
                yield " ".join([f"={name}:{kind}"] + names(body))
            else:
                base = self.kind(body)[1]
                yield f"={name}:{kind}" + (f":{base}" if base else "")


def read(path, sha256, folder):
    if folder:
        data = (Path(folder) / path.rsplit("/", 1)[1]).read_bytes()
    else:
        with urllib.request.urlopen(RELEASES + path, timeout=60) as r:
            data = r.read()
    if hashlib.sha256(data).hexdigest() != sha256:
        print(f"note: {path} is not the file the tables were last made from")
    return data.decode("latin-1")


def main():
    folder = sys.argv[1] if len(sys.argv) > 1 else None
    out = Path(__file__).resolve().parent.parent / "src" / "schema"
    for name, path, sha256 in SCHEMAS:
        s = Express(read(path, sha256, folder))
        (out / f"{name}.txt").write_text("\n".join(s.lines()) + "\n", encoding="utf-8", newline="\n")
        print(name, len(s.entities), "entities", len(s.types), "types")


if __name__ == "__main__":
    main()
