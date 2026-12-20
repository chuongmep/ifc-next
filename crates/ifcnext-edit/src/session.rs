//! New elements: `ifcnext-write` operations appending to the file, and the
//! merge of their relationships into the file's own.

use crate::attr::{ASSIGNED_UNITS, CONTEXT_IDENTIFIER, CONTEXT_TYPE, CONVERSION_NAME, NAME, PRODUCT_PLACEMENT, PROJECT_UNITS, REL_DEFS, REL_OBJECTS, REL_RELATED, REL_RELATING, ROOT_NAME, SI_PREFIX, UNIT_TYPE};
use crate::edits::can_have_sets;
use crate::{bail, raw, Editor, Error, Result};
use ifcnext::Value;
use ifcnext_write::json::{NameKind, Session};
use ifcnext_write::{layout, schema, Base, BaseStorey, LengthUnit, Options, Role};
use std::collections::HashSet;
use std::convert::Infallible;

impl Editor {
    /// Tells the writer which GlobalIds the file uses now, so that new
    /// objects cannot repeat one (edits between writer operations end the
    /// writer session, so this snapshot stays current while it lives).
    pub(crate) fn guid_check(&mut self) -> ifcnext_write::GuidCheck {
        let index = self.guid_index();
        // original entities that were replaced or deleted: their GlobalIds are checked below
        let dead: HashSet<u64> = self.deleted.iter().chain(self.overlay.keys()).copied().collect();
        let live: HashSet<String> = self.overlay.values().filter_map(|s| raw::guid_of(&s.args).map(|g| String::from_utf8_lossy(g).into_owned())).collect();
        Box::new(move |g: &str| live.contains(g) || index.get(g).is_some_and(|id| !dead.contains(id)))
    }

    /// Tells the writer what the objects of the file are, so that a type,
    /// material or property set target given by id must exist and be of the
    /// right kind (a snapshot, like [`Editor::guid_check`]).
    pub(crate) fn external_check(&mut self) -> ifcnext_write::ExternalCheck {
        const MATERIALS: &[&str] = &[
            "IFCMATERIAL", "IFCMATERIALLIST", "IFCMATERIALLAYER", "IFCMATERIALLAYERSET", "IFCMATERIALLAYERSETUSAGE", "IFCMATERIALPROFILE",
            "IFCMATERIALPROFILESET", "IFCMATERIALPROFILESETUSAGE", "IFCMATERIALPROFILESETUSAGETAPERING", "IFCMATERIALCONSTITUENT", "IFCMATERIALCONSTITUENTSET",
        ];
        // a type object lists its sets itself (`set_property` does that): no relationship may name it
        let target_ty = |t: &str| can_have_sets(t, true) && !schema::is_type_name(t);
        let mut types: HashSet<u64> = HashSet::new();
        let mut materials: HashSet<u64> = HashSet::new();
        for t in self.type_names() {
            if MATERIALS.contains(&t.as_str()) {
                materials.extend(self.ids_of(&t));
            } else if ifcnext_write::schema::family(&t, true, false) == ifcnext_write::schema::Family::TypeObject {
                types.extend(self.ids_of(&t).into_iter().filter(|&id| self.rooted(id)));
            }
        }
        let index = self.guid_index();
        let mut targets: HashSet<u64> = index.values().copied().filter(|&id| !self.overlay.contains_key(&id) && !self.deleted.contains(&id) && self.type_of(id).is_some_and(target_ty)).collect();
        for (&id, s) in &self.overlay {
            if raw::guid_of(&s.args).is_some() && target_ty(&s.ty) {
                targets.insert(id);
            }
        }
        Box::new(move |id, role| {
            let (ok, what) = match role {
                Role::Type => (types.contains(&id), "a type object (IfcTypeObject) of the file"),
                Role::Material => (materials.contains(&id), "a material of the file"),
                Role::Target => (targets.contains(&id), "an object of the file (element, space, storey, ...; the sets of a type object are changed with set_property and set_quantity)"),
            };
            if ok {
                Ok(())
            } else {
                Err(format!("#{id} is not {what}"))
            }
        })
    }

    /// What the writer needs to append to this file.
    pub(crate) fn base(&self) -> Result<(Options, Base)> {
        let name = self.schema();
        if !(name.starts_with("IFC4") || name.starts_with("IFC2X3")) {
            bail!("adding elements to {name} files is not supported (IFC2X3, IFC4, IFC4X3)")
        }
        let schema = self.layouts();
        let project = *self.ids_of("IFCPROJECT").first().ok_or_else(|| Error("the file has no IfcProject".into()))?;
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
        let body_context = body.ok_or_else(|| Error("the file has no geometric representation context".into()))?;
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
            if a.get(UNIT_TYPE).and_then(Value::as_enum) != Some("LENGTHUNIT") {
                continue;
            }
            return match self.type_of(u) {
                Some("IFCSIUNIT") => match a.get(SI_PREFIX).and_then(Value::as_enum) {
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
            let mut s = Session::append(Vec::new(), opts, &base)?;
            let check = self.guid_check();
            s.writer()?.set_guid_check(check);
            let check = self.external_check();
            s.writer()?.set_external_check(check);
            for st in &base.storeys {
                if let Some(n) = self.str_arg(st.id, ROOT_NAME) {
                    s.name(NameKind::Storey, &n, st.id);
                }
            }
            for m in self.ids_of("IFCMATERIAL") {
                if let Some(n) = self.str_arg(m, NAME) {
                    s.name(NameKind::Material, &n, m);
                }
            }
            for t in self.type_names().into_iter().filter(|t| schema::is_type_name(t)) {
                // type objects are rooted: GlobalId first, Name third
                for id in self.ids_of(&t).into_iter().filter(|&id| self.rooted(id)) {
                    if let Some(n) = self.str_arg(id, ROOT_NAME) {
                        s.name(NameKind::Type, &n, id);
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
        self.atomic(true, |ed| {
            let res = ed.session()?.call(op, req, bin);
            // what was written joins the overlay (undone by `atomic` on an error)
            let s = ed.session.as_mut().expect("started");
            let w = s.writer()?;
            ed.next = w.next_id();
            let bytes = w.drain()?;
            for (id, ty, args) in raw::statements(&bytes)? {
                ed.put(id, &ty, args);
            }
            Ok(res?)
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
        let oh = w.owner_history_id();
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
        if !keep(oh) {
            return Ok(());
        }
        let oh = format!("#{oh}");
        let kept = |list: Vec<(u64, Vec<u64>)>| -> Vec<(u64, Vec<u64>)> {
            list.into_iter().filter(|(r, _)| keep(*r)).map(|(r, items)| (r, items.into_iter().filter(|&i| keep(i)).collect())).collect()
        };
        for (relating, items) in kept(rels.contained) {
            self.add_to_relationship("IFCRELCONTAINEDINSPATIALSTRUCTURE", REL_DEFS, REL_OBJECTS, relating, &items, &oh);
        }
        for (relating, items) in kept(rels.aggregates) {
            self.add_to_relationship("IFCRELAGGREGATES", REL_RELATING, REL_RELATED, relating, &items, &oh);
        }
        for (relating, items) in kept(rels.types) {
            self.add_to_relationship("IFCRELDEFINESBYTYPE", REL_DEFS, REL_OBJECTS, relating, &items, &oh);
        }
        for (relating, items) in kept(rels.materials) {
            self.add_to_relationship("IFCRELASSOCIATESMATERIAL", REL_DEFS, REL_OBJECTS, relating, &items, &oh);
        }
        Ok(())
    }

    /// Add `items` to the relationship of type `ty` whose argument `one`
    /// is `relating` (its list is argument `many`), or create one.
    pub(crate) fn add_to_relationship(&mut self, ty: &str, one: usize, many: usize, relating: u64, items: &[u64], oh: &str) {
        if relating == 0 || items.is_empty() {
            return;
        }
        let target = format!("#{relating}");
        for r in self.ids_of(ty) {
            let Some((_, raw)) = self.raw(r) else { continue };
            let Ok(a) = raw::split(raw) else { continue };
            if a.get(one).map(|x| *x == target.as_bytes()) != Some(true) {
                continue;
            }
            let Some(Ok(list)) = a.get(many).map(|l| raw::split(l)) else { continue };
            let mut v: Vec<Vec<u8>> = list.iter().map(|x| x.to_vec()).collect();
            v.extend(items.iter().map(|i| format!("#{i}").into_bytes()));
            let mut a: Vec<Vec<u8>> = a.iter().map(|x| x.to_vec()).collect();
            a[many] = raw::join_bytes(&v);
            let args = raw::join_bytes(&a);
            self.put(r, ty, args);
            return;
        }
        let list = raw::join(&items.iter().map(|i| format!("#{i}")).collect::<Vec<_>>());
        let (a, b) = if one < many { (target, list) } else { (list, target) };
        let g = ifcnext_write::guid::new();
        self.add(ty, layout::rel(&g, oh, &a, &b));
    }

    /// `#oh` for new rooted entities (`$` in IFC4 files that have none).
    pub(crate) fn owner_history(&mut self) -> String {
        if let Some(oh) = self.ids_of("IFCOWNERHISTORY").first() {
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
