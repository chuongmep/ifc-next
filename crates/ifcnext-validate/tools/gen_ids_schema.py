"""Write src/ids/schema/*.txt: the explicit attributes of every IFC entity,
for the IDS attribute facet (an IDS may name any attribute of any entity).

Needs ifcopenshell (pip install ifcopenshell). Run from the crate folder:

    python tools/gen_ids_schema.py

One line per entity:

    ENTITY SUPERTYPE attr attr ...

The supertype is `-` for a root entity. Each `attr` is `Name:kind`, or
`Name:kind:TYPE` with the attribute's defined type or enumeration (for the
IDS dataType, and so that a measure can be converted to SI units), with
kinds:

    s text   r real   i integer   b boolean   l logical   e enumeration
    n entity   x select   a aggregate   y binary

and `!Name` marks an inherited attribute this entity redeclares as derived,
`~Name` an inverse attribute (neither can be checked by an IDS).
"""

from pathlib import Path

import ifcopenshell
import ifcopenshell.ifcopenshell_wrapper as w

SIMPLE = {"string": "s", "real": "r", "number": "r", "integer": "i", "boolean": "b", "logical": "l", "binary": "y"}


def kind(t, named=None):
    """(kind, outermost defined type or enumeration name) of a parameter type."""
    if isinstance(t, w.simple_type):
        return SIMPLE[t.declared_type()], named
    if isinstance(t, w.aggregation_type):
        return "a", None
    if isinstance(t, w.named_type):
        d = t.declared_type()
        if isinstance(d, w.entity):
            return "n", None
        if isinstance(d, w.select_type):
            return "x", None
        if isinstance(d, w.enumeration_type):
            return "e", d.name().upper()
        if isinstance(d, w.type_declaration):
            return kind(d.declared_type(), named or d.name().upper())
    raise ValueError(f"unknown type {t}")


def main():
    out = Path(__file__).resolve().parent.parent / "src" / "ids" / "schema"
    out.mkdir(parents=True, exist_ok=True)
    for name, file in [("IFC2X3", "ifc2x3"), ("IFC4", "ifc4"), ("IFC4X3_ADD2", "ifc4x3")]:
        s = w.schema_by_name(name)
        lines = []
        for e in sorted(s.entities(), key=lambda e: e.name().upper()):
            sup = e.supertype()
            parts = [e.name().upper(), sup.name().upper() if sup else "-"]
            for a in e.attributes():
                k, m = kind(a.type_of_attribute())
                parts.append(f"{a.name()}:{k}" + (f":{m}" if m else ""))
            # derived: redeclared here, not in the supertype
            all_attrs = e.all_attributes()
            der = e.derived()
            sup_der = sup.derived() if sup else []
            for i, a in enumerate(all_attrs):
                if der[i] and not (i < len(sup_der) and sup_der[i]):
                    parts.append("!" + a.name())
            own_inv = {i.name() for i in e.all_inverse_attributes()} - ({i.name() for i in sup.all_inverse_attributes()} if sup else set())
            parts.extend("~" + i for i in sorted(own_inv))
            lines.append(" ".join(parts))
        (out / f"{file}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        print(file, len(lines), "entities")


if __name__ == "__main__":
    main()
