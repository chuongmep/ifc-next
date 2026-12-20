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

/// Entities with a list of others each.
pub(crate) type Multi = FxMap<u64, Vec<u64>>;

/// The relationship tables of one model.
#[derive(Default)]
pub struct Graph {
    pub(crate) type_of: FxMap<u64, u64>,
    occurrences: Multi,
    pub(crate) opening_host: FxMap<u64, u64>,
    openings: Multi,
    pub(crate) filled_opening: FxMap<u64, u64>,
    fillers: Multi,
    pub(crate) contained_in: FxMap<u64, u64>,
    contains: Multi,
    pub(crate) agg_parent: FxMap<u64, u64>,
    agg_parts: Multi,
    pub(crate) nest_parent: FxMap<u64, u64>,
    nested: Multi,
    boundaries: Multi,
    pub(crate) groups: Multi,
    members: Multi,
    port_owner: FxMap<u64, u64>,
    ports: Multi,
    port_links: Multi,
    pub(crate) material: FxMap<u64, u64>,
    pub(crate) classes: Multi,
    project: Option<u64>,
}

/// A relationship entity, and the attributes that hold its two sides.
pub(crate) struct Relationship {
    pub ty: &'static str,
    /// Position of the one side: the type, the host, the whole, the group.
    pub relating: usize,
    /// Position of the other side: the occurrences, the parts.
    pub related: usize,
}

impl Relationship {
    pub(crate) const fn new(ty: &'static str, relating: usize, related: usize) -> Relationship {
        Relationship { ty, relating, related }
    }

    /// Call `f` with each pair `(relating, related)`.
    pub(crate) fn each_pair(&self, m: &Model, mut f: impl FnMut(u64, u64)) {
        for e in m.by_type(self.ty) {
            let Ok(args) = e.args() else { continue };
            for relating in refs(&args, self.relating) {
                for related in refs(&args, self.related) {
                    if related != relating {
                        f(relating, related);
                    }
                }
            }
        }
    }
}

/// `args[at]` as a list of references (a single reference is a list of one).
pub(crate) fn refs(args: &[ifcnext::Value], at: usize) -> Vec<u64> {
    match args.get(at) {
        Some(v) if v.as_list().is_some() => v.as_refs(),
        Some(v) => v.as_ref().into_iter().collect(),
        None => Vec::new(),
    }
}

pub(crate) fn push(map: &mut Multi, k: u64, v: u64) {
    map.entry(k).or_default().push(v);
}

/// Keep the first of each value (all at once: a storey can contain 100 000 elements).
pub(crate) fn each_once(map: &mut Multi) {
    let mut seen = FxSet::default();
    for list in map.values_mut() {
        seen.clear();
        list.retain(|v| seen.insert(*v));
    }
}

/// What [`Graph::read`] keeps of a relationship.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sides {
    /// From a part to its whole, and from a whole to its parts.
    Both,
    /// Only from a part to its whole: less to build.
    ToWhole,
}

impl Sides {
    /// Read a relationship in which a part has one whole (the first given).
    fn read(self, m: &Model, relationship: &Relationship, whole_of: &mut FxMap<u64, u64>, parts_of: &mut Multi) {
        relationship.each_pair(m, |whole, part| {
            whole_of.entry(part).or_insert(whole);
            if self == Sides::Both {
                push(parts_of, whole, part);
            }
        });
    }
}

/// Longest walk up the spatial tree.
const MAX_DEPTH: usize = 64;

impl Graph {
    /// Read the tables `need` asks for.
    pub fn build(m: &Model, need: GraphNeed) -> Graph {
        Graph::read(m, need, Sides::Both)
    }

    /// The tables `need` asks for, but only from a part to its whole
    /// (`Occurrences`, `Parts`, `Members`, ... lead nowhere).
    pub(crate) fn build_upward(m: &Model, need: GraphNeed) -> Graph {
        Graph::read(m, need, Sides::ToWhole)
    }

    fn read(m: &Model, need: GraphNeed, sides: Sides) -> Graph {
        let mut g = Graph { project: m.by_type("IFCPROJECT").next().map(|e| e.id()), ..Graph::default() };
        if need.types {
            sides.read(m, &Relationship::new("IFCRELDEFINESBYTYPE", 5, 4), &mut g.type_of, &mut g.occurrences);
        }
        if need.openings {
            // IfcRelVoidsElement(RelatingBuildingElement 4, RelatedOpeningElement 5)
            sides.read(m, &Relationship::new("IFCRELVOIDSELEMENT", 4, 5), &mut g.opening_host, &mut g.openings);
            // IfcRelFillsElement(RelatingOpeningElement 4, RelatedBuildingElement 5)
            sides.read(m, &Relationship::new("IFCRELFILLSELEMENT", 4, 5), &mut g.filled_opening, &mut g.fillers);
        }
        if need.spatial {
            sides.read(m, &Relationship::new("IFCRELCONTAINEDINSPATIALSTRUCTURE", 5, 4), &mut g.contained_in, &mut g.contains);
            sides.read(m, &Relationship::new("IFCRELAGGREGATES", 4, 5), &mut g.agg_parent, &mut g.agg_parts);
            sides.read(m, &Relationship::new("IFCRELNESTS", 4, 5), &mut g.nest_parent, &mut g.nested);
        }
        if need.boundaries {
            // IfcRelSpaceBoundary(RelatingSpace 4, RelatedBuildingElement 5, ...) and subtypes
            for ty in ["IFCRELSPACEBOUNDARY", "IFCRELSPACEBOUNDARY1STLEVEL", "IFCRELSPACEBOUNDARY2NDLEVEL"] {
                Relationship::new(ty, 4, 5).each_pair(m, |space, element| {
                    push(&mut g.boundaries, space, element);
                    push(&mut g.boundaries, element, space);
                });
            }
        }
        if need.groups {
            // IfcRelAssignsToGroup(RelatedObjects 4, RelatedObjectsType 5, RelatingGroup 6) and its subtype
            for ty in ["IFCRELASSIGNSTOGROUP", "IFCRELASSIGNSTOGROUPBYFACTOR"] {
                Relationship::new(ty, 6, 4).each_pair(m, |group, object| {
                    push(&mut g.groups, object, group);
                    if sides == Sides::Both {
                        push(&mut g.members, group, object);
                    }
                });
            }
        }
        if need.ports {
            g.read_ports(m);
        }
        if need.materials {
            Relationship::new("IFCRELASSOCIATESMATERIAL", 5, 4).each_pair(m, |material, object| {
                g.material.entry(object).or_insert(material);
            });
        }
        if need.classes {
            Relationship::new("IFCRELASSOCIATESCLASSIFICATION", 5, 4).each_pair(m, |class, object| push(&mut g.classes, object, class));
        }
        for map in [&mut g.occurrences, &mut g.openings, &mut g.fillers, &mut g.contains, &mut g.agg_parts, &mut g.nested, &mut g.boundaries, &mut g.groups, &mut g.members, &mut g.ports, &mut g.port_links, &mut g.classes] {
            each_once(map);
        }
        g
    }

    /// The ports of the elements (read after the nested parts), and their connections.
    fn read_ports(&mut self, m: &Model) {
        // IFC4: ports nested in their element
        for (&element, parts) in &self.nested {
            for &port in parts {
                if m.type_of(port).is_some_and(is_port) {
                    self.port_owner.entry(port).or_insert(element);
                    push(&mut self.ports, element, port);
                }
            }
        }
        // IFC2X3: IfcRelConnectsPortToElement(RelatingPort 4, RelatedElement 5)
        Relationship::new("IFCRELCONNECTSPORTTOELEMENT", 4, 5).each_pair(m, |port, element| {
            self.port_owner.entry(port).or_insert(element);
            push(&mut self.ports, element, port);
        });
        // IfcRelConnectsPorts(RelatingPort 4, RelatedPort 5, RealizingElement 6)
        Relationship::new("IFCRELCONNECTSPORTS", 4, 5).each_pair(m, |a, b| {
            push(&mut self.port_links, a, b);
            push(&mut self.port_links, b, a);
        });
    }

    /// The spatial element that contains `id` (IfcRelContainedInSpatialStructure),
    /// or that contains the whole it is a part of (aggregated, nested: a curtain
    /// wall panel, a port). Spatial elements themselves are aggregated, not
    /// contained: a building has no container (its site is its `[Parent]`).
    pub(crate) fn container(&self, id: u64) -> Option<u64> {
        let mut x = id;
        for _ in 0..MAX_DEPTH {
            if let Some(c) = self.contained_in.get(&x) {
                return Some(*c);
            }
            x = *self.agg_parent.get(&x).or_else(|| self.nest_parent.get(&x))?;
        }
        None
    }

    /// The material definition of `id`, else that of its type.
    pub(crate) fn material_of(&self, id: u64) -> Option<u64> {
        self.material.get(&id).or_else(|| self.material.get(self.type_of.get(&id)?)).copied()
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
    #[expect(clippy::too_many_lines, reason = "one arm per relation")]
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
                let v = self.material_of(id).map(|material| ifcnext::common::material_ids(m, material)).unwrap_or_default();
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
