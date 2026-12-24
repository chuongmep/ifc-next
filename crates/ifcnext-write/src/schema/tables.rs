//! Every entity and type of IFC2X3 TC1, IFC4 ADD2 TC1 and IFC4X3 ADD2, as the
//! EXPRESS files of buildingSMART define them: supertypes, attributes in file
//! order, enumeration values and select members.
//!
//! `tools/gen_schema.py` writes the tables (`ifc2x3.txt`, `ifc4.txt`,
//! `ifc4x3.txt`) and documents their format. Each is read once, on first use.
//! Names are upper case, as in a STEP file; attribute names keep their case.

use std::collections::HashMap;
use std::sync::OnceLock;

/// What an attribute or a type holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A string.
    Text,
    /// A real or any number.
    Real,
    /// A whole number.
    Integer,
    /// `.T.` or `.F.`
    Boolean,
    /// `.T.`, `.F.` or `.U.`
    Logical,
    /// One of the values of an enumeration.
    Enumeration,
    /// A reference to an entity.
    Entity,
    /// One of several types.
    Select,
    /// A list, set or array.
    Aggregate,
    /// Binary data.
    Binary,
}

impl Kind {
    fn parse(c: &str) -> Kind {
        match c {
            "s" => Kind::Text,
            "r" => Kind::Real,
            "i" => Kind::Integer,
            "b" => Kind::Boolean,
            "l" => Kind::Logical,
            "e" => Kind::Enumeration,
            "n" => Kind::Entity,
            "x" => Kind::Select,
            "a" => Kind::Aggregate,
            _ => Kind::Binary,
        }
    }
}

/// One explicit attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr {
    /// Its name, as the schema writes it.
    pub name: &'static str,
    /// What it holds.
    pub kind: Kind,
    /// The type the schema names: a defined type (`IFCLABEL`), an enumeration,
    /// an entity or a select; for an aggregate, the type of its items.
    pub ty: Option<&'static str>,
    /// Whether it may be left out (`$`).
    pub optional: bool,
}

impl Attr {
    /// The defined type or enumeration of a plain value; `None` for
    /// references, selects and aggregates.
    pub fn value_type(&self) -> Option<&'static str> {
        self.ty.filter(|_| !matches!(self.kind, Kind::Entity | Kind::Select | Kind::Aggregate))
    }
}

struct Entity {
    sup: Option<&'static str>,
    is_abstract: bool,
    attrs: Vec<Attr>,
    derived: Vec<&'static str>,
    inverse: Vec<&'static str>,
}

/// A defined type, an enumeration or a select.
#[derive(Clone, Debug)]
pub struct Type {
    /// What a value of the type is.
    pub kind: Kind,
    /// The defined type it is made from (`IFCLENGTHMEASURE` for
    /// `IFCPOSITIVELENGTHMEASURE`).
    pub base: Option<&'static str>,
    /// The values of an enumeration or the members of a select.
    pub items: Vec<&'static str>,
}

/// The entities and types of one schema.
pub struct Tables {
    entities: HashMap<&'static str, Entity>,
    types: HashMap<&'static str, Type>,
}

/// An attribute of an entity, found by name.
#[derive(Clone, Copy, Debug)]
pub enum Found {
    /// Explicit: its position and declaration.
    Explicit(usize, Attr),
    /// Derived (`*` in the file) or inverse: the file holds no value.
    NotStored,
}

impl Tables {
    fn parse(text: &'static str) -> Tables {
        let mut tables = Tables { entities: HashMap::new(), types: HashMap::new() };
        for line in text.lines() {
            let mut tokens = line.split(' ');
            let first = tokens.next().unwrap_or("");
            if let Some(head) = first.strip_prefix('=') {
                let mut parts = head.split(':');
                let name = parts.next().unwrap_or("");
                let kind = Kind::parse(parts.next().unwrap_or(""));
                tables.types.insert(name, Type { kind, base: parts.next(), items: tokens.collect() });
                continue;
            }
            let name = first.trim_start_matches('*');
            let sup = tokens.next().filter(|s| *s != "-");
            let mut e = Entity { sup, is_abstract: name != first, attrs: vec![], derived: vec![], inverse: vec![] };
            for token in tokens {
                if let Some(derived) = token.strip_prefix('!') {
                    e.derived.push(derived);
                } else if let Some(inverse) = token.strip_prefix('~') {
                    e.inverse.push(inverse);
                } else {
                    let mut parts = token.split(':');
                    let declared = parts.next().unwrap_or("");
                    let name = declared.trim_end_matches('?');
                    e.attrs.push(Attr { name, kind: Kind::parse(parts.next().unwrap_or("")), ty: parts.next(), optional: name != declared });
                }
            }
            tables.entities.insert(name, e);
        }
        tables
    }

    /// Whether the schema has the entity `ty`.
    pub fn has(&self, ty: &str) -> bool {
        self.entities.contains_key(ty)
    }

    /// Whether a file can have instances of `ty`: the schema has the entity
    /// and it is not abstract.
    pub fn is_concrete(&self, ty: &str) -> bool {
        self.entities.get(ty).is_some_and(|e| !e.is_abstract)
    }

    /// Every entity name, in no particular order.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.entities.keys().copied()
    }

    /// The defined type, enumeration or select `ty`.
    pub fn type_def(&self, ty: &str) -> Option<&Type> {
        self.types.get(ty)
    }

    /// The values of the enumeration `ty`; `None` when `ty` is not one.
    pub fn enumeration(&self, ty: &str) -> Option<&[&'static str]> {
        self.types.get(ty).filter(|t| t.kind == Kind::Enumeration).map(|t| t.items.as_slice())
    }

    /// The entity `ty` and its supertypes, `ty` first; empty when the schema
    /// does not have it.
    pub fn chain(&self, ty: &str) -> Vec<&'static str> {
        let first = self.entities.get_key_value(ty).map(|(name, _)| *name);
        std::iter::successors(first, |t| self.entities.get(t).and_then(|e| e.sup)).collect()
    }

    /// The defined type `ty` and the types it is made from, `ty` first; empty
    /// when the schema does not have it.
    pub fn bases(&self, ty: &str) -> Vec<&'static str> {
        let first = self.types.get_key_value(ty).map(|(name, _)| *name);
        std::iter::successors(first, |t| self.types.get(t).and_then(|d| d.base)).collect()
    }

    /// Whether `ty` is `sup` or one of its subtypes.
    pub fn is_a(&self, ty: &str, sup: &str) -> bool {
        self.chain(ty).contains(&sup)
    }

    /// Whether an entity or a value of the type `ty` may stand where the
    /// schema says `target`: the same type, a supertype, or a select that has
    /// one of these as a member, at any depth.
    pub fn accepts(&self, target: &str, ty: &str) -> bool {
        match self.types.get(target) {
            Some(select) if select.kind == Kind::Select => select.items.iter().any(|item| self.accepts(item, ty)),
            _ => target == ty || self.is_a(ty, target),
        }
    }

    /// Every explicit attribute of `ty` with its position in the file
    /// (inherited first), without those redeclared as derived.
    pub fn attributes(&self, ty: &str) -> Vec<(usize, Attr)> {
        let chain = self.chain(ty);
        let derived: Vec<&str> = chain.iter().flat_map(|t| self.entities[t].derived.iter().copied()).collect();
        let all = chain.iter().rev().flat_map(|t| &self.entities[t].attrs);
        all.enumerate().filter(|(_, a)| !derived.contains(&a.name)).map(|(i, a)| (i, *a)).collect()
    }

    /// How many attributes an instance of `ty` has in a file, the derived
    /// ones (`*`) included.
    pub fn attribute_count(&self, ty: &str) -> usize {
        self.chain(ty).iter().map(|t| self.entities[t].attrs.len()).sum()
    }

    /// The attribute `name` (exact case) of `ty`.
    pub fn find(&self, ty: &str, name: &str) -> Option<Found> {
        if self.chain(ty).iter().map(|t| &self.entities[t]).any(|e| e.derived.contains(&name) || e.inverse.contains(&name)) {
            return Some(Found::NotStored);
        }
        self.attributes(ty).into_iter().find(|(_, a)| a.name == name).map(|(i, a)| Found::Explicit(i, a))
    }

    /// The position of the attribute `name` (exact case) of `ty`.
    pub fn position(&self, ty: &str, name: &str) -> Option<usize> {
        match self.find(ty, name) {
            Some(Found::Explicit(i, _)) => Some(i),
            _ => None,
        }
    }
}

/// The tables of IFC2X3 TC1.
pub fn ifc2x3() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables::parse(include_str!("ifc2x3.txt")))
}

/// The tables of IFC4 ADD2 TC1.
pub fn ifc4() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables::parse(include_str!("ifc4.txt")))
}

/// The tables of IFC4X3 ADD2.
pub fn ifc4x3() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables::parse(include_str!("ifc4x3.txt")))
}

/// The tables of the three schemas, the newest first.
pub fn all() -> [&'static Tables; 3] {
    [ifc4x3(), ifc4(), ifc2x3()]
}

/// The tables for the schema a file names (`IFC2X3`, `IFC4`, `IFC4X3_ADD2`,
/// ...): IFC4 when it names none of them.
pub fn of(schema: &str) -> &'static Tables {
    let s = schema.trim().to_ascii_uppercase();
    if s.starts_with("IFC2X") {
        ifc2x3()
    } else if s.starts_with("IFC4X") {
        ifc4x3()
    } else {
        ifc4()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers of the published EXPRESS files.
    #[test]
    fn every_entity_and_type_is_there() {
        let size = |t: &Tables| (t.entities.len(), t.types.len());
        assert_eq!(size(ifc2x3()), (653, 327));
        assert_eq!(size(ifc4()), (776, 397));
        assert_eq!(size(ifc4x3()), (876, 436));
    }

    /// Every name the tables use is defined in the same schema.
    #[test]
    fn no_name_is_undefined() {
        for t in all() {
            let known = |n: &str| t.has(n) || t.types.contains_key(n);
            for (name, e) in &t.entities {
                assert!(e.sup.is_none_or(|s| t.has(s)), "{name}");
                for a in &e.attrs {
                    assert!(a.ty.is_none_or(known), "{name}.{}: {:?}", a.name, a.ty);
                    assert!(a.kind != Kind::Enumeration || a.ty.is_some_and(|ty| t.enumeration(ty).is_some()), "{name}.{}", a.name);
                }
            }
            for (name, ty) in &t.types {
                assert!(ty.kind != Kind::Select || ty.items.iter().all(|i| known(i)), "{name}");
                assert_eq!(ty.items.is_empty(), !matches!(ty.kind, Kind::Select | Kind::Enumeration), "{name}");
            }
        }
    }

    #[test]
    fn attributes_with_inheritance() {
        let s = of("IFC4");
        let a = s.attributes("IFCWALL");
        assert_eq!((a[0].1.name, a[0].1.optional), ("GlobalId", false));
        assert_eq!((a[2].1.name, a[2].1.optional), ("Name", true));
        assert_eq!(a.last().unwrap().1.name, "PredefinedType");
        assert_eq!(s.position("IFCTASK", "IsMilestone"), Some(9));
        // a DERIVE attribute (Dim) is not in the file
        assert!(!matches!(s.find("IFCCARTESIANPOINT", "Dim"), Some(Found::Explicit(..))));
        assert!(matches!(s.find("IFCWALL", "ContainedInStructure"), Some(Found::NotStored)));
        assert!(s.find("IFCWALL", "Foo").is_none());
        assert!(s.is_a("IFCDOORPANELPROPERTIES", "IFCPREDEFINEDPROPERTYSET"));
        // IfcSIUnit.Dimensions is derived: it has a place in the file, but no value
        assert!(s.attributes("IFCSIUNIT").iter().all(|(_, a)| a.name != "Dimensions"));
        assert_eq!((s.attribute_count("IFCSIUNIT"), s.position("IFCSIUNIT", "Name")), (4, Some(3)));
        assert_eq!(of("IFC2X3").position("IFCCLASSIFICATIONREFERENCE", "ItemReference"), Some(1));
        assert!(of("IFC4X3_ADD2").has("IFCROAD"));
    }

    #[test]
    fn types_and_abstract_entities() {
        let s = of("IFC4X3");
        assert!(s.is_concrete("IFCWALL") && !s.is_concrete("IFCELEMENT") && !s.is_concrete("IFCNOTHING"));
        assert!(s.enumeration("IFCWALLTYPEENUM").unwrap().contains(&"RETAININGWALL"));
        assert!(s.enumeration("IFCLABEL").is_none());
        assert_eq!(s.type_def("IFCPOSITIVELENGTHMEASURE").unwrap().kind, Kind::Real);
        let kind = |t: &Tables| t.type_def("IFCCOUNTMEASURE").unwrap().kind;
        assert_eq!((kind(ifc4()), kind(s)), (Kind::Real, Kind::Integer), "IFC4X3 counts in whole numbers");
        let placement = s.attributes("IFCWALL")[5].1;
        assert_eq!((placement.kind, placement.ty, placement.value_type()), (Kind::Entity, Some("IFCOBJECTPLACEMENT"), None));
    }
}
