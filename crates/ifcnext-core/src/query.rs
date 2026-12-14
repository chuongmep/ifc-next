//! Element queries for agents and data pipelines.
//!
//! Every IFC object (an entity with a GlobalId that is not a relationship or
//! a property definition) becomes a flat [`Record`]: built-in fields
//! (`id`, `type`, `guid`, `name`, `description`, `object_type`, `tag`,
//! `storey`, `container`, `type_name`, `material`) plus every property and
//! quantity as `Pset.Property`. Records can be filtered (`--where`),
//! projected (`--select`) and grouped, and are produced in parallel
//! batches so memory stays bounded on huge files.

use crate::meta::json_str;
use crate::attr::{self, RelSpec};
use crate::pset::PropValue;
use crate::{bail, Entity, FxMap, Model, Result, Value};
use rayon::prelude::*;

/// Built-in fields, in output order.
pub const FIELDS: &[&str] = &["id", "type", "guid", "name", "description", "object_type", "tag", "storey", "container", "type_name", "material"];

/// A field value.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    /// No value (`$`, `*` or an unknown logical).
    Null,
    /// Boolean (`.T.` / `.F.`).
    Bool(bool),
    /// Number (integers are converted to `f64`).
    Num(f64),
    /// Text: strings, enums (without dots), binaries and references (`#id`).
    Str(String),
    /// Pre-rendered JSON (lists, bounded values).
    Json(String),
}

impl Val {
    /// Convert a decoded STEP value (typed values are unwrapped).
    pub fn from_value(v: &Value) -> Val {
        match v {
            Value::Null | Value::Derived => Val::Null,
            Value::Int(i) => Val::Num(*i as f64),
            Value::Real(r) => Val::Num(*r),
            Value::Str(_) => Val::Str(v.as_str().unwrap_or_default().into_owned()),
            Value::Enum(_) => match v.as_bool() {
                Some(b) => Val::Bool(b),
                None => match v.as_enum() {
                    Some("UNKNOWN") | Some("U") => Val::Null,
                    e => Val::Str(e.unwrap_or_default().to_string()),
                },
            },
            Value::Binary(b) => Val::Str(String::from_utf8_lossy(b).into_owned()),
            Value::Ref(r) => Val::Str(format!("#{r}")),
            Value::List(_) => Val::Json(crate::meta::value_json(v)),
            Value::Typed(_, inner) => Val::from_value(inner),
        }
    }
    /// JSON rendering (`null` for nulls and non-finite numbers).
    pub fn to_json(&self) -> String {
        match self {
            Val::Null => "null".into(),
            Val::Bool(b) => b.to_string(),
            Val::Num(n) if n.is_finite() => format!("{n}"),
            Val::Num(_) => "null".into(),
            Val::Str(s) => json_str(s),
            Val::Json(j) => j.clone(),
        }
    }
    /// Plain text (CSV cells, grouping keys).
    pub fn to_text(&self) -> String {
        match self {
            Val::Null => String::new(),
            Val::Bool(b) => b.to_string(),
            Val::Num(n) => format!("{n}"),
            Val::Str(s) => s.clone(),
            Val::Json(j) => j.clone(),
        }
    }
    /// Numeric value: numbers, numeric strings, booleans as 1 / 0. Text
    /// such as `NaN` or `inf` is not a number.
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            Val::Str(s) => parse_num(s),
            Val::Bool(b) => Some(*b as u8 as f64),
            _ => None,
        }
    }
    /// Exact integer value: integral numbers, integer strings, booleans.
    fn as_int(&self) -> Option<i128> {
        match self {
            Val::Num(n) if n.fract() == 0.0 && n.abs() < 9.0e18 => Some(*n as i128),
            Val::Str(s) => s.trim().parse().ok(),
            Val::Bool(b) => Some(*b as i128),
            _ => None,
        }
    }
}

/// A finite number written as text (`NaN`, `inf`, `infinity` are text).
fn parse_num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Order of two field values compared as numbers: exactly when both are
/// integers, otherwise as reals that are equal within a few ULPs (so that
/// `0.1+0.2` written by an exporter still equals `0.3`).
fn num_cmp(v: &Val, rhs: &Rhs) -> Option<Option<std::cmp::Ordering>> {
    if let (Some(a), Some(b)) = (v.as_int(), rhs.int) {
        return Some(Some(a.cmp(&b)));
    }
    let (a, b) = (v.as_num()?, rhs.num?);
    if (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs()) {
        return Some(Some(std::cmp::Ordering::Equal));
    }
    Some(a.partial_cmp(&b))
}

/// One object as flat fields.
#[derive(Clone, Debug)]
pub struct Record {
    /// STEP id (`#id`) of the object.
    pub id: u64,
    /// Built-in fields (see [`FIELDS`]) as `(name, value)`.
    pub fields: Vec<(&'static str, Val)>,
    /// `(property set, property, value)`.
    pub props: Vec<(String, String, Val)>,
}

impl Record {
    /// Built-in field, or `Pset.Prop` (exact first, then case-insensitive:
    /// `Name` is `name`).
    pub fn get(&self, field: &str) -> Option<&Val> {
        if let Some((_, v)) = self.fields.iter().find(|f| f.0 == field).or_else(|| self.fields.iter().find(|f| f.0.eq_ignore_ascii_case(field))) {
            return Some(v);
        }
        let (ps, p) = field.split_once('.')?;
        self.props
            .iter()
            .find(|x| x.0 == ps && x.1 == p)
            .or_else(|| self.props.iter().find(|x| x.0.eq_ignore_ascii_case(ps) && x.1.eq_ignore_ascii_case(p)))
            .map(|x| &x.2)
    }

    /// Full JSON object (`props` nested by set), or only `select`ed fields.
    pub fn to_json(&self, select: Option<&[String]>) -> String {
        let mut s = String::with_capacity(256);
        s.push('{');
        let mut first = true;
        let mut put = |s: &mut String, k: &str, v: String| {
            if !std::mem::take(&mut first) {
                s.push(',');
            }
            s.push_str(&json_str(k));
            s.push(':');
            s.push_str(&v);
        };
        match select {
            Some(sel) => {
                for f in sel {
                    if f == "props" {
                        put(&mut s, "props", self.props_json());
                    } else {
                        put(&mut s, f, self.get(f).map(Val::to_json).unwrap_or_else(|| "null".into()));
                    }
                }
            }
            None => {
                for (k, v) in &self.fields {
                    if *v != Val::Null || matches!(*k, "id" | "type" | "guid" | "name") {
                        put(&mut s, k, v.to_json());
                    }
                }
                if !self.props.is_empty() {
                    put(&mut s, "props", self.props_json());
                }
            }
        }
        s.push('}');
        s
    }

    fn props_json(&self) -> String {
        let mut s = String::from("{");
        let mut i = 0;
        while i < self.props.len() {
            let set = &self.props[i].0;
            if i > 0 {
                s.push(',');
            }
            s.push_str(&json_str(set));
            s.push_str(":{");
            let mut j = i;
            while j < self.props.len() && &self.props[j].0 == set {
                if j > i {
                    s.push(',');
                }
                s.push_str(&json_str(&self.props[j].1));
                s.push(':');
                s.push_str(&self.props[j].2.to_json());
                j += 1;
            }
            s.push('}');
            i = j;
        }
        s.push('}');
        s
    }
}

// ------------------------------------------------------------------ filters

/// Comparison operator of a [`Filter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// `=`: equal (with `*` / `?` wildcards for text).
    Eq,
    /// `!=`: not equal.
    Ne,
    /// case-insensitive substring
    Contains,
    /// `>`: greater than.
    Gt,
    /// `>=`: greater than or equal.
    Ge,
    /// `<`: less than.
    Lt,
    /// `<=`: less than or equal.
    Le,
    /// `field?`: the field has a non-null value.
    Exists,
    /// `!field?`: the field is null or absent.
    Missing,
}

/// `field OP value`: `=`, `!=`, `~` (contains, case-insensitive), `>`, `>=`,
/// `<`, `<=`; `field?` (exists) and `!field?` (missing). Values compare as
/// numbers when both sides are numeric, otherwise as case-insensitive text;
/// `*` in a `=`/`!=` value is a wildcard.
#[derive(Clone, Debug)]
pub struct Filter {
    /// Built-in field or `Pset.Property`.
    pub field: String,
    /// Comparison operator.
    pub op: Op,
    /// Value to compare with (quotes stripped; empty for exists / missing).
    pub value: String,
    /// `value` pre-parsed by [`Filter::parse`].
    rhs: Rhs,
}

/// The right-hand side of a filter in the forms the comparisons need.
#[derive(Clone, Debug)]
struct Rhs {
    /// The value these forms were made from.
    src: String,
    /// Lower case, for text comparisons.
    lower: String,
    /// As an exact integer.
    int: Option<i128>,
    /// As a finite number.
    num: Option<f64>,
}

impl Rhs {
    fn new(value: &str) -> Rhs {
        Rhs { src: value.into(), lower: value.to_lowercase(), int: value.trim().parse().ok(), num: parse_num(value) }
    }
}

impl Filter {
    /// Parse `field OP value`, `field?` or `!field?`.
    pub fn parse(s: &str) -> Result<Filter> {
        let s = s.trim();
        // earliest operator position wins; longer operators first at a position
        const OPS: [(&str, Op); 7] = [("!=", Op::Ne), (">=", Op::Ge), ("<=", Op::Le), ("=", Op::Eq), ("~", Op::Contains), (">", Op::Gt), ("<", Op::Lt)];
        let mut best: Option<(usize, &str, Op)> = None;
        for (t, op) in OPS {
            if let Some(p) = s.find(t) {
                if best.is_none_or(|b| p < b.0) {
                    best = Some((p, t, op));
                }
            }
        }
        // `field?` / `!field?` only without an operator: in `name=W?` the
        // `?` is a single-character wildcard
        if best.is_none() {
            if let Some(f) = s.strip_suffix('?') {
                let (f, op) = match f.strip_prefix('!') {
                    Some(f) => (f, Op::Missing),
                    None => (f, Op::Exists),
                };
                if f.trim().is_empty() {
                    bail!("filter {s:?}: missing field name");
                }
                return Ok(Filter { field: f.trim().into(), op, value: String::new(), rhs: Rhs::new("") });
            }
        }
        let Some((p, t, op)) = best else { bail!("filter {s:?}: expected FIELD OP VALUE (=, !=, ~, >, >=, <, <=) or FIELD? / !FIELD?") };
        let field = s[..p].trim();
        if field.is_empty() {
            bail!("filter {s:?}: missing field name");
        }
        let v = s[p + t.len()..].trim();
        let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(v);
        Ok(Filter { field: field.into(), op, value: v.into(), rhs: Rhs::new(v) })
    }

    /// Whether a record passes this filter.
    pub fn matches(&self, r: &Record) -> bool {
        // `value` is a public field: re-parse it if it was changed after `parse`
        let fresh;
        let rhs = if self.rhs.src == self.value {
            &self.rhs
        } else {
            fresh = Rhs::new(&self.value);
            &fresh
        };
        let Some(v) = r.get(&self.field).filter(|v| **v != Val::Null) else {
            // null or absent: only "missing" and "not equal" hold
            return matches!(self.op, Op::Missing | Op::Ne);
        };
        let text = || v.to_text().to_lowercase();
        let eq = || match num_cmp(v, rhs) {
            Some(o) => o.is_some_and(|o| o.is_eq()),
            None => wildcard(&text(), &rhs.lower),
        };
        let ord = || match num_cmp(v, rhs) {
            Some(o) => o,
            None => Some(text().cmp(&rhs.lower)),
        };
        match self.op {
            Op::Exists => true,
            Op::Missing => false,
            Op::Contains => text().contains(&rhs.lower),
            Op::Eq => eq(),
            Op::Ne => !eq(),
            Op::Gt => ord().is_some_and(|o| o.is_gt()),
            Op::Ge => ord().is_some_and(|o| o.is_ge()),
            Op::Lt => ord().is_some_and(|o| o.is_lt()),
            Op::Le => ord().is_some_and(|o| o.is_le()),
        }
    }
}

/// Glob with `*` (any run) and `?` (one char).
pub fn wildcard(text: &str, pat: &str) -> bool {
    let (t, p): (Vec<char>, Vec<char>) = (text.chars().collect(), pat.chars().collect());
    let (mut ti, mut pi, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        // `*` first: a `*` in the text is a literal for `?` or itself, never a star
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

// ------------------------------------------------------------------- index

/// Which relationship indices a query needs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Need {
    /// The object's own attributes (guid, name, description, ...).
    pub attrs: bool,
    /// Property sets and quantities (`Pset.Property` fields).
    pub props: bool,
    /// Spatial containment and aggregation (`storey`, `container`).
    pub spatial: bool,
    /// Type objects (`type_name`).
    pub types: bool,
    /// Material associations (`material`).
    pub material: bool,
}

impl Need {
    /// Every index.
    pub fn all() -> Need {
        Need { attrs: true, props: true, spatial: true, types: true, material: true }
    }
    /// From the fields a query touches (`None` = full records).
    pub fn for_fields<'a>(fields: Option<impl IntoIterator<Item = &'a str>>) -> Need {
        let Some(fields) = fields else { return Need::all() };
        let mut n = Need::default();
        for f in fields {
            // built-in field names are case-insensitive, like [`Record::get`]
            match f.to_ascii_lowercase().as_str() {
                "storey" | "container" => n.spatial = true,
                "type_name" => n.types = true,
                "material" => n.material = true,
                "props" => n.props = true,
                f if f.contains('.') => n.props = true,
                "id" | "type" => {}
                _ => n.attrs = true,
            }
        }
        n
    }
}

/// Relationship indices over a model, built once per query.
pub struct Index<'m> {
    m: &'m Model,
    need: Need,
    psets: FxMap<u64, Vec<u64>>,
    parent: FxMap<u64, u64>,
    contained: FxMap<u64, u64>,
    types: FxMap<u64, u64>,
    material: FxMap<u64, u64>,
}

/// `(child, parent)` pairs of every relationship of type `rel.ty`.
fn rel_pairs(m: &Model, rel: RelSpec) -> Vec<(u64, u64)> {
    m.by_type(rel.ty)
        .collect::<Vec<_>>()
        .par_iter()
        .flat_map_iter(|e| {
            let a = e.args().unwrap_or_default();
            let t = a.get(rel.parent).and_then(|v| v.as_ref());
            let o = a.get(rel.children).map(|v| v.as_refs()).unwrap_or_default();
            o.into_iter().filter_map(move |o| Some((o, t?)))
        })
        .collect()
}

/// Maximum number of containment / decomposition steps walked up from an
/// object to find its storey.
const MAX_SPATIAL_DEPTH: usize = 64;

impl<'m> Index<'m> {
    /// Build the indices that `need` asks for.
    pub fn new(m: &'m Model, need: Need) -> Index<'m> {
        let mut ix = Index { m, need, psets: FxMap::default(), parent: FxMap::default(), contained: FxMap::default(), types: FxMap::default(), material: FxMap::default() };
        if need.props {
            ix.psets = crate::meta::pset_index(m);
        }
        if need.spatial {
            for rel in attr::SPATIAL_RELS {
                let map = if rel.ty == attr::CONTAINED.ty { &mut ix.contained } else { &mut ix.parent };
                map.extend(rel_pairs(m, rel));
            }
        }
        if need.types {
            ix.types.extend(rel_pairs(m, attr::DEFINES_BY_TYPE));
        }
        if need.material {
            ix.material.extend(rel_pairs(m, attr::ASSOCIATES_MATERIAL));
        }
        ix
    }

    fn name_of(&self, id: u64) -> Option<String> {
        self.m.args(id).ok()?.get(attr::NAME)?.as_str().map(|s| s.into_owned())
    }

    /// Nearest spatial container and the storey above it.
    fn spatial(&self, id: u64) -> (Option<u64>, Option<u64>) {
        let mut cur = id;
        let mut container = None;
        for _ in 0..MAX_SPATIAL_DEPTH {
            let next = self.contained.get(&cur).or_else(|| self.parent.get(&cur)).copied();
            let Some(n) = next else { break };
            if container.is_none() && self.contained.contains_key(&cur) {
                container = Some(n);
            }
            if self.m.type_of(n) == Some("IFCBUILDINGSTOREY") {
                return (container.or(Some(n)), Some(n));
            }
            cur = n;
        }
        (container, None)
    }

    /// Record for one object (no check that it *is* an object).
    pub fn record(&self, e: &Entity) -> Record {
        // skip decoding when only id / type and relationships are needed
        let a = if self.need.attrs { e.args().unwrap_or_default() } else { Vec::new() };
        let st = |i: usize| a.get(i).and_then(|v| v.as_str()).map(|s| Val::Str(s.into_owned())).unwrap_or(Val::Null);
        let id = e.id();
        let mut fields: Vec<(&'static str, Val)> = Vec::with_capacity(FIELDS.len());
        fields.push(("id", Val::Num(id as f64)));
        fields.push(("type", Val::Str(e.type_name().to_string())));
        fields.push(("guid", st(attr::GLOBAL_ID)));
        fields.push(("name", st(attr::NAME)));
        fields.push(("description", st(attr::DESCRIPTION)));
        fields.push(("object_type", st(attr::OBJECT_TYPE)));
        // Tag: decided by the entity type. IfcElement attribute 7 (after
        // ObjectPlacement / Representation) and IfcTypeProduct attribute 7
        // (after HasPropertySets / RepresentationMaps); spatial elements have
        // LongName there instead, IfcProxy has Tag at 8, processes, controls,
        // resources, actors, groups and process / resource types have none.
        let tag = match e.type_name() {
            t if is_spatial(t) || is_non_product(t) => Val::Null,
            "IFCPROXY" => st(attr::PROXY_TAG),
            t if is_type_object(t) => if is_type_product(t) { st(attr::TAG) } else { Val::Null },
            // other products: attribute 5 must look like an ObjectPlacement
            _ if matches!(a.get(attr::OBJECT_PLACEMENT), Some(Value::Ref(_)) | Some(Value::Null)) => st(attr::TAG),
            _ => Val::Null,
        };
        fields.push(("tag", tag));
        if self.need.spatial {
            let (c, s) = self.spatial(id);
            fields.push(("storey", s.and_then(|s| self.name_of(s)).map(Val::Str).unwrap_or(Val::Null)));
            fields.push(("container", c.and_then(|c| self.name_of(c)).map(Val::Str).unwrap_or(Val::Null)));
        }
        if self.need.types {
            fields.push(("type_name", self.types.get(&id).and_then(|&t| self.name_of(t)).map(Val::Str).unwrap_or(Val::Null)));
        }
        if self.need.material {
            let names = self.material.get(&id).map(|&mt| crate::common::material_names(self.m, mt)).unwrap_or_default();
            fields.push(("material", if names.is_empty() { Val::Null } else { Val::Str(names.join(" / ")) }));
        }
        let mut props = Vec::new();
        if self.need.props {
            // a type object's own sets are its HasPropertySets (they are not
            // attached by IfcRelDefinesByProperties)
            let own;
            let ids = match self.psets.get(&id) {
                Some(v) => v.as_slice(),
                None if is_type_object(e.type_name()) => {
                    own = a.get(attr::TYPE_PSETS).map(|v| v.as_refs()).or_else(|| e.args().ok().and_then(|x| x.get(attr::TYPE_PSETS).map(|v| v.as_refs()))).unwrap_or_default();
                    own.as_slice()
                }
                None => &[],
            };
            let sets = crate::pset::merged(self.m, ids, prop_val);
            for (set, ps) in sets {
                props.extend(ps.into_iter().map(|(k, v)| (set.clone(), k, v)));
            }
        }
        Record { id, fields, props }
    }
}

/// Subtypes of IfcSpatialElement (IFC2X3 to IFC4X3): their attribute 7 is
/// LongName, not Tag.
fn is_spatial(upper: &str) -> bool {
    matches!(
        upper,
        "IFCSITE"
            | "IFCBUILDING"
            | "IFCBUILDINGSTOREY"
            | "IFCSPACE"
            | "IFCSPATIALZONE"
            | "IFCEXTERNALSPATIALELEMENT"
            | "IFCSPATIALELEMENT"
            | "IFCSPATIALSTRUCTUREELEMENT"
            | "IFCFACILITY"
            | "IFCFACILITYPART"
            | "IFCFACILITYPARTCOMMON"
            | "IFCBRIDGE"
            | "IFCBRIDGEPART"
            | "IFCROAD"
            | "IFCROADPART"
            | "IFCRAILWAY"
            | "IFCRAILWAYPART"
            | "IFCTUNNEL"
            | "IFCTUNNELPART"
            | "IFCMARINEFACILITY"
            | "IFCMARINEPART"
    )
}

/// Type objects (IfcTypeObject and its subtypes): `*TYPE` entities and the
/// IFC2X3 door and window styles.
fn is_type_object(upper: &str) -> bool {
    matches!(upper, "IFCDOORSTYLE" | "IFCWINDOWSTYLE" | "IFCTYPEOBJECT") || (upper.starts_with("IFC") && upper.ends_with("TYPE"))
}

/// Subtypes of IfcTypeProduct (IFC2X3 to IFC4X3), whose attribute 7 is Tag:
/// every `*TYPE` entity but IfcTypeObject itself and the process and
/// resource types (IFC4: Identification, LongDescription at 6 and 7), plus
/// the IFC2X3 door and window styles.
fn is_type_product(upper: &str) -> bool {
    match upper {
        "IFCDOORSTYLE" | "IFCWINDOWSTYLE" => true,
        "IFCTYPEOBJECT" | "IFCTYPEPROCESS" | "IFCTYPERESOURCE" => false,
        t if t.ends_with("RESOURCETYPE") => false,
        "IFCTASKTYPE" | "IFCPROCEDURETYPE" | "IFCEVENTTYPE" => false,
        t => t.starts_with("IFC") && t.ends_with("TYPE"),
    }
}

/// IfcObject subtypes that are not products (IFC2X3 to IFC4X3): processes,
/// controls, resources, actors and groups, and the contexts. They have no
/// Tag, and their attribute 5 (Identification, ...) may be `$` like an unset
/// ObjectPlacement.
fn is_non_product(upper: &str) -> bool {
    matches!(
        upper,
        // IfcProcess
        "IFCPROCESS"
            | "IFCTASK"
            | "IFCPROCEDURE"
            | "IFCEVENT"
            | "IFCMOVE"
            | "IFCORDERACTION"
            // IfcControl
            | "IFCCONTROL"
            | "IFCACTIONREQUEST"
            | "IFCCONDITIONCRITERION"
            | "IFCCOSTITEM"
            | "IFCCOSTSCHEDULE"
            | "IFCEQUIPMENTSTANDARD"
            | "IFCFURNITURESTANDARD"
            | "IFCPERFORMANCEHISTORY"
            | "IFCPERMIT"
            | "IFCPROJECTORDER"
            | "IFCPROJECTORDERRECORD"
            | "IFCSCHEDULETIMECONTROL"
            | "IFCSERVICELIFE"
            | "IFCSPACEPROGRAM"
            | "IFCTIMESERIESSCHEDULE"
            | "IFCWORKCALENDAR"
            | "IFCWORKCONTROL"
            | "IFCWORKPLAN"
            | "IFCWORKSCHEDULE"
            // IfcResource
            | "IFCRESOURCE"
            | "IFCCONSTRUCTIONRESOURCE"
            | "IFCCREWRESOURCE"
            | "IFCLABORRESOURCE"
            | "IFCSUBCONTRACTRESOURCE"
            | "IFCCONSTRUCTIONEQUIPMENTRESOURCE"
            | "IFCCONSTRUCTIONMATERIALRESOURCE"
            | "IFCCONSTRUCTIONPRODUCTRESOURCE"
            // IfcActor
            | "IFCACTOR"
            | "IFCOCCUPANT"
            // IfcGroup
            | "IFCGROUP"
            | "IFCSYSTEM"
            | "IFCZONE"
            | "IFCBUILDINGSYSTEM"
            | "IFCBUILTSYSTEM"
            | "IFCDISTRIBUTIONSYSTEM"
            | "IFCDISTRIBUTIONCIRCUIT"
            | "IFCELECTRICALCIRCUIT"
            | "IFCSTRUCTURALANALYSISMODEL"
            | "IFCSTRUCTURALLOADGROUP"
            | "IFCSTRUCTURALLOADCASE"
            | "IFCSTRUCTURALRESULTGROUP"
            | "IFCINVENTORY"
            | "IFCASSET"
            | "IFCCONDITION"
            // IfcContext
            | "IFCPROJECT"
            | "IFCPROJECTLIBRARY"
    )
}

/// A property value as a field value (see [`crate::pset`] for the rules).
fn prop_val(v: PropValue<'_>) -> Val {
    match v {
        PropValue::One(v) => Val::from_value(&v),
        PropValue::Bounded { upper, lower } => Val::Json(format!(
            r#"{{"upper":{},"lower":{}}}"#,
            upper.map(|v| Val::from_value(&v).to_json()).unwrap_or("null".into()),
            lower.map(|v| Val::from_value(&v).to_json()).unwrap_or("null".into())
        )),
    }
}

// ------------------------------------------------------------------- query

/// Entity types whose instances are objects: rooted (GlobalId first) and not
/// relationships or property definitions.
pub fn object_types(m: &Model) -> Vec<String> {
    const NOT_OBJECTS: &[&str] = &["IFCPROPERTYSET", "IFCELEMENTQUANTITY", "IFCPROPERTYSETTEMPLATE", "IFCPROPERTYTEMPLATE", "IFCSIMPLEPROPERTYTEMPLATE", "IFCCOMPLEXPROPERTYTEMPLATE"];
    m.type_counts()
        .into_iter()
        .filter(|(t, _)| !t.starts_with("IFCREL") && !NOT_OBJECTS.contains(t) && !t.starts_with("IFCPRE") && !t.ends_with("PROPERTIES"))
        .filter(|(t, _)| {
            m.by_type(t).next().and_then(|e| e.args().ok()).and_then(|a| a.get(attr::GLOBAL_ID).and_then(|v| v.as_str()).map(|s| s.len() == attr::GLOBAL_ID_LEN)).unwrap_or(false)
        })
        .map(|(t, _)| t.to_string())
        .collect()
}

/// A query over objects.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// Type globs, case-insensitive (`IfcWall*`); empty = all object types.
    pub types: Vec<String>,
    /// Filters that every record must pass.
    pub filters: Vec<Filter>,
    /// Output fields (`None` = full records).
    pub select: Option<Vec<String>>,
    /// Maximum number of records (`None` = no limit).
    pub limit: Option<usize>,
}

impl Query {
    /// Fields that records must carry for filters and output.
    pub fn need(&self) -> Need {
        match &self.select {
            None => Need::all(),
            Some(sel) => Need::for_fields(Some(sel.iter().map(String::as_str).chain(self.filters.iter().map(|f| f.field.as_str())))),
        }
    }

    /// Matching type names in the model.
    pub fn resolve_types(&self, m: &Model) -> Vec<String> {
        if self.types.is_empty() {
            return object_types(m);
        }
        let pats: Vec<String> = self.types.iter().map(|t| t.to_ascii_uppercase()).collect();
        let all: Vec<&str> = m.type_counts().into_iter().map(|x| x.0).collect();
        let mut out: Vec<String> = all.into_iter().filter(|t| pats.iter().any(|p| wildcard(t, p))).map(str::to_string).collect();
        out.sort();
        out
    }

    /// Number of matches; answered from the index alone when there are no
    /// filters.
    pub fn count(&self, m: &Model) -> Result<usize> {
        if self.filters.is_empty() {
            let n: usize = self.resolve_types(m).iter().map(|t| m.count_of(t)).sum();
            return Ok(self.limit.map_or(n, |l| n.min(l)));
        }
        let mut q = self.clone();
        q.select = Some(vec!["id".into()]);
        q.run(m, |_| true)
    }

    /// How complete the spatial data behind this query is, when a filter
    /// reads `storey` or `container` (`None` otherwise): the spaces and
    /// elements that pass the types and every other filter, and how many of those have no
    /// value for a spatial field the filters read (they can never match a
    /// storey or container filter, so a count leaves them out silently).
    pub fn spatial_coverage(&self, m: &Model) -> Result<Option<SpatialCoverage>> {
        let mut fields: Vec<String> = Vec::new();
        for f in &self.filters {
            let l = f.field.to_ascii_lowercase();
            if is_spatial_field(&l) && !fields.contains(&l) {
                fields.push(l);
            }
        }
        if fields.is_empty() {
            return Ok(None);
        }
        let mut q = self.clone();
        q.filters.retain(|f| !is_spatial_field(&f.field.to_ascii_lowercase()));
        q.coverage(m, fields).map(Some)
    }

    /// The spaces and elements this query matches (all its filters apply),
    /// and how many of them have no value for one of `fields` (`storey`,
    /// `container`; lower case). The limit is ignored.
    pub fn coverage(&self, m: &Model, fields: Vec<String>) -> Result<SpatialCoverage> {
        let mut q = self.clone();
        q.select = Some(fields.clone());
        q.limit = None;
        let (mut candidates, mut unassigned) = (0, 0);
        let mut ids = Vec::new();
        q.run(m, |r| {
            if !r.get("type").is_some_and(|t| is_located(&t.to_text())) {
                return true;
            }
            candidates += 1;
            ids.push(r.id);
            if fields.iter().any(|f| matches!(r.get(f), None | Some(Val::Null))) {
                unassigned += 1;
            }
            true
        })?;
        let storey = fields.iter().any(|f| f == "storey");
        let duplicate_storeys = if storey { duplicate_storey_names(m) } else { Vec::new() };
        let host_storeys = if storey { host_storeys(m, &ids) } else { Vec::new() };
        Ok(SpatialCoverage { fields, candidates, unassigned, duplicate_storeys, host_storeys })
    }

    /// Stream matching records in id order to `sink` (return `false` to
    /// stop). Records are built in parallel batches. Returns the number of
    /// records passed to `sink`.
    pub fn run(&self, m: &Model, mut sink: impl FnMut(&Record) -> bool) -> Result<usize> {
        let ix = Index::new(m, self.need());
        let mut ids: Vec<u64> = self.resolve_types(m).iter().flat_map(|t| m.by_type(t).map(|e| e.id())).collect();
        ids.par_sort_unstable();
        const BATCH: usize = 1 << 16;
        let mut n = 0;
        for chunk in ids.chunks(BATCH) {
            let recs: Vec<Record> = chunk
                .par_iter()
                .filter_map(|&id| {
                    let e = m.get(id)?;
                    let r = ix.record(&e);
                    self.filters.iter().all(|f| f.matches(&r)).then_some(r)
                })
                .collect();
            for r in &recs {
                if self.limit.is_some_and(|l| n >= l) {
                    return Ok(n);
                }
                n += 1;
                if !sink(r) {
                    return Ok(n);
                }
            }
        }
        Ok(n)
    }
}

/// The spatial fields of a record (lower case).
fn is_spatial_field(lower: &str) -> bool {
    matches!(lower, "storey" | "container")
}

/// Objects the spatial structure is expected to hold (upper-case type):
/// spaces and elements. Not the project, sites, buildings, storeys and the
/// like (they *are* the structure), type objects, processes, groups and other
/// non-products, nor openings, which IFC attaches to their element with
/// `IfcRelVoidsElement` instead of containing them.
fn is_located(upper: &str) -> bool {
    upper == "IFCSPACE"
        || !(is_spatial(upper) || is_type_object(upper) || is_non_product(upper) || matches!(upper, "IFCOPENINGELEMENT" | "IFCOPENINGSTANDARDCASE" | "IFCVOIDINGFEATURE"))
}

/// See [`Query::spatial_coverage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpatialCoverage {
    /// The spatial fields the filters read (`storey`, `container`).
    pub fields: Vec<String>,
    /// Objects passing the types and the non-spatial filters that the
    /// spatial structure is expected to hold: spaces and elements (not the
    /// structure itself, type objects, groups, processes or openings).
    pub candidates: usize,
    /// Those of `candidates` with no value for one of `fields`: no
    /// containment / decomposition path to a (named) storey or container.
    pub unassigned: usize,
    /// Storey names shared by several `IfcBuildingStorey`s (compared as the
    /// filters compare them, ignoring case), with how many share each; a
    /// `storey=` filter matches all of them together. `""` counts the unnamed
    /// storeys (see [`duplicate_storey_names`]).
    pub duplicate_storeys: Vec<(String, usize)>,
    /// Candidates that fill an opening (doors, windows, ...) and are not on
    /// the storey of the element the opening is in: on another storey, or
    /// on none while their host is on one (see [`host_storeys`]). Only
    /// when the filters read `storey`.
    pub host_storeys: Vec<HostStorey>,
}

/// An element that fills an opening (`IfcRelFillsElement`) in a host
/// (`IfcRelVoidsElement`) on another storey than its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostStorey {
    /// The filling element (door, window, ...).
    pub id: u64,
    /// Its name.
    pub name: Option<String>,
    /// Its storey's name (`None`: on no storey; `""`: an unnamed one).
    pub storey: Option<String>,
    /// The element the opening is in (wall, slab, ...).
    pub host: u64,
    /// The host's name.
    pub host_name: Option<String>,
    /// The host's storey's name (`""`: unnamed).
    pub host_storey: String,
}

/// `child -> parent` of a relationship whose two sides are single
/// references at attributes 4 (parent) and 5 (child).
fn one_to_one(m: &Model, ty: &str) -> FxMap<u64, u64> {
    m.by_type(ty)
        .filter_map(|e| {
            let a = e.args().ok()?;
            Some((a.get(5)?.as_ref()?, a.get(4)?.as_ref()?))
        })
        .collect()
}

/// Of `ids`, the elements that fill an opening in a host that is on a
/// storey, while they are on another storey or on none. Storeys are
/// compared as objects, so two storeys sharing a name still differ. In id
/// order.
pub fn host_storeys(m: &Model, ids: &[u64]) -> Vec<HostStorey> {
    // IfcRelFillsElement: RelatingOpeningElement (4), RelatedBuildingElement (5);
    // IfcRelVoidsElement: RelatingBuildingElement (4), RelatedOpeningElement (5)
    let fills = one_to_one(m, "IFCRELFILLSELEMENT");
    if fills.is_empty() {
        return Vec::new();
    }
    let voids = one_to_one(m, "IFCRELVOIDSELEMENT");
    let ix = Index::new(m, Need { spatial: true, ..Need::default() });
    let mut out: Vec<HostStorey> = ids
        .par_iter()
        .filter_map(|&id| {
            let host = *voids.get(fills.get(&id)?)?;
            let host_storey = ix.spatial(host).1?;
            let storey = ix.spatial(id).1;
            (storey != Some(host_storey)).then(|| HostStorey {
                id,
                name: ix.name_of(id),
                storey: storey.map(|s| ix.name_of(s).unwrap_or_default()),
                host,
                host_name: ix.name_of(host),
                host_storey: ix.name_of(host_storey).unwrap_or_default(),
            })
        })
        .collect();
    out.sort_by_key(|h| h.id);
    out
}

/// Names (ignoring case) that more than one `IfcBuildingStorey` carries,
/// with how many, and `""` with the number of unnamed storeys (even one:
/// elements on it have no storey value). Sorted by name.
pub fn duplicate_storey_names(m: &Model) -> Vec<(String, usize)> {
    let mut by: FxMap<String, (String, usize)> = FxMap::default();
    for e in m.by_type("IFCBUILDINGSTOREY") {
        let name = e.args().ok().and_then(|a| a.get(attr::NAME).and_then(|v| v.as_str()).map(|s| s.into_owned())).unwrap_or_default();
        by.entry(name.to_lowercase()).or_insert_with(|| (name, 0)).1 += 1;
    }
    let mut out: Vec<(String, usize)> = by.into_values().filter(|x| x.1 > 1 || x.0.is_empty()).collect();
    out.sort();
    out
}

/// A group: key values, record count, sums.
pub type GroupRow = (Vec<String>, usize, Vec<f64>);

/// Sort group rows by descending count, then by key.
fn sort_groups(rows: &mut [GroupRow]) {
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

/// Group matching records by `keys`, counting them and summing the `sums` fields. Rows are sorted by descending count.
pub fn group(m: &Model, q: &Query, keys: &[String], sums: &[String]) -> Result<Vec<GroupRow>> {
    if q.filters.is_empty() && sums.is_empty() && q.limit.is_none() && keys.iter().all(|k| k == "type") && !keys.is_empty() {
        // straight from the index
        let mut rows: Vec<GroupRow> = q.resolve_types(m).into_iter().map(|t| (vec![t.clone(); keys.len()], m.count_of(&t), vec![])).filter(|r| r.1 > 0).collect();
        sort_groups(&mut rows);
        return Ok(rows);
    }
    let mut q = q.clone();
    let mut sel: Vec<String> = keys.to_vec();
    sel.extend(sums.iter().cloned());
    q.select = Some(sel);
    let mut g: FxMap<Vec<String>, (usize, Vec<f64>)> = FxMap::default();
    q.run(m, |r| {
        let k: Vec<String> = keys.iter().map(|f| r.get(f).map(Val::to_text).unwrap_or_default()).collect();
        let e = g.entry(k).or_insert_with(|| (0, vec![0.0; sums.len()]));
        e.0 += 1;
        for (i, s) in sums.iter().enumerate() {
            e.1[i] += r.get(s).and_then(Val::as_num).unwrap_or(0.0);
        }
        true
    })?;
    let mut rows: Vec<GroupRow> = g.into_iter().map(|(k, (c, s))| (k, c, s)).collect();
    sort_groups(&mut rows);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        let data = r#"
#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);
#2=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'Level 1',$,$,$,$,$,.ELEMENT.,0.);
#3=IFCBUILDINGSTOREY('2aS3BCk291UvhgP2a6eflL',$,'Level 2',$,$,$,$,$,.ELEMENT.,3000.);
#4=IFCRELAGGREGATES('3aS3BCk291UvhgP2a6eflL',$,$,$,#1,(#2,#3));
#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,'T-10',.STANDARD.);
#11=IFCWALL('5aS3BCk291UvhgP2a6eflL',$,'W2',$,$,$,$,$,$);
#12=IFCDOOR('6aS3BCk291UvhgP2a6eflL',$,'D1',$,$,$,$,$,2100.,900.,$,$,$);
#13=IFCRELCONTAINEDINSPATIALSTRUCTURE('7aS3BCk291UvhgP2a6eflL',$,$,$,(#10,#12),#2);
#14=IFCRELCONTAINEDINSPATIALSTRUCTURE('8aS3BCk291UvhgP2a6eflL',$,$,$,(#11),#3);
#20=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);
#21=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('EI30'),$);
#22=IFCPROPERTYSET('9aS3BCk291UvhgP2a6eflL',$,'Pset_WallCommon',$,(#20,#21));
#23=IFCRELDEFINESBYPROPERTIES('AaS3BCk291UvhgP2a6eflL',$,$,$,(#10),#22);
#24=IFCQUANTITYLENGTH('Width',$,$,200.,$);
#25=IFCQUANTITYVOLUME('NetVolume',$,$,2.5,$);
#26=IFCELEMENTQUANTITY('BaS3BCk291UvhgP2a6eflL',$,'Qto_WallBaseQuantities',$,$,(#24,#25));
#27=IFCRELDEFINESBYPROPERTIES('CaS3BCk291UvhgP2a6eflL',$,$,$,(#10,#11),#26);
#30=IFCWALLTYPE('DaS3BCk291UvhgP2a6eflL',$,'Basic 200',$,$,$,$,$,$,.STANDARD.);
#31=IFCRELDEFINESBYTYPE('EaS3BCk291UvhgP2a6eflL',$,$,$,(#10,#11),#30);
#40=IFCMATERIAL('Concrete',$,$);
#41=IFCMATERIAL('Plaster',$,$);
#42=IFCMATERIALLAYER(#40,180.,$,$,$,$,$);
#43=IFCMATERIALLAYER(#41,20.,$,$,$,$,$);
#44=IFCMATERIALLAYERSET((#42,#43),'Wall 200',$);
#45=IFCRELASSOCIATESMATERIAL('FaS3BCk291UvhgP2a6eflL',$,$,$,(#10),#44);
"#;
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        Model::from_bytes(f.into_bytes()).unwrap()
    }

    fn ids(m: &Model, q: &Query) -> Vec<u64> {
        let mut v = vec![];
        q.run(m, |r| {
            v.push(r.id);
            true
        })
        .unwrap();
        v
    }

    #[test]
    fn records_carry_spatial_type_material_and_props() {
        let m = model();
        let ix = Index::new(&m, Need::all());
        let r = ix.record(&m.get(10).unwrap());
        assert_eq!(r.get("name"), Some(&Val::Str("W1".into())));
        assert_eq!(r.get("tag"), Some(&Val::Str("T-10".into())));
        assert_eq!(r.get("storey"), Some(&Val::Str("Level 1".into())));
        assert_eq!(r.get("container"), Some(&Val::Str("Level 1".into())));
        assert_eq!(r.get("type_name"), Some(&Val::Str("Basic 200".into())));
        assert_eq!(r.get("material"), Some(&Val::Str("Concrete / Plaster".into())));
        assert_eq!(r.get("Pset_WallCommon.IsExternal"), Some(&Val::Bool(true)));
        assert_eq!(r.get("pset_wallcommon.firerating"), Some(&Val::Str("EI30".into())));
        assert_eq!(r.get("Qto_WallBaseQuantities.NetVolume"), Some(&Val::Num(2.5)));
        let j = r.to_json(None);
        assert!(j.contains(r#""props":{"Pset_WallCommon":{"IsExternal":true,"FireRating":"EI30"},"Qto_WallBaseQuantities":{"Width":200,"NetVolume":2.5}}"#), "{j}");
        let j = r.to_json(Some(&["id".into(), "storey".into(), "Pset_WallCommon.FireRating".into(), "nope".into()]));
        assert_eq!(j, r#"{"id":10,"storey":"Level 1","Pset_WallCommon.FireRating":"EI30","nope":null}"#);
    }

    #[test]
    fn filters() {
        let m = model();
        let q = |types: &[&str], w: &[&str]| Query { types: types.iter().map(|s| s.to_string()).collect(), filters: w.iter().map(|f| Filter::parse(f).unwrap()).collect(), ..Query::default() };
        assert_eq!(ids(&m, &q(&["IfcWall"], &[])), vec![10, 11]);
        assert_eq!(ids(&m, &q(&["ifcw*"], &[])), vec![10, 11, 30]);
        assert_eq!(ids(&m, &q(&[], &["storey=level 2"])), vec![11]);
        assert_eq!(ids(&m, &q(&[], &["Pset_WallCommon.IsExternal=true"])), vec![10]);
        assert_eq!(ids(&m, &q(&[], &["Qto_WallBaseQuantities.NetVolume>=2"])), vec![10, 11]); // the quantity set is shared
        assert_eq!(ids(&m, &q(&[], &["Qto_WallBaseQuantities.NetVolume<2"])), Vec::<u64>::new());
        assert_eq!(ids(&m, &q(&["IfcWall"], &["Pset_WallCommon.FireRating?"])), vec![10]);
        assert_eq!(ids(&m, &q(&["IfcWall"], &["!Pset_WallCommon.FireRating?"])), vec![11]);
        assert_eq!(ids(&m, &q(&[], &["name~w"])), vec![10, 11]);
        assert_eq!(ids(&m, &q(&[], &["name=w*", "storey!=Level 2"])), vec![10]);
        assert_eq!(ids(&m, &q(&[], &["material~plaster"])), vec![10]);
        // objects only: no relationships, property sets or materials
        let all = ids(&m, &q(&[], &[]));
        assert_eq!(all, vec![1, 2, 3, 10, 11, 12, 30]);
        assert!(Filter::parse("nonsense").is_err());
        let lim = Query { limit: Some(2), ..q(&[], &[]) };
        assert_eq!(ids(&m, &lim), vec![1, 2]);
    }

    #[test]
    fn grouping() {
        let m = model();
        let q = Query { types: vec!["IfcWall".into(), "IfcDoor".into()], ..Query::default() };
        let rows = group(&m, &q, &["storey".into(), "type".into()], &["Qto_WallBaseQuantities.NetVolume".into()]).unwrap();
        assert_eq!(rows[0], (vec!["Level 1".into(), "IFCDOOR".into()], 1, vec![0.0]));
        assert!(rows.contains(&(vec!["Level 1".into(), "IFCWALL".into()], 1, vec![2.5])));
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn fast_paths_match_full_scans() {
        let m = model();
        let q = Query { types: vec!["IfcW*".into()], ..Query::default() };
        let mut slow = 0;
        q.run(&m, |_| {
            slow += 1;
            true
        })
        .unwrap();
        assert_eq!(q.count(&m).unwrap(), slow);
        let filtered = Query { filters: vec![Filter::parse("name=W1").unwrap()], ..q.clone() };
        assert_eq!(filtered.count(&m).unwrap(), 1);
        let fast = group(&m, &Query::default(), &["type".into()], &[]).unwrap();
        let full = group(&m, &Query::default(), &["type".into()], &["id".into()]).unwrap();
        assert_eq!(fast.iter().map(|r| (r.0.clone(), r.1)).collect::<Vec<_>>(), full.iter().map(|r| (r.0.clone(), r.1)).collect::<Vec<_>>());
        // id/type-only records skip attribute decoding
        let ix = Index::new(&m, Need::for_fields(Some(["id", "type"])));
        assert_eq!(ix.record(&m.get(10).unwrap()).get("name"), Some(&Val::Null));
    }

    #[test]
    fn filter_value_changed_after_parse_is_used() {
        let m = model();
        let r = Index::new(&m, Need::all()).record(&m.get(10).unwrap());
        let mut f = Filter::parse("name=W2").unwrap();
        assert!(!f.matches(&r));
        f.value = "w1".into();
        assert!(f.matches(&r));
        f.op = Op::Le;
        assert!(f.matches(&r));
        f.op = Op::Lt;
        assert!(!f.matches(&r));
    }

    #[test]
    fn type_objects_carry_their_own_property_sets() {
        let data = "#1=IFCPROPERTYSINGLEVALUE('Type Mark',$,IFCLABEL('W-200'),$);\n#2=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'Identity Data',$,(#1));\n\
#3=IFCWALLTYPE('1aS3BCk291UvhgP2a6eflL',$,'Basic 200',$,$,(#2),$,$,$,.STANDARD.);\n#4=IFCWALLTYPE('2aS3BCk291UvhgP2a6eflL',$,'Bare',$,$,$,$,$,$,.STANDARD.);\n\
#5=IFCWALL('3aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);\n#6=IFCRELDEFINESBYTYPE('4aS3BCk291UvhgP2a6eflL',$,$,$,(#5),#3);\n";
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        let m = Model::from_bytes(f.into_bytes()).unwrap();
        // with attributes decoded and without (props only)
        for need in [Need::all(), Need { props: true, ..Need::default() }] {
            let ix = Index::new(&m, need);
            assert_eq!(ix.record(&m.get(3).unwrap()).get("Identity Data.Type Mark"), Some(&Val::Str("W-200".into())));
            assert_eq!(ix.record(&m.get(5).unwrap()).get("Identity Data.Type Mark"), Some(&Val::Str("W-200".into())), "inherited by the occurrence");
            assert!(ix.record(&m.get(4).unwrap()).props.is_empty());
        }
    }

    #[test]
    fn globs() {
        assert!(wildcard("ifcwallstandardcase", "ifcwall*"));
        assert!(wildcard("abc", "a?c"));
        assert!(!wildcard("abc", "a?d"));
        assert!(wildcard("", "*"));
    }
}
