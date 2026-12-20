//! Relations between the entities of a model, read from the IFC
//! relationship entities once per run, and only those a rule set uses.
//!
//! | Relation | IFC |
//! |---|---|
//! | `[Type]`, `[Occurrences]` | `IfcRelDefinesByType` |
//! | `[Host]`, `[Openings]`, `[Fillings]` | `IfcRelVoidsElement`, `IfcRelFillsElement` |
//! | `[Container]`, `[Contains]`, `[Storey]`, `[Building]`, `[Site]`, `[Space]` | `IfcRelContainedInSpatialStructure`, `IfcRelAggregates` |
//! | `[Parent]`, `[Parts]`, `[Nested]` | `IfcRelAggregates`, `IfcRelNests` |
//! | `[Boundaries]`, `[Spaces]` | `IfcRelSpaceBoundary` |
//! | `[Groups]`, `[Systems]`, `[Zones]`, `[Members]` | `IfcRelAssignsToGroup` |
//! | `[Ports]`, `[ConnectedTo]` | `IfcRelNests`, `IfcRelConnectsPortToElement`, `IfcRelConnectsPorts` |
//! | `[Materials]` | `IfcRelAssociatesMaterial` (the type's when the occurrence has none) |
//! | `[Classifications]` | `IfcRelAssociatesClassification` (the type's when the occurrence has none) |
//!
//! Attribute positions are those of IFC2X3, IFC4 and IFC4X3 alike.

use ifcnext::{FxMap, FxSet, Model};

/// Relations a rule can follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rel {
    /// Type object (`IfcRelDefinesByType`).
    Type,
    /// Occurrences of a type object.
    Occurrences,
    /// The element whose opening this element fills (a door's wall), or an
    /// opening's host.
    Host,
    /// Openings cut into the element.
    Openings,
    /// Doors, windows, ... filling the element's openings.
    Fillings,
    /// Direct spatial container (storey, space, building).
    Container,
    /// Elements contained in a spatial element.
    Contains,
    /// The storey above the element.
    Storey,
    /// The building above the element.
    Building,
    /// The site above the element.
    Site,
    /// The space above the element.
    Space,
    /// Spaces the element is in or bounds.
    Spaces,
    /// Whole of an aggregation, or the host of a nesting.
    Parent,
    /// Parts of an aggregation.
    Parts,
    /// Nested objects (ports, parts of a nested assembly).
    Nested,
    /// A space's bounding elements; an element's bounded spaces.
    Boundaries,
    /// Groups the object is assigned to.
    Groups,
    /// First system the object is in.
    System,
    /// Systems (`IfcSystem` and subtypes, circuits) the object is in.
    Systems,
    /// Zones (`IfcZone`) the object is in.
    Zones,
    /// Members of a group, system or zone.
    Members,
    /// Distribution ports of an element.
    Ports,
    /// Ports connected to a port; elements connected to an element by ports.
    ConnectedTo,
    /// First material.
    Material1,
    /// Materials (`IfcMaterial`) of layers, profiles, constituents, lists.
    Materials,
    /// First classification reference.
    Classification,
    /// Classification references.
    Classifications,
    /// The project.
    Project,
}

impl Rel {
    /// Relation named `name` (case, spaces and underscores ignored).
    pub fn named(name: &str) -> Option<Rel> {
        let mut n = name.to_ascii_lowercase();
        n.retain(|c| c != ' ' && c != '_');
        Some(match n.as_str() {
            "type" | "typeobject" | "familysymbol" => Rel::Type,
            "occurrences" | "instances" => Rel::Occurrences,
            "host" => Rel::Host,
            "openings" => Rel::Openings,
            "fillings" | "inserts" | "fills" => Rel::Fillings,
            "container" => Rel::Container,
            "contains" | "containedelements" => Rel::Contains,
            "storey" | "level" | "buildingstorey" => Rel::Storey,
            "building" => Rel::Building,
            "site" => Rel::Site,
            "space" | "room" => Rel::Space,
            "spaces" | "rooms" => Rel::Spaces,
            "parent" | "whole" | "assembly" => Rel::Parent,
            "parts" | "children" => Rel::Parts,
            "nested" => Rel::Nested,
            "boundaries" => Rel::Boundaries,
            "groups" => Rel::Groups,
            "system" => Rel::System,
            "systems" => Rel::Systems,
            "zones" => Rel::Zones,
            "members" => Rel::Members,
            "ports" => Rel::Ports,
            "connectedto" | "connected" => Rel::ConnectedTo,
            "materials" => Rel::Materials,
            "material1" | "firstmaterial" => Rel::Material1,
            "classification" => Rel::Classification,
            "classifications" => Rel::Classifications,
            "project" => Rel::Project,
            _ => return None,
        })
    }

    /// Whether the relation gives one element (or null) rather than a list.
    pub fn single(self) -> bool {
        matches!(
            self,
            Rel::Type | Rel::Host | Rel::Container | Rel::Storey | Rel::Building | Rel::Site | Rel::Space | Rel::Parent | Rel::System | Rel::Material1 | Rel::Classification | Rel::Project
        )
    }

    /// Relationship tables this relation reads.
    pub fn needs(self) -> GraphNeed {
        let mut n = GraphNeed::default();
        match self {
            Rel::Type | Rel::Occurrences => n.types = true,
            Rel::Host | Rel::Openings | Rel::Fillings => n.openings = true,
            Rel::Container | Rel::Contains | Rel::Storey | Rel::Building | Rel::Site | Rel::Space | Rel::Parent | Rel::Parts | Rel::Nested => n.spatial = true,
            Rel::Spaces => {
                n.spatial = true;
                n.boundaries = true;
            }
            Rel::Boundaries => n.boundaries = true,
            Rel::Groups | Rel::System | Rel::Systems | Rel::Zones | Rel::Members => n.groups = true,
            Rel::Ports | Rel::ConnectedTo => {
                n.spatial = true;
                n.ports = true;
            }
            Rel::Material1 | Rel::Materials => {
                n.materials = true;
                n.types = true;
            }
            Rel::Classification | Rel::Classifications => {
                n.classes = true;
                n.types = true;
            }
            Rel::Project => {}
        }
        n
    }
}

/// Which relationship tables to read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphNeed {
    pub types: bool,
    pub openings: bool,
    pub spatial: bool,
    pub boundaries: bool,
    pub groups: bool,
    pub ports: bool,
    pub materials: bool,
    pub classes: bool,
}

impl GraphNeed {
    /// Union.
    pub fn or(self, o: GraphNeed) -> GraphNeed {
        GraphNeed {
            types: self.types || o.types,
            openings: self.openings || o.openings,
            spatial: self.spatial || o.spatial,
            boundaries: self.boundaries || o.boundaries,
            groups: self.groups || o.groups,
            ports: self.ports || o.ports,
            materials: self.materials || o.materials,
            classes: self.classes || o.classes,
        }
    }
}

type Multi = FxMap<u64, Vec<u64>>;

/// The relationship tables of one model.
#[derive(Default)]
pub struct Graph {
    type_of: FxMap<u64, u64>,
    occurrences: Multi,
    opening_host: FxMap<u64, u64>,
    openings: Multi,
    filled_opening: FxMap<u64, u64>,
    fillers: Multi,
    contained_in: FxMap<u64, u64>,
    contains: Multi,
    agg_parent: FxMap<u64, u64>,
    agg_parts: Multi,
    nest_parent: FxMap<u64, u64>,
    nested: Multi,
    boundaries: Multi,
    groups: Multi,
    members: Multi,
    port_owner: FxMap<u64, u64>,
    ports: Multi,
    port_links: Multi,
    material: FxMap<u64, u64>,
    classes: Multi,
    project: Option<u64>,
}

/// `rel.args[at]` as a list of references (a single reference is a list of one).
fn refs(a: &[ifcnext::Value], at: usize) -> Vec<u64> {
    match a.get(at) {
        Some(v) if v.as_list().is_some() => v.as_refs(),
        Some(v) => v.as_ref().into_iter().collect(),
        None => Vec::new(),
    }
}

/// `(relating, related)` pairs of relationship type `ty`.
fn pairs(m: &Model, ty: &str, relating: usize, related: usize, mut f: impl FnMut(u64, u64)) {
    for e in m.by_type(ty) {
        let Ok(a) = e.args() else { continue };
        let rs = refs(&a, relating);
        for r in rs {
            for o in refs(&a, related) {
                if o != r {
                    f(r, o);
                }
            }
        }
    }
}

fn push(map: &mut Multi, k: u64, v: u64) {
    map.entry(k).or_default().push(v);
}

/// Keep the first of each value (all at once: a storey can contain 100 000 elements).
fn each_once(map: &mut Multi) {
    let mut seen = FxSet::default();
    for list in map.values_mut() {
        seen.clear();
        list.retain(|v| seen.insert(*v));
    }
}

/// Longest walk up the spatial tree.
const MAX_DEPTH: usize = 64;

impl Graph {
    /// Read the tables `need` asks for.
    pub fn build(m: &Model, need: GraphNeed) -> Graph {
        let mut g = Graph { project: m.by_type("IFCPROJECT").next().map(|e| e.id()), ..Graph::default() };
        if need.types {
            pairs(m, "IFCRELDEFINESBYTYPE", 5, 4, |t, o| {
                g.type_of.entry(o).or_insert(t);
                push(&mut g.occurrences, t, o);
            });
        }
        if need.openings {
            // IfcRelVoidsElement(RelatingBuildingElement 4, RelatedOpeningElement 5)
            pairs(m, "IFCRELVOIDSELEMENT", 4, 5, |h, o| {
                g.opening_host.entry(o).or_insert(h);
                push(&mut g.openings, h, o);
            });
            // IfcRelFillsElement(RelatingOpeningElement 4, RelatedBuildingElement 5)
            pairs(m, "IFCRELFILLSELEMENT", 4, 5, |o, f| {
                g.filled_opening.entry(f).or_insert(o);
                push(&mut g.fillers, o, f);
            });
        }
        if need.spatial {
            pairs(m, "IFCRELCONTAINEDINSPATIALSTRUCTURE", 5, 4, |s, e| {
                g.contained_in.entry(e).or_insert(s);
                push(&mut g.contains, s, e);
            });
            pairs(m, "IFCRELAGGREGATES", 4, 5, |w, p| {
                g.agg_parent.entry(p).or_insert(w);
                push(&mut g.agg_parts, w, p);
            });
            pairs(m, "IFCRELNESTS", 4, 5, |w, p| {
                g.nest_parent.entry(p).or_insert(w);
                push(&mut g.nested, w, p);
            });
        }
        if need.boundaries {
            // IfcRelSpaceBoundary(RelatingSpace 4, RelatedBuildingElement 5, ...) and subtypes
            for ty in ["IFCRELSPACEBOUNDARY", "IFCRELSPACEBOUNDARY1STLEVEL", "IFCRELSPACEBOUNDARY2NDLEVEL"] {
                pairs(m, ty, 4, 5, |s, e| {
                    push(&mut g.boundaries, s, e);
                    push(&mut g.boundaries, e, s);
                });
            }
        }
        if need.groups {
            // IfcRelAssignsToGroup(RelatedObjects 4, RelatedObjectsType 5, RelatingGroup 6) and its subtype
            for ty in ["IFCRELASSIGNSTOGROUP", "IFCRELASSIGNSTOGROUPBYFACTOR"] {
                pairs(m, ty, 6, 4, |gr, o| {
                    push(&mut g.groups, o, gr);
                    push(&mut g.members, gr, o);
                });
            }
        }
        if need.ports {
            // IFC4: ports nested in their element
            for (&w, parts) in &g.nested {
                for &p in parts {
                    if m.type_of(p).is_some_and(is_port) {
                        g.port_owner.entry(p).or_insert(w);
                        push(&mut g.ports, w, p);
                    }
                }
            }
            // IFC2X3: IfcRelConnectsPortToElement(RelatingPort 4, RelatedElement 5)
            pairs(m, "IFCRELCONNECTSPORTTOELEMENT", 4, 5, |p, e| {
                g.port_owner.entry(p).or_insert(e);
                push(&mut g.ports, e, p);
            });
            // IfcRelConnectsPorts(RelatingPort 4, RelatedPort 5, RealizingElement 6)
            pairs(m, "IFCRELCONNECTSPORTS", 4, 5, |a, b| {
                push(&mut g.port_links, a, b);
                push(&mut g.port_links, b, a);
            });
        }
        if need.materials {
            pairs(m, "IFCRELASSOCIATESMATERIAL", 5, 4, |s, o| {
                g.material.entry(o).or_insert(s);
            });
        }
        if need.classes {
            pairs(m, "IFCRELASSOCIATESCLASSIFICATION", 5, 4, |c, o| push(&mut g.classes, o, c));
        }
        for map in [&mut g.occurrences, &mut g.openings, &mut g.fillers, &mut g.contains, &mut g.agg_parts, &mut g.nested, &mut g.boundaries, &mut g.groups, &mut g.members, &mut g.ports, &mut g.port_links, &mut g.classes] {
            each_once(map);
        }
        g
    }

    /// The spatial element that contains `id` (IfcRelContainedInSpatialStructure),
    /// or that contains the whole it is a part of (aggregated, nested: a curtain
    /// wall panel, a port). Spatial elements themselves are aggregated, not
    /// contained: a building has no container (its site is its `[Parent]`).
    fn container(&self, id: u64) -> Option<u64> {
        let mut x = id;
        for _ in 0..64 {
            if let Some(c) = self.contained_in.get(&x) {
                return Some(*c);
            }
            x = *self.agg_parent.get(&x).or_else(|| self.nest_parent.get(&x))?;
        }
        None
    }

    /// Spatial parent: the container, else the whole of an aggregation.
    fn spatial_parent(&self, id: u64) -> Option<u64> {
        self.contained_in.get(&id).or_else(|| self.agg_parent.get(&id)).or_else(|| self.nest_parent.get(&id)).copied()
    }

    /// First spatial ancestor (not `id` itself) of entity type `ty`.
    fn ancestor(&self, m: &Model, id: u64, ty: &str) -> Option<u64> {
        let mut cur = id;
        for _ in 0..MAX_DEPTH {
            let n = self.spatial_parent(cur)?;
            if m.type_of(n) == Some(ty) {
                return Some(n);
            }
            cur = n;
        }
        None
    }

    /// The elements `rel` leads to from `id`, in a stable order, each once.
    pub fn follow(&self, m: &Model, id: u64, rel: Rel) -> Vec<u64> {
        let one = |o: Option<&u64>| o.copied().into_iter().collect::<Vec<_>>();
        let many = |o: Option<&Vec<u64>>| o.cloned().unwrap_or_default();
        match rel {
            Rel::Type => one(self.type_of.get(&id)),
            Rel::Occurrences => many(self.occurrences.get(&id)),
            Rel::Host => {
                if let Some(h) = self.opening_host.get(&id) {
                    return vec![*h];
                }
                self.filled_opening.get(&id).and_then(|o| self.opening_host.get(o)).copied().into_iter().collect()
            }
            Rel::Openings => many(self.openings.get(&id)),
            Rel::Fillings => {
                let mut out = Vec::new();
                for o in self.openings.get(&id).into_iter().flatten() {
                    for f in self.fillers.get(o).into_iter().flatten() {
                        if !out.contains(f) {
                            out.push(*f);
                        }
                    }
                }
                out
            }
            Rel::Container => self.container(id).into_iter().collect(),
            Rel::Contains => many(self.contains.get(&id)),
            Rel::Storey => self.ancestor(m, id, "IFCBUILDINGSTOREY").into_iter().collect(),
            Rel::Building => self.ancestor(m, id, "IFCBUILDING").into_iter().collect(),
            Rel::Site => self.ancestor(m, id, "IFCSITE").into_iter().collect(),
            Rel::Space => self.ancestor(m, id, "IFCSPACE").into_iter().collect(),
            Rel::Spaces => {
                let mut out: Vec<u64> = self.ancestor(m, id, "IFCSPACE").into_iter().collect();
                for s in self.boundaries.get(&id).into_iter().flatten() {
                    if m.type_of(*s) == Some("IFCSPACE") && !out.contains(s) {
                        out.push(*s);
                    }
                }
                out
            }
            Rel::Parent => self.agg_parent.get(&id).or_else(|| self.nest_parent.get(&id)).copied().into_iter().collect(),
            Rel::Parts => many(self.agg_parts.get(&id)),
            Rel::Nested => many(self.nested.get(&id)),
            Rel::Boundaries => many(self.boundaries.get(&id)),
            Rel::Groups => many(self.groups.get(&id)),
            Rel::Systems | Rel::System => {
                let v: Vec<u64> = self.groups.get(&id).into_iter().flatten().copied().filter(|g| m.type_of(*g).is_some_and(is_system)).collect();
                if rel == Rel::System {
                    v.into_iter().take(1).collect()
                } else {
                    v
                }
            }
            Rel::Zones => self.groups.get(&id).into_iter().flatten().copied().filter(|g| m.type_of(*g) == Some("IFCZONE")).collect(),
            Rel::Members => many(self.members.get(&id)),
            Rel::Ports => many(self.ports.get(&id)),
            Rel::ConnectedTo => {
                if m.type_of(id).is_some_and(is_port) {
                    return many(self.port_links.get(&id));
                }
                let mut out = Vec::new();
                for p in self.ports.get(&id).into_iter().flatten() {
                    for q in self.port_links.get(p).into_iter().flatten() {
                        if let Some(o) = self.port_owner.get(q) {
                            if *o != id && !out.contains(o) {
                                out.push(*o);
                            }
                        }
                    }
                }
                out
            }
            Rel::Materials | Rel::Material1 => {
                let sel = self.material.get(&id).or_else(|| self.type_of.get(&id).and_then(|t| self.material.get(t)));
                let v = sel.map(|s| ifcnext::common::material_ids(m, *s)).unwrap_or_default();
                if rel == Rel::Material1 {
                    v.into_iter().take(1).collect()
                } else {
                    v
                }
            }
            Rel::Classifications | Rel::Classification => {
                let v = self.classes.get(&id).or_else(|| self.type_of.get(&id).and_then(|t| self.classes.get(t))).cloned().unwrap_or_default();
                if rel == Rel::Classification {
                    v.into_iter().take(1).collect()
                } else {
                    v
                }
            }
            Rel::Project => self.project.into_iter().collect(),
        }
    }
}

/// `IfcPort` and subtypes.
pub fn is_port(ty: &str) -> bool {
    matches!(ty, "IFCDISTRIBUTIONPORT" | "IFCPORT" | "IFCFLOWINSTRUMENTPORT")
}

/// `IfcSystem` and subtypes (zones are groups, not systems).
pub fn is_system(ty: &str) -> bool {
    matches!(
        ty,
        "IFCSYSTEM" | "IFCDISTRIBUTIONSYSTEM" | "IFCDISTRIBUTIONCIRCUIT" | "IFCBUILDINGSYSTEM" | "IFCBUILTSYSTEM" | "IFCELECTRICALCIRCUIT" | "IFCSTRUCTURALANALYSISMODEL"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(Rel::named("Type"), Some(Rel::Type));
        assert_eq!(Rel::named("connected_to"), Some(Rel::ConnectedTo));
        assert_eq!(Rel::named("Connected To"), Some(Rel::ConnectedTo));
        assert_eq!(Rel::named("Mark"), None);
        assert!(Rel::Host.single());
        assert!(!Rel::Ports.single());
        assert!(Rel::Materials.needs().types, "the type's materials are the fallback");
    }
}
