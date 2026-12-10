//! The edits: attributes, properties, quantities, deletes.

use crate::{bail, raw, Editor, Error, Result};
use ifcnext::Value;
use ifcnext_write::{schema, step, PropValue, QuantityKind, Schema};
use serde_json::Value as Json;
use std::collections::HashSet;

/// Spatial structure classes: their 8th attribute is LongName, and deleting
/// one does not delete what it contains or aggregates.
const SPATIAL: &[&str] = &[
    "IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY", "IFCSPACE", "IFCEXTERNALSPATIALELEMENT", "IFCSPATIALZONE", "IFCFACILITY", "IFCFACILITYPART",
    "IFCBRIDGE", "IFCBRIDGEPART", "IFCROAD", "IFCROADPART", "IFCRAILWAY", "IFCRAILWAYPART", "IFCMARINEFACILITY", "IFCMARINEPART",
];

/// How an attribute value is written.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Real,
    Enum,
    Guid,
    Any,
}

/// What [`Editor::delete`] removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deleted {
    /// The elements asked for, plus their openings, fillings and parts.
    pub elements: Vec<u64>,
    /// Relationships left empty (or pointing at a deleted element).
    pub relationships: u64,
    /// Property / quantity sets (and their members) nobody used any more.
    pub property_sets: u64,
    /// Relationships that lost some of their objects.
    pub updated: u64,
}

impl Editor {
    fn is_type_object(ty: &str) -> bool {
        (ty.ends_with("TYPE") || ty.ends_with("STYLE")) && !ty.starts_with("IFCREL")
    }

    fn writer_schema(&self) -> Schema {
        if self.ifc2x3() {
            Schema::Ifc2x3
        } else {
            Schema::Ifc4
        }
    }

    /// Argument index of a named attribute of `ty`.
    fn attribute_index(&self, id: u64, ty: &str, name: &str) -> Result<(usize, Kind)> {
        let n = name.to_ascii_lowercase().replace('_', "");
        let rooted = self.raw(id).is_some_and(|(_, r)| r.len() > 25 && r[1] == b'\'' && r[24] == b'\'');
        let found = if !rooted {
            // a few unrooted resources: Name first
            match (ty, n.as_str()) {
                (_, "name") if ty.starts_with("IFCPROPERTY") || ty.starts_with("IFCQUANTITY") || ty == "IFCMATERIAL" || ty == "IFCCLASSIFICATION" => Some((0, Kind::Text)),
                (_, "description") if ty.starts_with("IFCPROPERTY") || ty.starts_with("IFCQUANTITY") || ty == "IFCMATERIAL" => Some((1, Kind::Text)),
                ("IFCMATERIAL", "category") => Some((2, Kind::Text)),
                _ => None,
            }
        } else {
            let spatial = SPATIAL.contains(&ty);
            let typeobj = Self::is_type_object(ty);
            match n.as_str() {
                "globalid" => Some((0, Kind::Guid)),
                "ownerhistory" => Some((1, Kind::Any)),
                "name" => Some((2, Kind::Text)),
                "description" => Some((3, Kind::Text)),
                "objecttype" if !typeobj => Some((4, Kind::Text)),
                "applicableoccurrence" if typeobj => Some((4, Kind::Text)),
                "longname" if ty == "IFCPROJECT" => Some((5, Kind::Text)),
                "phase" if ty == "IFCPROJECT" => Some((6, Kind::Text)),
                "longname" if spatial => Some((7, Kind::Text)),
                "tag" if !spatial && ty != "IFCPROJECT" && !ty.starts_with("IFCREL") => Some((7, Kind::Text)),
                "elementtype" if typeobj => Some((8, Kind::Text)),
                "elevation" if ty == "IFCBUILDINGSTOREY" => Some((9, Kind::Real)),
                "compositiontype" if spatial => Some((8, Kind::Enum)),
                "predefinedtype" if ty == "IFCSPACE" && !self.ifc2x3() => Some((9, Kind::Enum)),
                "predefinedtype" | "overallheight" | "overallwidth" => self.slot_index(ty, &n),
                _ => None,
            }
        };
        found.ok_or_else(|| Error(format!("{ty} #{id} has no attribute {name:?} that can be set by name; give its index (0-based) instead")))
    }

    /// PredefinedType / OverallHeight / OverallWidth from the writer's schema table.
    fn slot_index(&self, ty: &str, n: &str) -> Option<(usize, Kind)> {
        let want = |s: &schema::Slot| match n {
            "predefinedtype" => matches!(s, schema::Slot::Pt),
            "overallheight" => matches!(s, schema::Slot::Height),
            _ => matches!(s, schema::Slot::Width),
        };
        let kind = if n == "predefinedtype" { Kind::Enum } else { Kind::Real };
        for c in schema::classes() {
            let (def, _) = schema::resolve(c, self.writer_schema());
            if def.entity == ty {
                return def.slots.iter().position(want).map(|p| (8 + p, kind));
            }
            if let Some((t, slots)) = def.ty {
                if t == ty {
                    return slots.iter().position(want).map(|p| (8 + p, kind));
                }
            }
        }
        None
    }

    /// Set an attribute of `#id`, by name (`Name`, `Description`,
    /// `ObjectType`, `Tag`, `LongName`, `PredefinedType`, `Elevation`, ...)
    /// or by 0-based index. `value` is a string, number, boolean, `null` (`$`),
    /// `{"type":"IfcLabel","value":..}` for a typed value or `{"step":"#12"}`
    /// for raw STEP. Returns the index written.
    pub fn set_attribute(&mut self, id: u64, attribute: &Json, value: &Json) -> Result<usize> {
        self.flush()?;
        let ty = self.type_of(id).ok_or_else(|| Error(format!("#{id} does not exist")))?.to_string();
        let (index, kind) = match attribute {
            Json::Number(n) => (n.as_u64().ok_or_else(|| Error("attribute index must be a non-negative integer".into()))? as usize, Kind::Any),
            Json::String(s) => match s.parse::<usize>() {
                Ok(i) => (i, Kind::Any),
                Err(_) => self.attribute_index(id, &ty, s)?,
            },
            _ => bail!("attribute must be a name (e.g. \"Name\") or an index"),
        };
        let text = step_value(value, kind)?;
        if index == 0 {
            self.check_new_guid(id, &text)?;
        }
        let (_, args) = self.raw(id).expect("exists");
        let args = raw::set_arg(args, index, &text).map_err(|e| Error(format!("{ty} #{id}: {}", e.0)))?;
        self.put(id, &ty, args);
        Ok(index)
    }

    /// Setting the GlobalId (argument 0) of rooted `#id` to `text` (STEP):
    /// it must not be the GlobalId of another object.
    fn check_new_guid(&mut self, id: u64, text: &str) -> Result<()> {
        let rooted = self.raw(id).is_some_and(|(_, r)| r.len() > 25 && r[1] == b'\'' && r[24] == b'\'');
        let Some(g) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) else { return Ok(()) };
        if !rooted || g.len() != 22 {
            return Ok(());
        }
        match self.find_guid(g) {
            Some(other) if other != id => bail!("duplicate GlobalId {g:?}: #{other} already has it; GlobalIds must be unique"),
            _ => Ok(()),
        }
    }

    /// Find the set named `name` (an entity of `set_ty`) attached to `obj`:
    /// (relationship, set).
    fn find_set(&mut self, obj: u64, set_ty: &str, name: &str) -> Option<(u64, u64)> {
        for r in self.rels_defining(obj) {
            let Ok(a) = self.args(r) else { continue };
            let Some(def) = a.get(5).and_then(Value::as_ref) else { continue };
            if self.type_of(def) == Some(set_ty) && self.str_arg(def, 2).as_deref() == Some(name) {
                return Some((r, def));
            }
        }
        None
    }

    /// The set `name` of `obj`, owned by `obj` alone: shared sets are copied
    /// first (with the same members), missing ones created empty.
    /// Returns (set, created).
    fn own_set(&mut self, obj: u64, set_ty: &str, name: &str, list_at: usize) -> Result<(u64, bool)> {
        if !self.contains(obj) {
            bail!("#{obj} does not exist");
        }
        let oh = self.owner_history();
        let found = self.find_set(obj, set_ty, name);
        let (set, created) = match found {
            Some((rel, set)) => {
                let a = self.args(rel)?;
                let objs = a.get(4).map(Value::as_refs).unwrap_or_default();
                if objs.len() <= 1 {
                    return Ok((set, false));
                }
                // shared: take `obj` out of the relationship, copy the set
                let (_, rargs) = self.raw(rel).expect("exists");
                let items = raw::split(rargs)?;
                let list = raw::split(items[4])?;
                let kept: Vec<&[u8]> = list.into_iter().filter(|x| raw::as_ref(x) != Some(obj)).collect();
                let mut items: Vec<Vec<u8>> = items.iter().map(|x| x.to_vec()).collect();
                items[4] = raw::join(&kept).into_bytes();
                let rargs = raw::join(&items);
                self.put_args(rel, rargs)?;
                let (_, sargs) = self.raw(set).expect("exists");
                let mut items: Vec<Vec<u8>> = raw::split(sargs)?.iter().map(|x| x.to_vec()).collect();
                items[0] = format!("'{}'", ifcnext_write::guid::new()).into_bytes();
                items[1] = oh.clone().into_bytes();
                let sargs = raw::join(&items);
                (self.add(set_ty, sargs), false)
            }
            None => {
                let g = ifcnext_write::guid::new();
                let tail = if set_ty == "IFCELEMENTQUANTITY" { "$,$," } else { "$," };
                debug_assert_eq!(list_at, if set_ty == "IFCELEMENTQUANTITY" { 5 } else { 4 });
                // an empty set is invalid: it gets its first member right after
                (self.add(set_ty, format!("('{g}',{oh},{},{tail}())", step::string(name))), true)
            }
        };
        let g = ifcnext_write::guid::new();
        self.add("IFCRELDEFINESBYPROPERTIES", format!("('{g}',{oh},$,$,(#{obj}),#{set})"));
        Ok((set, created))
    }

    /// Members of a set: (id, name).
    fn set_members(&self, set: u64, list_at: usize) -> Result<Vec<(u64, String)>> {
        let a = self.args(set)?;
        Ok(a.get(list_at).map(Value::as_refs).unwrap_or_default().into_iter().map(|m| (m, self.str_arg(m, 0).unwrap_or_default())).collect())
    }

    /// Replace member `old` of `set` by `new` (or drop it when `new` is None,
    /// or append `new` when `old` is None). Members no set uses any more are deleted.
    fn swap_member(&mut self, set: u64, list_at: usize, old: Option<u64>, new: Option<u64>) -> Result<()> {
        let (_, sargs) = self.raw(set).ok_or_else(|| Error(format!("#{set} does not exist")))?;
        let mut items: Vec<Vec<u8>> = raw::split(sargs)?.iter().map(|x| x.to_vec()).collect();
        let mut list: Vec<Vec<u8>> = raw::split(&items[list_at])?.iter().map(|x| x.to_vec()).collect();
        match old {
            Some(o) => {
                let pos = list.iter().position(|x| raw::as_ref(x) == Some(o)).ok_or_else(|| Error(format!("#{o} is not in #{set}")))?;
                match new {
                    Some(n) => list[pos] = format!("#{n}").into_bytes(),
                    None => {
                        list.remove(pos);
                    }
                }
            }
            None => list.extend(new.map(|n| format!("#{n}").into_bytes())),
        }
        items[list_at] = raw::join(&list).into_bytes();
        let sargs = raw::join(&items);
        self.put_args(set, sargs)?;
        if let Some(o) = old {
            if self.member_uses(o) == 0 {
                self.remove(o);
            }
        }
        Ok(())
    }

    /// Set properties of `obj` in the property set `pset` (created when
    /// missing): each value replaces the property of that name or is added.
    /// `null` removes the property. A new value keeps the measure type of the
    /// old one (e.g. `IfcLengthMeasure`) when it is of the same kind.
    /// Returns (property set id, whether it was created).
    pub fn set_properties(&mut self, obj: u64, pset: &str, props: &[(String, Json)]) -> Result<(u64, bool)> {
        self.flush()?;
        if pset.is_empty() {
            bail!("the property set needs a name");
        }
        let (set, created) = self.own_set(obj, "IFCPROPERTYSET", pset, 4)?;
        for (name, v) in props {
            let members = self.set_members(set, 4)?;
            let old = members.iter().find(|(_, n)| n == name).map(|m| m.0);
            let Some(pv) = ifcnext_write::json::prop_value(v)? else {
                if let Some(o) = old {
                    self.swap_member(set, 4, Some(o), None)?;
                }
                continue;
            };
            let pv = match old.filter(|&o| self.type_of(o) == Some("IFCPROPERTYSINGLEVALUE")) {
                Some(o) => keep_measure(self.args(o)?.get(2), pv),
                None => pv,
            };
            let val = pv.to_step()?;
            match old {
                // a single value nobody else lists: change it in place
                Some(o) if self.type_of(o) == Some("IFCPROPERTYSINGLEVALUE") && self.member_uses(o) <= 1 => {
                    let (_, a) = self.raw(o).expect("exists");
                    let a = raw::set_arg(a, 2, &val)?;
                    self.put_args(o, a)?;
                }
                _ => {
                    let p = self.add("IFCPROPERTYSINGLEVALUE", format!("({},$,{val},$)", step::string(name)));
                    self.swap_member(set, 4, old, Some(p))?;
                }
            }
        }
        self.drop_if_empty(obj, set, 4)?;
        Ok((set, created))
    }

    /// Set quantities of `obj` in the quantity set `qto` (`IfcElementQuantity`,
    /// created when missing). `kind` (`length`, `area`, `volume`, `count`,
    /// `weight`, `time`) is taken from the existing quantity or guessed from
    /// the name when absent; `None` values remove the quantity.
    pub fn set_quantities(&mut self, obj: u64, qto: &str, quantities: &[(String, Option<f64>, Option<QuantityKind>)]) -> Result<(u64, bool)> {
        self.flush()?;
        if qto.is_empty() {
            bail!("the quantity set needs a name");
        }
        let (set, created) = self.own_set(obj, "IFCELEMENTQUANTITY", qto, 5)?;
        let formula = if self.ifc2x3() { "" } else { ",$" };
        for (name, value, kind) in quantities {
            let members = self.set_members(set, 5)?;
            let old = members.iter().find(|(_, n)| n == name).map(|m| m.0);
            let Some(value) = value else {
                if let Some(o) = old {
                    self.swap_member(set, 5, Some(o), None)?;
                }
                continue;
            };
            if !value.is_finite() {
                bail!("quantity {name:?} is not finite");
            }
            let old_ty = old.and_then(|o| self.type_of(o).map(str::to_string));
            let ty = match (kind, &old_ty) {
                (Some(k), _) => k.entity().to_string(),
                (None, Some(t)) if t.starts_with("IFCQUANTITY") => t.clone(),
                _ => QuantityKind::guess(name).entity().to_string(),
            };
            match old {
                Some(o) if old_ty.as_deref() == Some(ty.as_str()) && self.member_uses(o) <= 1 => {
                    let (_, a) = self.raw(o).expect("exists");
                    let a = raw::set_arg(a, 3, &step::real(*value))?;
                    self.put_args(o, a)?;
                }
                _ => {
                    let q = self.add(&ty, format!("({},$,$,{}{formula})", step::string(name), step::real(*value)));
                    self.swap_member(set, 5, old, Some(q))?;
                }
            }
        }
        self.drop_if_empty(obj, set, 5)?;
        Ok((set, created))
    }

    /// A set left without members is removed with its relationship.
    fn drop_if_empty(&mut self, obj: u64, set: u64, list_at: usize) -> Result<()> {
        if !self.set_members(set, list_at)?.is_empty() {
            return Ok(());
        }
        for r in self.rels_defining(obj) {
            if self.args(r)?.get(5).and_then(Value::as_ref) == Some(set) {
                self.remove(r);
            }
        }
        self.remove(set);
        Ok(())
    }

    /// Delete elements with their openings, the elements filling those, and
    /// their aggregated parts (not for spatial elements such as storeys,
    /// whose contents stay). References in relationships (`IfcRel*`) are
    /// removed; a relationship whose list becomes empty, or whose single
    /// reference was deleted, is deleted too, and so are property sets no
    /// relationship uses any more. Geometry entities stay in the file,
    /// unreferenced.
    pub fn delete(&mut self, ids: &[u64]) -> Result<Deleted> {
        self.flush()?;
        let mut gone: HashSet<u64> = HashSet::new();
        for &id in ids {
            match self.type_of(id) {
                None => bail!("#{id} does not exist"),
                Some("IFCPROJECT") => bail!("#{id} is the project; it cannot be deleted"),
                Some(t) if t.starts_with("IFCREL") => bail!("#{id} is a relationship ({t}); delete the elements it relates"),
                _ => {
                    gone.insert(id);
                }
            }
        }
        // openings, fillings and parts, until nothing new turns up
        let mut frontier: Vec<u64> = gone.iter().copied().collect();
        while !frontier.is_empty() {
            let f: HashSet<u64> = frontier.drain(..).collect();
            for (rel, cascade_spatial) in [("IFCRELVOIDSELEMENT", true), ("IFCRELFILLSELEMENT", true), ("IFCRELAGGREGATES", false), ("IFCRELNESTS", false)] {
                for r in self.ids_of(rel) {
                    let Ok(a) = self.args(r) else { continue };
                    let Some(whole) = a.get(4).and_then(Value::as_ref) else { continue };
                    if !f.contains(&whole) || (!cascade_spatial && self.type_of(whole).is_some_and(|t| SPATIAL.contains(&t))) {
                        continue;
                    }
                    let parts = match a.get(5) {
                        Some(Value::List(_)) => a[5].as_refs(),
                        Some(v) => v.as_ref().into_iter().collect(),
                        None => vec![],
                    };
                    for p in parts {
                        if self.contains(p) && gone.insert(p) {
                            frontier.push(p);
                        }
                    }
                }
            }
        }
        // clean every relationship that names a deleted element
        let mut out = Deleted::default();
        let mut orphan_sets: Vec<u64> = vec![];
        let rel_types: Vec<String> = self.type_names().into_iter().filter(|t| t.starts_with("IFCREL")).collect();
        for t in rel_types {
            for r in self.ids_of(&t) {
                let Some((_, a)) = self.raw(r) else { continue };
                let mut hit = false;
                raw::refs(a, |x| hit |= gone.contains(&x));
                if !hit {
                    continue;
                }
                let items = raw::split(a)?;
                let mut kill = false;
                let mut new_items: Vec<Vec<u8>> = Vec::with_capacity(items.len());
                for it in &items {
                    if it.first() == Some(&b'(') {
                        let list = raw::split(it)?;
                        let kept: Vec<&[u8]> = list.iter().copied().filter(|x| !raw::as_ref(x).is_some_and(|i| gone.contains(&i))).collect();
                        if kept.is_empty() && !list.is_empty() {
                            kill = true;
                        }
                        new_items.push(if kept.len() == list.len() { it.to_vec() } else { raw::join(&kept).into_bytes() });
                    } else {
                        if raw::as_ref(it).is_some_and(|i| gone.contains(&i)) {
                            kill = true;
                        }
                        new_items.push(it.to_vec());
                    }
                }
                if kill {
                    if t == "IFCRELDEFINESBYPROPERTIES" {
                        orphan_sets.extend(items.get(5).and_then(|x| raw::as_ref(x)));
                    }
                    self.remove(r);
                    out.relationships += 1;
                } else {
                    let args = raw::join(&new_items);
                    self.put(r, &t, args);
                    out.updated += 1;
                }
            }
        }
        // product shapes: IFC needs every IfcProductDefinitionShape to have a product
        let mut shapes: HashSet<u64> = HashSet::new();
        for &e in &gone {
            if let Some(r) = self.args(e).ok().and_then(|a| a.get(6).and_then(Value::as_ref)) {
                if self.type_of(r) == Some("IFCPRODUCTDEFINITIONSHAPE") {
                    shapes.insert(r);
                }
            }
        }
        let shapes_kept = self.referenced(&shapes, &gone, false);
        // object placements (IFC2X3: each places exactly one product), unless
        // a surviving placement is relative to them
        let mut places: HashSet<u64> = HashSet::new();
        for &e in &gone {
            if let Some(r) = self.args(e).ok().and_then(|a| a.get(5).and_then(Value::as_ref)) {
                if self.type_of(r) == Some("IFCLOCALPLACEMENT") {
                    places.insert(r);
                }
            }
        }
        let mut skip: HashSet<u64> = gone.clone();
        skip.extend(places.iter().copied());
        let mut places_kept = self.referenced(&places, &skip, true);
        let mut todo: Vec<u64> = places_kept.iter().copied().collect();
        while let Some(p) = todo.pop() {
            if let Some(parent) = self.args(p).ok().and_then(|a| a.first().and_then(Value::as_ref)) {
                if places.contains(&parent) && places_kept.insert(parent) {
                    todo.push(parent);
                }
            }
        }
        let mut elements: Vec<u64> = gone.iter().copied().collect();
        elements.sort_unstable();
        for &e in &elements {
            self.remove(e);
        }
        for s in shapes.into_iter().filter(|s| !shapes_kept.contains(s)).chain(places.into_iter().filter(|p| !places_kept.contains(p))) {
            self.remove(s);
        }
        out.elements = elements;
        // property sets no relationship or type uses any more
        if !orphan_sets.is_empty() {
            let mut used: HashSet<u64> = HashSet::new();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                if let Some(s) = self.args(r).ok().and_then(|a| a.get(5).and_then(Value::as_ref)) {
                    used.insert(s);
                }
            }
            for t in self.type_names().into_iter().filter(|t| Self::is_type_object(t)) {
                for id in self.ids_of(&t) {
                    if let Some((_, a)) = self.raw(id) {
                        raw::refs(a, |x| {
                            used.insert(x);
                        });
                    }
                }
            }
            for s in orphan_sets {
                if used.contains(&s) || !self.contains(s) {
                    continue;
                }
                let at = match self.type_of(s) {
                    Some("IFCPROPERTYSET") => 4,
                    Some("IFCELEMENTQUANTITY") => 5,
                    _ => continue,
                };
                let members = self.set_members(s, at)?;
                self.remove(s);
                for (m, _) in members {
                    if self.member_uses(m) == 0 {
                        self.remove(m);
                    }
                }
                out.property_sets += 1;
            }
        }
        Ok(out)
    }
}

impl Editor {
    /// Which of `targets` some entity outside `ignore` refers to. Types that
    /// never point at objects or shapes (points, faces, placements,
    /// properties, relationships, ...) are skipped, which is most of a file.
    /// With `placements`, placements are scanned too (they point at their parent).
    fn referenced(&self, targets: &HashSet<u64>, ignore: &HashSet<u64>, placements: bool) -> HashSet<u64> {
        use rayon::prelude::*;
        if targets.is_empty() {
            return HashSet::new();
        }
        const SKIP: &[&str] = &[
            "IFCCARTESIAN", "IFCDIRECTION", "IFCPOLY", "IFCFACE", "IFCAXIS", "IFCLOCALPLACEMENT", "IFCPROPERTY", "IFCQUANTITY", "IFCSHAPEREPRESENTATION",
            "IFCSTYLEDITEM", "IFCTRIANGULATED", "IFCPOLYGONALFACESET", "IFCINDEXED", "IFCEXTRUDED", "IFCCOLOUR", "IFCSURFACESTYLE", "IFCPRESENTATIONSTYLE",
            "IFCREL", "IFCCLOSEDSHELL", "IFCOPENSHELL", "IFCFACETEDBREP", "IFCMAPPEDITEM", "IFCBOOLEAN", "IFCHALFSPACE", "IFCPOLYGONALBOUNDEDHALFSPACE",
            "IFCPLANE", "IFCCIRCLE", "IFCLINE", "IFCVECTOR", "IFCTRIMMEDCURVE", "IFCCOMPOSITECURVE", "IFCRECTANGLEPROFILEDEF", "IFCCIRCLEPROFILEDEF",
            "IFCARBITRARY", "IFCMATERIAL", "IFCSIUNIT", "IFCPRODUCTDEFINITIONSHAPE", "IFCELEMENTQUANTITY", "IFCOWNERHISTORY",
        ];
        let mut found: HashSet<u64> = HashSet::new();
        for t in self.type_names() {
            if SKIP.iter().any(|p| t.starts_with(p)) && !(placements && t.ends_with("PLACEMENT") && !t.starts_with("IFCAXIS")) {
                continue;
            }
            let ids: Vec<u64> = self.ids_of(&t).into_iter().filter(|i| !ignore.contains(i)).collect();
            let hits: Vec<u64> = ids
                .par_iter()
                .flat_map_iter(|&id| {
                    let mut v = vec![];
                    if let Some((_, a)) = self.raw(id) {
                        raw::refs(a, |r| {
                            if targets.contains(&r) {
                                v.push(r);
                            }
                        });
                    }
                    v
                })
                .collect();
            found.extend(hits);
        }
        found
    }
}

/// Keep the measure type of the old value (`IFCLENGTHMEASURE(2.5)`) when the
/// new value is of the same kind (number, text or boolean).
fn keep_measure(old: Option<&Value>, new: PropValue) -> PropValue {
    let Some(Value::Typed(t, inner)) = old else { return new };
    if matches!(new, PropValue::Typed(..)) {
        return new;
    }
    let ty = String::from_utf8_lossy(t).to_string();
    let same = matches!(
        (inner.as_ref(), &new),
        (Value::Int(_) | Value::Real(_), PropValue::Integer(_) | PropValue::Real(_))
            | (Value::Str(_), PropValue::Label(_) | PropValue::Text(_))
            | (Value::Enum(_), PropValue::Bool(_))
    );
    if same {
        PropValue::Typed(ty, Box::new(new))
    } else {
        new
    }
}

/// JSON → STEP parameter text for an attribute.
fn step_value(v: &Json, kind: Kind) -> Result<String> {
    Ok(match v {
        Json::Null => "$".into(),
        Json::Bool(b) => if *b { ".T." } else { ".F." }.into(),
        Json::Number(n) => match (kind, n.as_i64()) {
            (Kind::Real, _) | (_, None) => step::real(n.as_f64().unwrap_or(0.0)),
            (Kind::Text, Some(i)) => step::string(&i.to_string()),
            (_, Some(i)) => i.to_string(),
        },
        Json::String(s) => match kind {
            Kind::Enum => {
                let u = s.trim().trim_matches('.').to_ascii_uppercase();
                if !step::is_identifier(&u) {
                    bail!("{s:?} is not an enumeration value");
                }
                format!(".{u}.")
            }
            Kind::Guid => {
                if !ifcnext_write::guid::is_valid(s) {
                    bail!("{s:?} is not a GlobalId (22 IFC base-64 characters)");
                }
                format!("'{s}'")
            }
            Kind::Real => step::real(s.trim().parse::<f64>().map_err(|_| Error(format!("{s:?} is not a number")))?),
            _ => step::string(s),
        },
        Json::Object(o) => {
            if let Some(r) = o.get("step").and_then(Json::as_str) {
                let wrapped = format!("({r})");
                let parsed = ifcnext::parse_args(wrapped.as_bytes()).map_err(|e| Error(format!("raw STEP value {r:?}: {}", e.0)))?;
                if parsed.len() != 1 {
                    bail!("raw STEP value {r:?} must be one value");
                }
                r.to_string()
            } else {
                match ifcnext_write::json::prop_value(v)? {
                    Some(p) => p.to_step()?,
                    None => "$".into(),
                }
            }
        }
        Json::Array(_) => bail!("lists are not supported here; use {{\"step\": \"(...)\"}}"),
    })
}
