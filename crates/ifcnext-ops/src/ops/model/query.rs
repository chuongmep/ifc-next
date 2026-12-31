//! Read-only queries over a model: entities, elements, totals and properties.

use super::name_hints::{mixed_unit_warnings, name_hints};
use super::spatial_report::{host_warnings, spatial_report, storey_name_warnings, NO_PATH};
use crate::args::str_list;
use crate::{ErrorCode, OpError, OpResult};
use ifcnext::georef::MapPosition;
use ifcnext::math::{v3, V3};
use ifcnext::meta::json_str;
use ifcnext::query::{self, Filter, Query};
use ifcnext::types::is_physical;
use ifcnext::units::Units;
use ifcnext_write::schema::tables;
use rayon::prelude::*;
use ifcnext::{Entity, FxMap, Model, Value};
use serde_json::{json, Value as Json};

/// One entity as a JSON record: {"id":1,"type":"IFCWALL","args":[...]}.
/// An entity whose arguments do not parse is
/// `{"id","type","args":null,"error":{"code":"ifc","message"}}`, never `"args":[]`.
pub fn entity_json(e: &ifcnext::Entity) -> String {
    match e.args() {
        Ok(a) => ifcnext::common::entity_json(e.id(), e.type_name(), &a),
        Err(err) => json!({"id": e.id(), "type": e.type_name(), "args": null, "error": {"code": ErrorCode::Ifc.as_str(), "message": format!("#{}: {}", e.id(), err.0)}}).to_string(),
    }
}

/// Build an element query from `{"types":[..],"where":[..],"select":[..],"limit":n}`
/// (shared with the CLI `elements` command); a list may also be one
/// comma-separated string (see [`crate::args`]).
pub fn element_query(req: &Json) -> OpResult<Query> {
    let filters = str_list(req, "where")?.unwrap_or_default().iter().map(|f| Filter::parse(f).map_err(|e| OpError::new(ErrorCode::BadRequest, e.0))).collect::<OpResult<Vec<_>>>()?;
    // a field asked for twice is one column: a record cannot have two of the same name
    let select = str_list(req, "select")?.map(|fields| {
        let mut seen = std::collections::HashSet::new();
        fields.into_iter().filter(|f| seen.insert(f.clone())).collect()
    });
    Ok(Query { types: str_list(req, "types")?.unwrap_or_default(), filters, select, limit: req.get("limit").and_then(Json::as_u64).map(|l| l as usize) })
}

/// How many records `offset` leaves out before the first; `q` finds that many more.
pub(super) fn skipped(req: &Json, q: &mut Query) -> OpResult<usize> {
    let skip = match req.get("offset") {
        None | Some(Json::Null) => 0,
        Some(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "offset must be a whole number"))?,
    };
    q.limit = q.limit.map(|l| l.saturating_add(skip));
    Ok(skip)
}

fn ids(req: &Json) -> OpResult<Vec<u64>> {
    let v = req.get("ids").and_then(Json::as_array).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing array argument \"ids\""))?;
    v.iter().map(|x| x.as_u64().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "ids must be integers"))).collect()
}

/// `info`: `{"schema","entities","bytes","duplicates","types":{TYPE: count}}`;
/// with `"map_position"` when the file says where it is on the map.
/// `{"top": n}` keeps the n most frequent types (0 or absent: all). `{"points": [[x, y, z], ..]}`
/// (metres in the model) gives the same points on the map, as `"map_position": {"points": ..}`.
pub fn info(m: &Model, req: &Json) -> OpResult<Json> {
    let counts = m.type_counts();
    let top = req.get("top").and_then(Json::as_u64).map(|t| t as usize).filter(|&t| t > 0).unwrap_or(counts.len());
    let types: serde_json::Map<String, Json> = counts.iter().take(top).map(|(t, n)| (t.to_string(), json!(n))).collect();
    let mut out = json!({
        "schema": m.schema(),
        "entities": m.len(),
        "bytes": m.file_size(),
        "duplicates": m.duplicates.len(),
        "type_count": counts.len(),
        "types": types,
    });
    let place = MapPosition::of(m);
    if let Some(p) = &place {
        out["map_position"] = map_position_json(p);
    }
    if let Some(points) = points(req)? {
        let bad = |why: &str| OpError::new(ErrorCode::BadRequest, format!("the points cannot be put on the map: {why}"));
        let place = place.ok_or_else(|| bad("the file does not say where the model is"))?;
        let to_map = place.to_map.ok_or_else(|| bad("the file gives latitude and longitude, not a map"))?;
        out["map_position"]["points"] = points.into_iter().map(|p| to_map.point(p)).map(|p| json!([p.x, p.y, p.z])).collect();
    }
    let mut warnings: Vec<String> = incomplete_warning(m).into_iter().collect();
    warnings.extend(ifcnext::units::unit_warnings(m));
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The `points` of `req`: `[[x, y, z], ..]`, or text such as `"0,0,0; 1.5,2,0"`.
fn points(req: &Json) -> OpResult<Option<Vec<V3>>> {
    let bad = || OpError::new(ErrorCode::BadRequest, "points must be a list of [x, y, z], or text such as \"0,0,0; 1.5,2,0\", in metres");
    let point = |numbers: Vec<Option<f64>>| match numbers[..] {
        [Some(x), Some(y), Some(z)] if [x, y, z].iter().all(|v| v.is_finite()) => Ok(v3(x, y, z)),
        _ => Err(bad()),
    };
    match req.get("points") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(s)) => s.split(';').map(|p| point(p.split(',').map(|n| n.trim().parse().ok()).collect())).collect::<OpResult<_>>().map(Some),
        Some(Json::Array(list)) => list.iter().map(|p| point(p.as_array().ok_or_else(bad)?.iter().map(Json::as_f64).collect())).collect::<OpResult<_>>().map(Some),
        Some(_) => Err(bad()),
    }
}

/// `{"crs","east","north","height","rotation","scale"?,"source","id"}`: where the origin of a
/// model is on the map, in metres, and the angle from east to its x axis in degrees. The
/// numbers are null for a place given as latitude and longitude.
fn map_position_json(p: &MapPosition) -> Json {
    let origin = p.origin();
    let mut out = json!({
        "crs": p.crs, "east": origin.map(|o| o.x), "north": origin.map(|o| o.y), "height": origin.map(|o| o.z),
        "rotation": p.rotation().map(|r| (r * 1e9).round() / 1e9), "source": p.source, "id": p.id,
    });
    if let Some(s) = p.to_map.map(|t| t.x.len()).filter(|s| (s - 1.0).abs() > 1e-9) {
        out["scale"] = json!(s);
    }
    out
}

/// The warning for a file without its `END-ISO-10303-21;` trailer (see
/// [`Model::is_complete`]), and for other models in its zip archive: `info`, `count`, `group`,
/// `convert` and `validate` carry it.
pub fn incomplete_warning(m: &Model) -> Option<String> {
    let cut = (!m.is_complete()).then(|| {
        "the file does not end with END-ISO-10303-21;: it may be cut off (still being copied, written or downloaded), so it may hold only part of the model and counts may be short".to_string()
    });
    match (cut, &m.not_read) {
        (Some(cut), Some(more)) => Some(format!("{cut}. Also, {more}")),
        (cut, more) => cut.or_else(|| more.clone()),
    }
}

/// What to say about the file next to a full list or export: that it is cut off, and that lines cannot be read.
/// Reads the line of every object, until the table of the model is there; `info`, `count` and `group` answer from the index and do not.
pub fn file_warnings(m: &Model) -> Vec<String> {
    incomplete_warning(m).into_iter().chain(unreadable_warning(m)).collect()
}

/// The warning for elements, relations, property sets and other objects with a GlobalId whose line has a
/// syntax error: they are in no list and no 3D model, and nothing else tells that they are missing.
pub fn unreadable_warning(m: &Model) -> Option<String> {
    const NAMED: usize = 5;
    if m.is_known_readable() {
        return None;
    }
    let schema = tables::of(&m.schema());
    let types: Vec<&String> = m.type_names().iter().filter(|ty| schema.is_a(ty, "IFCROOT")).collect();
    let mut bad: Vec<(u64, &str)> = types.into_par_iter().flat_map(|ty| m.par_by_type(ty).filter(|e| e.args().is_err()).map(move |e| (e.id(), ty.as_str()))).collect();
    bad.sort_unstable();
    let named: Vec<String> = bad.iter().take(NAMED).map(|(id, ty)| format!("#{id} {ty}")).collect();
    let more = if bad.len() > NAMED { ", ..." } else { "" };
    let (what, it) = if bad.len() == 1 { ("object has a line that cannot be read and is", "it") } else { ("objects have lines that cannot be read and are", "them") };
    (!bad.is_empty()).then(|| format!("{} {what} left out, with what belongs to {it}: {}{more} (ifcnext validate names each error)", bad.len(), named.join(", ")))
}

/// `units`: `{"fields"?: ["Pset.Prop", ..]}` → `{"project": {"LENGTHUNIT": "mm", ..},
/// "fields": {"Pset.Prop": "mm", ..}}`: the project's units by unit type, and the unit of
/// each property field that has one, the one `elements` and `group` give its values in (the
/// project's unit of the value's kind; a unit named on the property is converted to it). Fields without a unit are left out.
pub fn units(m: &Model, req: &Json) -> OpResult<Json> {
    let u = Units::of(m);
    let fields = str_list(req, "fields")?.unwrap_or_default();
    let project: serde_json::Map<String, Json> = u.all().map(|(k, v)| (k.to_string(), json!(v))).collect();
    let by_field: serde_json::Map<String, Json> = ifcnext::meta::field_units(m, &u, &fields).into_iter().map(|(k, v)| (k, json!(v))).collect();
    Ok(json!({"project": project, "fields": by_field}))
}

/// `tree`: the spatial structure, one root per `IfcProject`: `[{id, type, name,
/// guid, children}]` (aggregated, nested and contained objects, each once; an object that a place only refers
/// to, as a fire zone, when it has no other place). The first
/// root also has `"unplaced": [{id, type, name, guid}]` when elements are in no storey or
/// other place, and so in none of the trees.
pub fn tree(m: &Model) -> Json {
    fn node(n: &ifcnext::meta::Node) -> Json {
        json!({"id": n.id, "type": n.ty, "name": n.name, "guid": n.guid, "children": n.children.iter().map(node).collect::<Vec<_>>()})
    }
    let roots = ifcnext::meta::spatial_tree(m);
    let unplaced = unplaced(m);
    let mut out: Vec<Json> = roots.iter().map(node).collect();
    if let Some(first) = out.first_mut().filter(|_| !unplaced.is_empty()) {
        first["unplaced"] = unplaced
            .iter()
            .map(|e| {
                let (guid, name) = guid_and_name(e);
                json!({"id": e.id(), "type": e.type_name(), "name": name, "guid": guid})
            })
            .collect();
    }
    Json::Array(out)
}

/// The elements that are in none of the spatial trees, by id: they are in no storey or other place,
/// nor part of an element that is. Openings, and markings on a surface, belong to an
/// element in another way and are left out.
fn unplaced(m: &Model) -> Vec<Entity<'_>> {
    let placed = ifcnext::meta::placed_ids(m);
    let is_element = |ty: &str| is_physical(ty) && tables::all().iter().any(|s| s.is_a(ty, "IFCELEMENT") && !s.is_a(ty, "IFCFEATUREELEMENT"));
    let types: Vec<&str> = m.type_counts().into_iter().map(|(ty, _)| ty).filter(|ty| is_element(ty)).collect();
    let mut out: Vec<Entity> = types.into_par_iter().flat_map(|ty| m.par_by_type(ty).filter(|e| placed.binary_search(&e.id()).is_err())).collect();
    out.par_sort_unstable_by_key(|e| e.id());
    out
}

/// GlobalId and name of an element, empty when it has none.
fn guid_and_name(e: &Entity) -> (String, String) {
    let (guid, name) = ifcnext::meta::guid_and_name(e.type_name(), &e.args().unwrap_or_default());
    (guid.unwrap_or_default(), name.unwrap_or_default())
}

/// The warning for elements that are in no place of the tree.
pub fn unplaced_warning(m: &Model) -> Option<String> {
    const NAMED: usize = 5;
    let ids = unplaced(m);
    let named: Vec<String> = ids.iter().take(NAMED).map(|e| format!("#{} {} {}", e.id(), e.type_name(), json_str(&guid_and_name(e).1))).collect();
    let more = if ids.len() > NAMED { ", ..." } else { "" };
    let (what, s) = if ids.len() == 1 { ("element is", "it") } else { ("elements are", "they") };
    (!ids.is_empty()).then(|| format!("{} {what} in no storey, space or other place, so {s} cannot be found by floor and many programs do not show {}: {}{more} (all: elements with the filter !container?)", ids.len(), if ids.len() == 1 { "it" } else { "them" }, named.join(", ")))
}

/// One object and its property and quantity sets: a record of `props`.
pub struct ObjectProps {
    pub id: u64,
    pub type_name: String,
    pub guid: Option<String>,
    pub name: Option<String>,
    /// `{"Pset": {"Prop": value}}`, as JSON text.
    pub properties: String,
    /// `{"Pset": {"Prop": "mm"}}`, as JSON text: the values that are not in the unit of
    /// the project because they have one of their own (`{}`: none).
    pub own_units: String,
}

impl ObjectProps {
    /// `args`: the arguments of `e`; `psets`: the `pset_index` of the model; `units`: its units.
    pub fn new(m: &Model, psets: &FxMap<u64, Vec<u64>>, units: &Units, e: &Entity, args: &[Value]) -> ObjectProps {
        let (guid, name) = ifcnext::meta::guid_and_name(e.type_name(), args);
        ObjectProps {
            id: e.id(),
            type_name: e.type_name().to_string(),
            guid,
            name,
            properties: ifcnext::meta::properties_json(m, psets, e.id()),
            own_units: ifcnext::meta::own_units_json(m, psets, units, e.id()),
        }
    }

    /// `{"id","type","guid","name","properties","own_units"?}`; a missing GlobalId or name is
    /// `null`, `own_units` is left out when there are none.
    pub fn to_json(&self) -> String {
        let text = |v: &Option<String>| v.as_deref().map_or_else(|| "null".to_string(), json_str);
        let own_units = if self.own_units == "{}" { String::new() } else { format!(r#","own_units":{}"#, self.own_units) };
        format!(r#"{{"id":{},"type":{},"guid":{},"name":{},"properties":{}{own_units}}}"#, self.id, json_str(&self.type_name), text(&self.guid), text(&self.name), self.properties)
    }
}

/// Objects `props` answers when no `limit` is given, and at most.
pub const PROPS_DEFAULT_LIMIT: usize = 100;
pub const PROPS_MAX: usize = 1000;

/// `props`: every property and quantity set of objects (type values first,
/// the object's own over them), as `ifcnext props` prints them. The objects:
/// `{"ids":[..]}`, or `{"types"?,"where"?,"limit"?}` (100 by default, at
/// most 1000) → `[{"id","type","guid","name","properties":{"Pset":{"Prop":
/// value}},"own_units"?:{"Pset":{"Prop":"mm"}}} or null, ...]` (pre-serialised; null: no
/// such entity). Values are as the file has them: in the unit that `units` gives,
/// but for those in `own_units`.
pub fn props(m: &Model, req: &Json) -> OpResult<String> {
    let too_many = |n: usize| OpError::new(ErrorCode::BadRequest, format!("props answers at most {PROPS_MAX} objects a call ({n} asked): page with ids, or narrow types and where"));
    let wanted: Vec<u64> = if req.get("ids").is_some() {
        ids(req)?
    } else {
        let mut q = element_query(req)?;
        let limit = q.limit.unwrap_or(PROPS_DEFAULT_LIMIT);
        if limit > PROPS_MAX {
            return Err(too_many(limit));
        }
        q.limit = Some(limit);
        q.select = Some(vec!["id".into()]);
        let mut v = Vec::new();
        q.run(m, |r| {
            v.push(r.id);
            true
        })?;
        v
    };
    if wanted.len() > PROPS_MAX {
        return Err(too_many(wanted.len()));
    }
    let idx = ifcnext::meta::pset_index(m);
    let units = Units::of(m);
    let rows: Vec<String> = wanted
        .iter()
        .map(|&id| {
            let Some(e) = m.get(id) else { return "null".to_string() };
            ObjectProps::new(m, &idx, &units, &e, &e.args().unwrap_or_default()).to_json()
        })
        .collect();
    Ok(format!("[{}]", rows.join(",")))
}

/// `fields`: what `select` and `where` may name for the matching objects:
/// `{"types"?,"where"?}` → `{"elements": n, "fields": [built-in fields],
/// "properties": [{"field": "Pset.Prop", "count": objects with it}]}`, the
/// properties by name.
pub fn fields(m: &Model, req: &Json) -> OpResult<Json> {
    let mut q = element_query(req)?;
    q.select = None;
    q.limit = None;
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut n = 0usize;
    q.run(m, |r| {
        n += 1;
        let mut mine: Vec<String> = r.props.iter().map(|(s, p, _)| format!("{s}.{p}")).collect();
        mine.sort_unstable();
        mine.dedup();
        for f in mine {
            *seen.entry(f).or_default() += 1;
        }
        true
    })?;
    let mut props: Vec<(String, usize)> = seen.into_iter().collect();
    props.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()).then_with(|| a.0.cmp(&b.0)));
    Ok(json!({
        "elements": n,
        "fields": query::FIELDS,
        "properties": props.into_iter().map(|(f, c)| json!({"field": f, "count": c})).collect::<Vec<_>>(),
    }))
}

/// `get`: `{"ids":[..]}` → `[record or null, ...]` (pre-serialised).
pub fn get(m: &Model, req: &Json) -> OpResult<String> {
    let recs: Vec<String> = ids(req)?.into_iter().map(|id| m.get(id).map(|e| entity_json(&e)).unwrap_or_else(|| "null".into())).collect();
    Ok(format!("[{}]", recs.join(",")))
}

/// The warnings of [`name_hints`], when there are any.
fn add_name_hints(m: &Model, q: &Query, fields: &[String], found: bool, warnings: &mut Option<Vec<String>>) {
    let hints = name_hints(m, q, fields, found);
    if !hints.is_empty() {
        warnings.get_or_insert_with(Vec::new).extend(hints);
    }
}

/// `count`: `{"types"?,"where"?,"limit"?}` → `{"count": n}`. When a filter reads
/// `storey` or `container`, also `"spatial"` and `"warnings"` (see `spatial_report`);
/// `"warnings"` also when the file is incomplete (see `incomplete_warning`), and
/// when IFC2X3 occurrences stand for an IFC4 class of `types` (see `stand_in_notes`),
/// and for names the model does not have (see [`name_hints`]), those of `select` too.
pub fn count(m: &Model, req: &Json) -> OpResult<Json> {
    let q = element_query(req)?;
    let n = q.count(m)?;
    let mut out = json!({"count": n});
    let mut warnings: Option<Vec<String>> = None;
    if let Some((spatial, w)) = spatial_report(m, &q)? {
        out["spatial"] = spatial;
        warnings = Some(w);
    }
    stand_in_notes(m, &q, &mut warnings);
    add_name_hints(m, &q, q.select.as_deref().unwrap_or_default(), n > 0, &mut warnings);
    if let Some(w) = incomplete_warning(m) {
        warnings.get_or_insert_with(Vec::new).insert(0, w);
    }
    if let Some(w) = warnings {
        out["warnings"] = json!(w);
    }
    Ok(out)
}

/// IFC2X3 occurrences selected for an IFC4 class (`IfcFlowSegment` typed by
/// `IfcDuctSegmentType` for `IfcDuctSegment`): one warning per class, since
/// their records say `IFCFLOWSEGMENT` in `type`.
fn stand_in_notes(m: &Model, q: &Query, warnings: &mut Option<Vec<String>>) {
    let notes = q.stand_ins(m).notes();
    if !notes.is_empty() {
        warnings.get_or_insert_with(Vec::new).extend(notes);
    }
}

/// `group`: `{"types"?,"where"?,"by":[..],"sum"?:[..]}` →
/// `{"by":[..],"sum":[..],"rows":[{"keys":[..],"count":n,"sums":[..]}]}`. With a
/// `storey` / `container` filter also `"spatial"` (see `spatial_report`); with a
/// filter `"warnings"` too, and with a key on those fields `"warnings"` when there
/// is something to say (objects without a storey / container are the rows whose
/// key for it is empty), and for names the model does not have (see [`name_hints`]).
pub fn group(m: &Model, req: &Json) -> OpResult<Json> {
    let q = element_query(req)?;
    let (keys, sums) = (str_list(req, "by")?.unwrap_or_default(), str_list(req, "sum")?.unwrap_or_default());
    let groups = query::group(m, &q, &keys, &sums)?;
    let mut out = json!({"by": keys, "sum": sums});
    let mut warnings: Option<Vec<String>> = None;
    if let Some((spatial, w)) = spatial_report(m, &q)? {
        out["spatial"] = spatial;
        warnings = Some(w);
    }
    stand_in_notes(m, &q, &mut warnings);
    // grouping by a spatial field: the "" group holds the objects without one
    let mut fields: Vec<String> = Vec::new();
    for k in &keys {
        let k = k.to_ascii_lowercase();
        if (k == "storey" || k == "container") && !fields.contains(&k) {
            fields.push(k);
        }
    }
    if !fields.is_empty() {
        let w = warnings.get_or_insert_with(Vec::new);
        let c = q.coverage(m, fields)?;
        if c.unassigned > 0 {
            let f = c.fields.join(" / ");
            w.push(format!("{} of the {} spaces and elements matched have no {f} ({NO_PATH}): they are in the rows whose {f} key is empty", c.unassigned, c.candidates));
        }
        // a storey filter has already reported the host mismatches, with the list
        let hosts = if out["spatial"].get("host_mismatch").is_some() { Vec::new() } else { host_warnings(&c.storey_mismatches, false) };
        for n in storey_name_warnings(&c.duplicate_storeys).into_iter().chain(hosts) {
            if !w.contains(&n) {
                w.push(n);
            }
        }
    }
    // keys and sums without any value: the name may be wrong
    let no_key = keys.iter().enumerate().filter(|(i, _)| groups.iter().all(|g| g.0[*i].is_empty())).map(|(_, k)| k);
    let no_sum = sums.iter().enumerate().filter(|(i, _)| groups.iter().all(|g| g.2[*i] == 0.0)).map(|(_, k)| k);
    let unfound: Vec<String> = no_key.chain(no_sum).cloned().collect();
    add_name_hints(m, &q, &unfound, !groups.is_empty(), &mut warnings);
    let mixed = mixed_unit_warnings(m, Some(&sums));
    if !mixed.is_empty() {
        warnings.get_or_insert_with(Vec::new).extend(mixed);
    }
    if let Some(w) = incomplete_warning(m) {
        warnings.get_or_insert_with(Vec::new).insert(0, w);
    }
    out["rows"] = Json::Array(groups.into_iter().map(|(k, n, s)| json!({"keys": k, "count": n, "sums": s})).collect());
    // a spatial filter always reports (an empty list says the data was checked);
    // a spatial key only when there is something to say
    if let Some(w) = warnings.filter(|w| out.get("spatial").is_some() || !w.is_empty()) {
        out["warnings"] = json!(w);
    }
    Ok(out)
}

/// `elements` as one JSON array (for hosts that cannot stream records, such as
/// the browser): `{"types"?,"where"?,"select"?,"limit"?,"offset"?}` → `[record, ..]`.
pub fn elements_array(m: &Model, req: &Json) -> OpResult<String> {
    let mut q = element_query(req)?;
    let mut skip = skipped(req, &mut q)?;
    let sel = q.select.clone();
    let mut out = String::from("[");
    q.run(m, |r| {
        if skip > 0 {
            skip -= 1;
            return true;
        }
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(&r.to_json(sel.as_deref()));
        true
    })?;
    out.push(']');
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::spatial_report::tests::doors;
    use super::*;

    #[test]
    fn units_of_the_project_and_of_fields() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let fields = ["Qto_WallBaseQuantities.Length", "qto_wallbasequantities.length", "Pset_WallCommon.FireRating", "Nope.X", "name"];
        let u = units(&m, &json!({"fields": fields})).unwrap();
        assert_eq!(u["project"]["LENGTHUNIT"], "mm", "{u}");
        assert_eq!(u["fields"], json!({"Qto_WallBaseQuantities.Length": "mm", "qto_wallbasequantities.length": "mm"}), "{u}");
        assert_eq!(units(&m, &json!({})).unwrap()["fields"], json!({}));
        assert!(units(&m, &json!({"fields": 5})).is_err());
    }

    /// `props` gives values as the file has them, `units` the unit that `elements` gives
    /// them in: a value with a unit of its own has it next to it.
    /// 5 EUR and 5 USD were 10, without a word, and both EUR in the exported table.
    #[test]
    fn different_currencies_are_warned_about_and_not_mislabelled() {
        let m = Model::from_bytes(b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('0000000000000000000001',$,'p',$,$,$,$,$,#2);\n\
            #2=IFCUNITASSIGNMENT((#3));\n#3=IFCMONETARYUNIT('EUR');\n#4=IFCMONETARYUNIT('USD');\n\
            #10=IFCWALL('0000000000000000000010',$,'A',$,$,$,$,$,$);\n#11=IFCPROPERTYSINGLEVALUE('Cost',$,IFCMONETARYMEASURE(5.),$);\n#12=IFCPROPERTYSET('0000000000000000000012',$,'P',$,(#11));\n\
            #13=IFCRELDEFINESBYPROPERTIES('0000000000000000000013',$,$,$,(#10),#12);\n\
            #20=IFCWALL('0000000000000000000020',$,'B',$,$,$,$,$,$);\n#21=IFCPROPERTYSINGLEVALUE('Cost',$,IFCMONETARYMEASURE(5.),#4);\n#22=IFCPROPERTYSET('0000000000000000000022',$,'P',$,(#21));\n\
            #23=IFCRELDEFINESBYPROPERTIES('0000000000000000000023',$,$,$,(#20),#22);\nENDSEC;\nEND-ISO-10303-21;\n".to_vec()).unwrap();
        let mixed = |v: &Json| v["warnings"].to_string().matches("P.Cost are in EUR and USD").count();
        let groups = group(&m, &json!({"types": ["IfcWall"], "by": ["type"], "sum": ["P.Cost"]})).unwrap();
        assert_eq!((mixed(&groups), groups["rows"][0]["sums"][0].as_f64()), (1, Some(10.0)));
        assert_eq!(mixed(&count(&m, &json!({"where": ["P.Cost>1"]})).unwrap()), 1);
        assert_eq!(mixed(&count(&m, &json!({"types": ["IfcWall"]})).unwrap()), 0);
        let options = crate::ops::convert::options(&json!({"format": "ndjson", "tables": ["properties"]})).unwrap();
        let (table, _) = ifcnext_convert::convert_bytes(&m, &options).unwrap();
        let table = String::from_utf8(table).unwrap();
        let units: Vec<Json> = table.lines().map(|l| serde_json::from_str::<Json>(l).unwrap()["unit"].clone()).collect();
        assert_eq!(units, ["EUR", "USD"], "{table}");
    }

    #[test]
    fn props_name_the_units_that_are_not_the_ones_of_the_project() {
        let m = Model::from_bytes(
            b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT((#3,#4));\n\
              #3=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n#4=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#5=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n\
              #10=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'A',$,$,$,$,$,$);\n#11=IFCWALL('2aS3BCk291UvhgP2a6eflL',$,'B',$,$,$,$,$,$);\n\
              #20=IFCQUANTITYAREA('Area',$,#5,5000000.,$);\n#21=IFCQUANTITYAREA('Same',$,#3,5.,$);\n#22=IFCQUANTITYLENGTH('Length',$,$,4000.,$);\n#23=IFCELEMENTQUANTITY('3aS3BCk291UvhgP2a6eflL',$,'Q',$,$,(#20,#21,#22));\n\
              #24=IFCQUANTITYAREA('Area',$,$,5.,$);\n#25=IFCELEMENTQUANTITY('4aS3BCk291UvhgP2a6eflL',$,'Q',$,$,(#24));\n\
              #30=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#23);\n#31=IFCRELDEFINESBYPROPERTIES('6aS3BCk291UvhgP2a6eflL',$,$,$,(#11),#25);\nENDSEC;\nEND-ISO-10303-21;\n"
                .to_vec(),
        )
        .unwrap();
        let p: Json = serde_json::from_str(&props(&m, &json!({"ids": [10, 11]})).unwrap()).unwrap();
        assert_eq!(p[0]["properties"], json!({"Q": {"Area": 5000000, "Same": 5, "Length": 4000}}));
        assert_eq!(p[0]["own_units"], json!({"Q": {"Area": "mm²"}}));
        assert_eq!((&p[1]["properties"], p[1].get("own_units")), (&json!({"Q": {"Area": 5}}), None));
        assert_eq!(units(&m, &json!({"fields": ["Q.Area"]})).unwrap()["fields"], json!({"Q.Area": "m²"}));
    }

    #[test]
    fn props_and_fields() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let by_id: Json = serde_json::from_str(&props(&m, &json!({"ids": [100, 999_999]})).unwrap()).unwrap();
        assert_eq!((&by_id[0]["id"], &by_id[0]["type"], &by_id[1]), (&json!(100), &json!("IFCWALL"), &Json::Null), "{by_id}");
        assert!(by_id[0]["properties"].as_object().is_some_and(|o| !o.is_empty()), "{by_id}");
        let by_type: Json = serde_json::from_str(&props(&m, &json!({"types": "IfcWall"})).unwrap()).unwrap();
        assert_eq!(by_type, Json::Array(vec![by_id[0].clone()]));
        assert!(props(&m, &json!({"limit": 5000})).is_err() && props(&m, &json!({"ids": (0..1001).collect::<Vec<u64>>()})).is_err());
        let f = fields(&m, &json!({"types": "IfcWall"})).unwrap();
        assert_eq!(f["elements"], json!(1));
        assert!(f["fields"].as_array().unwrap().contains(&json!("storey")));
        let names: Vec<&str> = f["properties"].as_array().unwrap().iter().map(|p| p["field"].as_str().unwrap()).collect();
        assert!(names.contains(&"Qto_WallBaseQuantities.Length"), "{names:?}");
        assert!(f["properties"].as_array().unwrap().iter().all(|p| p["count"] == json!(1)));
    }

    /// `Node::to_json` (the library, which has no JSON dependency) and `tree` write the same.
    #[test]
    fn tree_agrees_with_the_library() {
        let m = Model::open(concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc")).unwrap();
        let library: Vec<Json> = m.tree().iter().map(|n| serde_json::from_str(&n.to_json()).unwrap()).collect();
        assert!(!library.is_empty());
        assert_eq!(tree(&m), Json::Array(library));
    }

    #[test]
    fn tree_is_the_spatial_structure() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let t = tree(&m);
        let roots = t.as_array().unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0]["type"], "IFCPROJECT");
        // every node has the same fields, and the walls sit somewhere below the project
        fn walk<'a>(n: &'a Json, out: &mut Vec<&'a Json>) {
            for k in ["id", "type", "name", "guid", "children"] {
                assert!(n.get(k).is_some(), "{k} missing in {n}");
            }
            out.push(n);
            n["children"].as_array().unwrap().iter().for_each(|c| walk(c, out));
        }
        let mut all = Vec::new();
        walk(&roots[0], &mut all);
        assert!(all.iter().any(|n| n["type"].as_str().unwrap().starts_with("IFCWALL")), "{t}");
    }

    #[test]
    fn cut_off_files_are_reported() {
        let full = String::from_utf8(doors().bytes().to_vec()).unwrap();
        // cut after a whole statement: it still opens, with fewer doors
        let cut = &full[..full.find("#12=").unwrap()];
        let m = Model::from_bytes(cut.as_bytes().to_vec()).unwrap();
        assert!(!m.is_complete());
        let r = count(&m, &json!({"types": ["IfcDoor"]})).unwrap();
        assert_eq!(r["count"], 2);
        assert!(r["warnings"][0].as_str().unwrap().contains("may be cut off"), "{r}");
        assert!(info(&m, &json!({})).unwrap()["warnings"][0].as_str().unwrap().contains("may be cut off"));
        let g = group(&m, &json!({"types": ["IfcDoor"], "by": ["type"]})).unwrap();
        assert_eq!(g["warnings"].as_array().unwrap().len(), 1, "{g}");
        // the whole file, also with whitespace, a comment or padding after the trailer
        for tail in ["", "\n\n", "\n/* end */\n", "\0\0"] {
            let m = Model::from_bytes(format!("{full}{tail}").into_bytes()).unwrap();
            assert!(m.is_complete(), "{tail:?}");
            assert!(info(&m, &json!({})).unwrap().get("warnings").is_none());
        }
        assert_eq!(count(&doors(), &json!({"types": ["IfcDoor"]})).unwrap(), json!({"count": 4}));
    }

    #[test]
    fn ifc2x3_stand_ins_are_counted_and_reported() {
        let open = |f: &str| Model::open(format!("{}/../ifcnext-core/tests/data/{f}.ifc", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let (old, new) = (open("mep_ifc2x3"), open("mep_ifc4"));
        let req = json!({"types": ["IfcDuctSegment", "IfcAirTerminal"]});
        assert_eq!(count(&new, &req).unwrap(), json!({"count": 3}), "IFC4 needs no note");
        let r = count(&old, &req).unwrap();
        assert_eq!(r["count"], 3, "{r}");
        let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert_eq!(w.len(), 2, "{r}");
        assert!(w[0].contains("IFCDUCTSEGMENT") && w[0].contains("2 elements of class IFCFLOWSEGMENT typed by IFCDUCTSEGMENTTYPE"), "{r}");
        assert!(w[1].contains("1 element of class IFCFLOWTERMINAL"), "{r}");
        let g = group(&old, &json!({"types": ["IfcDuctSegment"], "by": ["storey"]})).unwrap();
        assert_eq!(g["rows"], json!([{"keys": ["Level 1"], "count": 2, "sums": []}]), "{g}");
        assert!(g["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("IFC2X3 has no IFCDUCTSEGMENT")), "{g}");
        // the generic class itself needs no note
        assert!(count(&old, &json!({"types": ["IfcFlowSegment"]})).unwrap().get("warnings").is_none());
    }
}
