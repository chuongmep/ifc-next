//! The explicit attributes of every entity of IFC2X3, IFC4 and IFC4X3, for
//! the IDS attribute facet (an IDS may name any attribute of any entity) and
//! the predefined property sets of the property facet.
//!
//! The tables are written by `tools/gen_ids_schema.py` from ifcopenshell's
//! schemas; each is read once, on first use.

use ifcnext::FxMap;
use std::sync::OnceLock;

/// What an attribute holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Real,
    Integer,
    Boolean,
    Logical,
    Enumeration,
    Entity,
    Select,
    Aggregate,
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
#[derive(Clone, Copy, Debug)]
pub struct Attr {
    pub name: &'static str,
    pub kind: Kind,
    /// The defined type or enumeration (`IFCLABEL`, `IFCDOORPANELOPERATIONENUM`).
    pub ty: Option<&'static str>,
}

struct Entity {
    sup: Option<&'static str>,
    attrs: Vec<Attr>,
    derived: Vec<&'static str>,
    inverse: Vec<&'static str>,
}

/// One schema's entities.
pub struct Schema {
    map: FxMap<&'static str, Entity>,
}

/// An attribute of an entity, as the IDS sees it.
pub enum Found {
    /// Explicit: its position and declaration.
    Explicit(usize, Attr),
    /// Derived (`*` in the file) or inverse: there is nothing to check.
    NotCheckable,
}

impl Schema {
    fn parse(text: &'static str) -> Schema {
        let mut map = FxMap::default();
        for line in text.lines() {
            let mut it = line.split(' ');
            let (Some(name), Some(sup)) = (it.next(), it.next()) else { continue };
            let mut e = Entity { sup: (sup != "-").then_some(sup), attrs: Vec::new(), derived: Vec::new(), inverse: Vec::new() };
            for tok in it {
                if let Some(d) = tok.strip_prefix('!') {
                    e.derived.push(d);
                } else if let Some(i) = tok.strip_prefix('~') {
                    e.inverse.push(i);
                } else {
                    let mut p = tok.split(':');
                    let n = p.next().unwrap_or("");
                    let k = Kind::parse(p.next().unwrap_or(""));
                    e.attrs.push(Attr { name: n, kind: k, ty: p.next() });
                }
            }
            map.insert(name, e);
        }
        Schema { map }
    }

    /// Whether the schema has the entity (upper case).
    pub fn has(&self, ty: &str) -> bool {
        self.map.contains_key(ty)
    }

    /// Every entity name.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.map.keys().copied()
    }

    /// The entity and its supertypes, the entity first.
    pub fn chain(&self, ty: &str) -> Vec<&'static str> {
        let mut out = Vec::new();
        let mut cur = self.map.get_key_value(ty).map(|(k, _)| *k);
        while let Some(t) = cur {
            if out.len() > 64 {
                break;
            }
            out.push(t);
            cur = self.map.get(t).and_then(|e| e.sup);
        }
        out
    }

    /// Whether `ty` is `sup` or one of its subtypes.
    pub fn is_a(&self, ty: &str, sup: &str) -> bool {
        self.chain(ty).contains(&sup)
    }

    /// Every explicit attribute of `ty` in file order (inherited first), with
    /// those redeclared as derived left out.
    pub fn attributes(&self, ty: &str) -> Vec<(usize, Attr)> {
        let chain = self.chain(ty);
        let derived: Vec<&str> = chain.iter().filter_map(|t| self.map.get(t)).flat_map(|e| e.derived.iter().copied()).collect();
        let mut out = Vec::new();
        let mut i = 0;
        for t in chain.iter().rev() {
            for a in &self.map[t].attrs {
                if !derived.contains(&a.name) {
                    out.push((i, *a));
                }
                i += 1;
            }
        }
        out
    }

    /// The attribute `name` (exact case) of `ty`.
    pub fn find(&self, ty: &str, name: &str) -> Option<Found> {
        let chain = self.chain(ty);
        let entities: Vec<&Entity> = chain.iter().filter_map(|t| self.map.get(t)).collect();
        if entities.iter().any(|e| e.derived.contains(&name) || e.inverse.contains(&name)) {
            return Some(Found::NotCheckable);
        }
        self.attributes(ty).into_iter().find(|(_, a)| a.name == name).map(|(i, a)| Found::Explicit(i, a))
    }

    /// The position of attribute `name` of `ty`.
    pub fn position(&self, ty: &str, name: &str) -> Option<usize> {
        match self.find(ty, name) {
            Some(Found::Explicit(i, _)) => Some(i),
            _ => None,
        }
    }
}

static IFC2X3: OnceLock<Schema> = OnceLock::new();
static IFC4: OnceLock<Schema> = OnceLock::new();
static IFC4X3: OnceLock<Schema> = OnceLock::new();

/// The tables of the schema a model names (`IFC2X3`, `IFC4`, `IFC4X3_ADD2`, ...):
/// IFC4 when it names none of them.
pub fn of(schema: &str) -> &'static Schema {
    let s = schema.to_ascii_uppercase();
    if s.starts_with("IFC2X3") {
        IFC2X3.get_or_init(|| Schema::parse(include_str!("schema/ifc2x3.txt")))
    } else if s.starts_with("IFC4X") {
        IFC4X3.get_or_init(|| Schema::parse(include_str!("schema/ifc4x3.txt")))
    } else {
        IFC4.get_or_init(|| Schema::parse(include_str!("schema/ifc4.txt")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_with_inheritance() {
        let s = of("IFC4");
        let a = s.attributes("IFCWALL");
        assert_eq!(a[0].1.name, "GlobalId");
        assert_eq!(a[2].1.name, "Name");
        assert_eq!(a.last().unwrap().1.name, "PredefinedType");
        assert_eq!(s.position("IFCTASK", "IsMilestone"), Some(9));
        // a DERIVE attribute (Dim) is not explicit: unknown to the tables, it fails like one
        assert!(!matches!(s.find("IFCCARTESIANPOINT", "Dim"), Some(Found::Explicit(..))));
        assert!(matches!(s.find("IFCWALL", "ContainedInStructure"), Some(Found::NotCheckable)));
        assert!(s.find("IFCWALL", "Foo").is_none());
        assert!(s.is_a("IFCDOORPANELPROPERTIES", "IFCPREDEFINEDPROPERTYSET"));
        // IfcSIUnit.Dimensions is derived: not among the attributes
        assert!(s.attributes("IFCSIUNIT").iter().all(|(_, a)| a.name != "Dimensions"));
        assert_eq!(of("IFC2X3").position("IFCCLASSIFICATIONREFERENCE", "ItemReference"), Some(1));
        assert!(of("IFC4X3_ADD2").has("IFCROAD"));
    }
}
