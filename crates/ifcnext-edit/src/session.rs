//! New elements: `ifcnext-write` operations appending to the file, and the
//! merge of their relationships into the file's own.

use crate::attr::{ASSIGNED_UNITS, CONTEXT_IDENTIFIER, CONTEXT_TYPE, CONVERSION_NAME, NAME, PRODUCT_PLACEMENT, PROJECT_UNITS, REL_DEFS, REL_OBJECTS, REL_RELATED, REL_RELATING, ROOT_NAME, SI_PREFIX, UNIT_TYPE};
use crate::edits::can_have_sets;
use crate::overlay::Operation;
use crate::statements::Guid;
use crate::{bail, raw, Editor, Error, Result};
use ifcnext::{FxMap, Value};
use ifcnext_write::json::{NameKind, Session};
use ifcnext_write::{layout, schema, Base, BaseStorey, LengthUnit, Options, Role};
use std::collections::HashSet;
use std::convert::Infallible;
use std::sync::Arc;

/// A relationship the writer's are merged into: one relating object and a
/// list, at these arguments.
struct RelationKind {
    entity: &'static str,
    relating_at: usize,
    list_at: usize,
}

const CONTAINED: RelationKind = RelationKind { entity: "IFCRELCONTAINEDINSPATIALSTRUCTURE", relating_at: REL_DEFS, list_at: REL_OBJECTS };
const AGGREGATES: RelationKind = RelationKind { entity: "IFCRELAGGREGATES", relating_at: REL_RELATING, list_at: REL_RELATED };
const OF_TYPE: RelationKind = RelationKind { entity: "IFCRELDEFINESBYTYPE", relating_at: REL_DEFS, list_at: REL_OBJECTS };
const OF_MATERIAL: RelationKind = RelationKind { entity: "IFCRELASSOCIATESMATERIAL", relating_at: REL_DEFS, list_at: REL_OBJECTS };

/// What a writer session is told about the original file. Reading it is a pass
/// over the objects, so it is kept: a session starts whenever a writer
/// operation follows another edit.
pub(crate) struct Known {
    roles: FxMap<u64, Role>,
    /// The name of every storey, material and type object, in file order.
    names: Vec<(NameKind, u64, Option<String>)>,
}

/// What an entity of the upper-case type `ty` can be to a new element.
fn role_of(ty: &str, rooted: bool) -> Option<Role> {
    const MATERIALS: &[&str] = &[
        "IFCMATERIAL", "IFCMATERIALLIST", "IFCMATERIALLAYER", "IFCMATERIALLAYERSET", "IFCMATERIALLAYERSETUSAGE", "IFCMATERIALPROFILE",
        "IFCMATERIALPROFILESET", "IFCMATERIALPROFILESETUSAGE", "IFCMATERIALPROFILESETUSAGETAPERING", "IFCMATERIALCONSTITUENT", "IFCMATERIALCONSTITUENTSET",
    ];
    if MATERIALS.contains(&ty) {
        return Some(Role::Material);
    }
    if !rooted {
        return None;
    }
    // a type object lists its sets itself (`set_property` does that): no relationship may name it
    if schema::family(ty, true, false) == schema::Family::TypeObject {
        return Some(Role::Type);
    }
    (can_have_sets(ty, true) && !schema::is_type_name(ty)).then_some(Role::Target)
}

/// The Name of a storey, material or type object from its raw arguments.
fn name_of(kind: NameKind, args: &[u8]) -> Option<String> {
    // type objects are rooted: GlobalId first, Name third
    if kind == NameKind::Type && raw::guid_of(args).is_none() {
        return None;
    }
    let at = if kind == NameKind::Material { NAME } else { ROOT_NAME };
    ifcnext::parse_args(args).ok()?.get(at).and_then(|v| v.as_str()).map(|s| s.into_owned())
}

impl Editor {
    /// Tells the writer which GlobalIds the file uses now, so that new
    /// objects cannot repeat one (edits between writer operations end the
    /// writer session, so this snapshot stays current while it lives).
    pub(crate) fn guid_check(&mut self) -> ifcnext_write::GuidCheck {
        let index = self.guid_index();
        // original entities that were replaced or deleted: their GlobalIds are checked below
        let dead: HashSet<u64> = self.deleted.iter().chain(self.overlay.keys()).copied().collect();
        let live: HashSet<Guid> = self.overlay.guids().collect();
        Box::new(move |g: &str| {
            let Ok(guid) = Guid::try_from(g.as_bytes()) else { return false };
            live.contains(&guid) || index.get(&guid).is_some_and(|id| !dead.contains(id))
        })
    }

    /// Tells the writer what the objects of the file are, so that a type,
    /// material or property set target given by id must exist and be of the
    /// right kind (a snapshot, like [`Editor::guid_check`]).
    fn external_check(&self, known: Arc<Known>) -> ifcnext_write::ExternalCheck {
        // what the edits made of the entities they touched
        let mut edited: FxMap<u64, Option<Role>> = self.deleted.iter().map(|&id| (id, None)).collect();
        edited.extend(self.overlay.iter().map(|(&id, s)| (id, role_of(&s.ty, s.guid().is_some()))));
        Box::new(move |id, role| {
            let what = match role {
                Role::Type => "a type object (IfcTypeObject) of the file",
                Role::Material => "a material of the file",
                Role::Target => "an object of the file (element, space, storey, ...; the sets of a type object are changed with set_property and set_quantity)",
            };
            let is = edited.get(&id).copied().unwrap_or_else(|| known.roles.get(&id).copied());
            if is == Some(role) {
                Ok(())
            } else {
                Err(format!("#{id} is not {what}"))
            }
        })
    }

    /// See [`Known`].
    fn known(&mut self) -> Arc<Known> {
        if self.known.is_none() {
            let model = &self.model;
            let mut roles = FxMap::default();
            let mut names = vec![];
            for ty in model.type_names() {
                // only a rooted entity can be a type object or a target
                if role_of(ty, true).is_some() || role_of(ty, false).is_some() {
                    roles.extend(model.by_type(ty).filter_map(|e| Some((e.id(), role_of(ty, raw::guid_of(e.raw_args()).is_some())?))));
                }
                let kind = match ty.as_str() {
                    "IFCBUILDINGSTOREY" => NameKind::Storey,
                    "IFCMATERIAL" => NameKind::Material,
                    _ if schema::is_type_name(ty) => NameKind::Type,
                    _ => continue,
                };
                names.extend(model.by_type(ty).map(|e| (kind, e.id(), name_of(kind, e.raw_args()))));
            }
            self.known = Some(Arc::new(Known { roles, names }));
        }
        self.known.clone().expect("built")
    }

    /// What the writer needs to append to this file.
    pub(crate) fn base(&self) -> Result<(Options, Base)> {
        let name = self.schema();
        if !(name.starts_with("IFC4") || name.starts_with("IFC2X3")) {
            bail!("adding elements to {name} files is not supported (IFC2X3, IFC4, IFC4X3)")
        }
        let schema = self.layouts();
        let project = *self.ids_of("IFCPROJECT").first().ok_or_else(|| Error::refused("the file has no IfcProject"))?;
        let length_unit = self.length_unit(project)?;
        // body context: a 'Body' sub-context, else the 3D 'Model' context
        let mut body = None;
        for c in self.ids_of("IFCGEOMETRICREPRESENTATIONSUBCONTEXT") {
            if self.str_arg(c, CONTEXT_IDENTIFIER).is_some_and(|s| s.eq_ignore_ascii_case("Body")) {
                body = Some(c);
                break;
            }
        }
        if body.is_none() {
            let ctx = self.ids_of("IFCGEOMETRICREPRESENTATIONCONTEXT");
            body = ctx.iter().copied().find(|&c| self.str_arg(c, CONTEXT_TYPE).is_some_and(|s| s.eq_ignore_ascii_case("Model"))).or_else(|| ctx.first().copied());
        }
        let body_context = body.ok_or_else(|| Error::refused("the file has no geometric representation context"))?;
        let building = self.ids_of("IFCBUILDING").first().copied();
        let placement_of = |id: u64| self.args(id).ok().and_then(|a| a.get(PRODUCT_PLACEMENT).and_then(Value::as_ref));
        let storeys = self.ids_of("IFCBUILDINGSTOREY").into_iter().filter_map(|id| Some(BaseStorey { id, placement: placement_of(id)? })).collect();
        let opts = Options { schema, length_unit, application: "ifcnext-edit".into(), ..Options::default() };
        let base = Base {
            next_id: self.next,
            owner_history: self.ids_of("IFCOWNERHISTORY").first().copied(),
            body_context,
            project,
            site: self.ids_of("IFCSITE").first().copied(),
            building,
            building_placement: building.and_then(placement_of),
            storeys,
        };
        Ok((opts, base))
    }

    /// The project's length unit, as the writer knows it.
    pub(crate) fn length_unit(&self, project: u64) -> Result<LengthUnit> {
        let Some(ua) = self.args(project)?.get(PROJECT_UNITS).and_then(Value::as_ref) else { return Ok(LengthUnit::Metre) };
        for u in self.args(ua).map(|a| a.get(ASSIGNED_UNITS).map(Value::as_refs).unwrap_or_default()).unwrap_or_default() {
            let Ok(a) = self.args(u) else { continue };
            let name = |i: usize| a.get(i).and_then(Value::as_enum).map(str::to_ascii_uppercase);
            if name(UNIT_TYPE).as_deref() != Some("LENGTHUNIT") {
                continue;
            }
            return match self.type_of(u) {
                Some("IFCSIUNIT") => match name(SI_PREFIX).as_deref() {
                    None => Ok(LengthUnit::Metre),
                    Some("MILLI") => Ok(LengthUnit::Millimetre),
                    Some("CENTI") => Ok(LengthUnit::Centimetre),
                    Some(p) => bail!("unsupported length unit {p}METRE for new elements"),
                },
                _ => {
                    let n = a.get(CONVERSION_NAME).and_then(|v| v.as_str()).map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                    if n.contains("FOOT") || n.contains("FEET") {
                        Ok(LengthUnit::Foot)
                    } else if n.contains("INCH") {
                        Ok(LengthUnit::Inch)
                    } else {
                        bail!("unsupported length unit {n:?} for new elements")
                    }
                }
            };
        }
        Ok(LengthUnit::Metre)
    }

    /// The writer session (started on first use).
    pub(crate) fn session(&mut self) -> Result<&mut Session<Vec<u8>>> {
        if self.session.is_none() {
            let (opts, base) = self.base()?;
            let known = self.known();
            let mut s = Session::append(Vec::new(), opts, &base)?;
            let check = self.guid_check();
            s.writer()?.set_guid_check(check);
            s.writer()?.set_external_check(self.external_check(known.clone()));
            // a storey without a placement cannot take elements
            let usable = |kind: NameKind, id: u64| kind != NameKind::Storey || base.storeys.iter().any(|st| st.id == id);
            for (kind, id, name) in &known.names {
                if self.deleted.contains(id) || !usable(*kind, *id) {
                    continue;
                }
                let edited = self.overlay.get(id).map(|st| name_of(*kind, &st.args));
                if let Some(n) = edited.as_ref().unwrap_or(name) {
                    s.name(*kind, n, *id);
                }
            }
            for ty in self.overlay.types() {
                let kind = match ty.as_str() {
                    "IFCBUILDINGSTOREY" => NameKind::Storey,
                    "IFCMATERIAL" => NameKind::Material,
                    _ if schema::is_type_name(ty) => NameKind::Type,
                    _ => continue,
                };
                for id in self.overlay.of_type(ty, self.first_new).filter(|&id| usable(kind, id)) {
                    if let Some(n) = name_of(kind, &self.overlay[&id].args) {
                        s.name(kind, &n, id);
                    }
                }
            }
            self.session = Some(s);
        }
        Ok(self.session.as_mut().expect("started"))
    }

    /// Run one writer operation (`wall`, `slab`, `element`, `storey`, ...)
    /// on the file. Its entities join the overlay at once; its relationships
    /// are merged into the file's when another kind of edit follows. A
    /// failing operation changes nothing (its entities are dropped).
    pub fn writer_call(&mut self, op: &str, req: &serde_json::Value, bin: &[u8]) -> Result<serde_json::Value> {
        if matches!(op, "finish" | "status") {
            bail!("{op:?} is a writer operation; editors use \"save\" and \"status\"");
        }
        self.atomic(Operation::Writer, |ed| {
            let res = ed.session()?.call(op, req, bin);
            // what was written joins the overlay (undone by `atomic` on an error)
            let s = ed.session.as_mut().expect("started");
            let w = s.writer()?;
            ed.next = w.next_id();
            let bytes = w.drain()?;
            for (id, ty, args) in raw::statements(&bytes)? {
                ed.put(id, &ty, args);
            }
            res
        })
    }

    /// End the writer session: merge its relationships into the file's.
    pub(crate) fn flush(&mut self) -> Result<()> {
        self.end_session(None)
    }

    /// End the writer session, merging its relationships into the file's.
    /// With `keep_below`, what the session wrote from that id on was undone
    /// (a failed operation): those entities and relationships are dropped.
    pub(crate) fn end_session(&mut self, keep_below: Option<u64>) -> Result<()> {
        let Some(mut s) = self.session.take() else { return Ok(()) };
        let Some(mut w) = s.take_writer() else { return Ok(()) };
        let rels = w.take_relations();
        let owner_history = w.owner_history_id();
        self.warnings.extend(w.summary().warnings);
        let keep = |id: u64| keep_below.is_none_or(|k| id < k);
        let bytes = w.drain()?;
        match keep_below {
            Some(k) => self.next = k,
            None => {
                self.next = w.next_id();
                for (id, ty, args) in raw::statements(&bytes)? {
                    self.put(id, &ty, args);
                }
            }
        }
        if !keep(owner_history) {
            return Ok(());
        }
        let owner_history = format!("#{owner_history}");
        for (kind, relationships) in [(CONTAINED, rels.contained), (AGGREGATES, rels.aggregates), (OF_TYPE, rels.types), (OF_MATERIAL, rels.materials)] {
            for (relating, items) in relationships.into_iter().filter(|(relating, _)| keep(*relating)) {
                let items: Vec<u64> = items.into_iter().filter(|&id| keep(id)).collect();
                self.add_to_relationship(&kind, relating, &items, &owner_history);
            }
        }
        Ok(())
    }

    /// Associate `objects` with the material `#material`.
    pub(crate) fn relate_material(&mut self, material: u64, objects: &[u64], owner_history: &str) {
        self.add_to_relationship(&OF_MATERIAL, material, objects, owner_history);
    }

    /// Add `items` to the relationship of this `kind` that has `relating`, or
    /// create one.
    fn add_to_relationship(&mut self, kind: &RelationKind, relating: u64, items: &[u64], owner_history: &str) {
        if relating == 0 || items.is_empty() {
            return;
        }
        let relating = format!("#{relating}");
        let items: Vec<String> = items.iter().map(|id| format!("#{id}")).collect();
        for rel in self.ids_of(kind.entity) {
            if let Some(args) = self.extended_relationship(rel, kind, &relating, &items) {
                self.put(rel, kind.entity, args);
                return;
            }
        }
        let list = raw::join(&items);
        let (a, b) = if kind.relating_at < kind.list_at { (relating, list) } else { (list, relating) };
        self.add(kind.entity, layout::relationship(&ifcnext_write::guid::new(), owner_history, &a, &b));
    }

    /// The arguments of `#rel` with `items` added to its list; `None` when it
    /// does not have `relating` (or cannot be read).
    fn extended_relationship(&self, rel: u64, kind: &RelationKind, relating: &str, items: &[String]) -> Option<Vec<u8>> {
        let (_, args) = self.type_and_args(rel)?;
        let mut args = raw::split(args).ok()?;
        if *args.get(kind.relating_at)? != relating.as_bytes() {
            return None;
        }
        let mut list = raw::split(args.get(kind.list_at)?).ok()?;
        list.extend(items.iter().map(String::as_bytes));
        let list = raw::join_bytes(&list);
        args[kind.list_at] = &list;
        Some(raw::join_bytes(&args))
    }

    /// `#oh` for new rooted entities (`$` in IFC4 files that have none).
    pub(crate) fn owner_history(&mut self) -> String {
        if let Some(oh) = self.first_of("IFCOWNERHISTORY") {
            return format!("#{oh}");
        }
        if !self.ifc2x3() {
            return "$".into();
        }
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let owner = layout::Owner {
            person: "Unknown",
            organization: "Unknown",
            version: env!("CARGO_PKG_VERSION"),
            application: "ifcnext-edit",
            identifier: "ifcnext-edit",
            change: "MODIFIED",
            time: ts,
        };
        let Ok(oh) = layout::owner_history(&owner, |ent, args| Ok::<u64, Infallible>(self.add(ent, args)));
        format!("#{oh}")
    }
}
