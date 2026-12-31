//! Several files in one: the first with all objects of the others.
//!
//! The first file is copied byte for byte. The entities of the others follow it with new ids,
//! in the units of the first, moved to its place on the map. There is one project, one context of
//! each kind, and one of each site, building and storey that the files share.

use crate::attr::{ASSIGNED_UNITS, CONTEXT_IDENTIFIER, CONTEXT_TYPE, PROJECT_UNITS, REL_OBJECTS, REL_RELATED, REL_RELATING, ROOT_NAME, UNIT_TYPE};
use crate::{bail, raw, unreadable, Editor, Error, Result};
use ifcnext::geom::Kernel;
use ifcnext::georef::MapPosition;
use ifcnext::math::{v3, Transform, V3};
use ifcnext::units::{measure_unit_type, own_unit, si_scale, SiScale};
use ifcnext::{FxMap, Model, Value};
use ifcnext_write::schema::tables::{self, Kind, Tables};
use ifcnext_write::{atomic, guid, step};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

/// How [`merge`] puts files together.
#[derive(Clone, Copy, Debug)]
pub struct MergeOptions {
    /// Sites, buildings and storeys of the same name in the same place are one (default). Without
    /// it, each file keeps its own.
    pub join: bool,
    /// Move the files to their places on the map, when all have one in the same coordinate reference
    /// system (default). Without it, coordinates stay as they are.
    pub map: bool,
    /// Replace an existing output file.
    pub overwrite: bool,
}

impl Default for MergeOptions {
    fn default() -> Self {
        MergeOptions { join: true, map: true, overwrite: false }
    }
}

/// What [`merge`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merged {
    /// The file written.
    pub path: PathBuf,
    /// Its size.
    pub bytes: u64,
    /// Its number of entities.
    pub entities: u64,
    /// The files put together, in order.
    pub models: Vec<MergedModel>,
    /// What to look at.
    pub warnings: Vec<String>,
}

/// One file of a [`Merged`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MergedModel {
    /// Where it was read.
    pub path: PathBuf,
    /// How many entities of the output come from it.
    pub entities: u64,
    /// Its sites, buildings and storeys that an earlier file has: class and name.
    pub joined: Vec<(String, String)>,
    /// Objects that got a new GlobalId, because an earlier file uses theirs.
    pub new_guids: u64,
    /// Whether its lengths were converted.
    pub converted: bool,
    /// Whether it was moved to its place on the map.
    pub moved: bool,
}

/// IfcProject.RepresentationContexts
const PROJECT_CONTEXTS: usize = 7;
/// IfcProduct.Representation
const REPRESENTATION: usize = 6;
/// IfcGeometricRepresentationContext.WorldCoordinateSystem
const WORLD: usize = 4;
/// IfcGeometricRepresentationSubContext: ParentContext, TargetView.
const PARENT_CONTEXT: usize = 6;
const TARGET_VIEW: usize = 8;
/// IfcGeometricRepresentationContext.Precision, which all contexts of a file share.
const PRECISION: usize = 3;
/// IfcApplication.ApplicationIdentifier
const APPLICATION_IDENTIFIER: usize = 3;
// IfcPropertyEnumeration
const ENUMERATION_NAME: usize = 0;
const ENUMERATION_VALUES: usize = 1;
const ENUMERATION_UNIT: usize = 2;
/// IfcBuildingStorey.Elevation
const ELEVATION: usize = 9;
/// Storeys whose elevations differ by less, in metres, are at the same height.
const SAME_ELEVATION: f64 = 0.001;
/// Statements written at a time.
const CHUNK: usize = 1 << 12;

/// The places that files share.
const PLACES: &[&str] = &["IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY", "IFCFACILITY", "IFCFACILITYPART"];
/// What an earlier file already says about a joined place, so a later one does not say it again.
const SAID_ONCE: &[&str] = &["IFCRELAGGREGATES", "IFCRELNESTS", "IFCRELDEFINES", "IFCRELASSOCIATES", "IFCRELDECLARES"];

/// A site, building or storey.
struct SpatialPlace {
    id: u64,
    parent: Option<u64>,
    class: String,
    guid: Vec<u8>,
    name: String,
    elevation: Option<f64>,
    /// It has a shape of its own.
    shaped: bool,
}

struct Context {
    id: u64,
    kind: String,
    world: [f64; 9],
    /// For a sub-context.
    parent: Option<u64>,
    view: String,
}

/// What a file says of itself, with its own ids.
struct About {
    project: u64,
    contexts: Vec<Context>,
    places: Vec<SpatialPlace>,
    units: Vec<(String, u64, Option<SiScale>)>,
    /// The programs that wrote it: a file names each once.
    applications: Vec<(u64, [String; 3])>,
}

fn args(m: &Model, id: u64) -> Result<Vec<Value<'_>>> {
    m.args(id).map_err(unreadable)
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn numbers(m: &Model, id: Option<u64>) -> Option<Vec<f64>> {
    Some(m.get(id?)?.args().ok()?.first()?.as_list()?.iter().filter_map(Value::as_f64).collect())
}

/// The world coordinate system of a context: origin in metres, z and x axis.
fn world(m: &Model, placement: Option<u64>, unit: f64) -> [f64; 9] {
    let mut w = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0];
    let Some(e) = placement.and_then(|p| m.get(p)) else { return w };
    let a = e.args().unwrap_or_default();
    let flat = e.type_name() == "IFCAXIS2PLACEMENT2D";
    for (from, arg, scale) in [(0, 0, unit), (if flat { 6 } else { 3 }, 1, 1.0), (6, if flat { usize::MAX } else { 2 }, 1.0)] {
        if let Some(n) = numbers(m, a.get(arg).and_then(Value::as_ref)) {
            for i in 0..3 {
                w[from + i] = n.get(i).copied().unwrap_or(0.0) * scale;
            }
        }
    }
    w
}

fn about(m: &Model, name: &Path) -> Result<About> {
    let project = m.by_type("IFCPROJECT").next().ok_or_else(|| Error::refused(format!("{}: the file has no IfcProject", name.display())))?.id();
    let schema = tables::of(&m.schema());
    let unit = Kernel::units(m).0;
    let mut contexts = vec![];
    for e in m.by_type("IFCGEOMETRICREPRESENTATIONCONTEXT") {
        let a = args(m, e.id())?;
        contexts.push(Context { id: e.id(), kind: text(a.get(CONTEXT_TYPE)).to_lowercase(), world: world(m, a.get(WORLD).and_then(Value::as_ref), unit), parent: None, view: String::new() });
    }
    for e in m.by_type("IFCGEOMETRICREPRESENTATIONSUBCONTEXT") {
        let a = args(m, e.id())?;
        let view = a.get(TARGET_VIEW).and_then(Value::as_enum).unwrap_or_default().to_uppercase();
        contexts.push(Context { id: e.id(), kind: text(a.get(CONTEXT_IDENTIFIER)).to_lowercase(), world: [0.0; 9], parent: a.get(PARENT_CONTEXT).and_then(Value::as_ref), view });
    }
    let mut parents: FxMap<u64, u64> = FxMap::default();
    for e in m.by_type("IFCRELAGGREGATES") {
        let a = args(m, e.id())?;
        if let Some(parent) = a.get(REL_RELATING).and_then(Value::as_ref) {
            parents.extend(a.get(REL_RELATED).map(Value::as_refs).unwrap_or_default().into_iter().map(|c| (c, parent)));
        }
    }
    let mut places = vec![];
    for ty in m.type_names().iter().filter(|t| PLACES.iter().any(|p| schema.is_a(t, p))) {
        for e in m.by_type(ty) {
            let a = args(m, e.id())?;
            places.push(SpatialPlace {
                id: e.id(),
                parent: parents.get(&e.id()).copied(),
                class: ty.clone(),
                guid: raw::guid_of(e.raw_args()).unwrap_or_default().to_vec(),
                name: text(a.get(ROOT_NAME)),
                elevation: a.get(ELEVATION).filter(|_| ty == "IFCBUILDINGSTOREY").and_then(Value::as_f64).map(|z| z * unit),
                shaped: a.get(REPRESENTATION).is_some_and(|v| v.as_ref().is_some()),
            });
        }
    }
    let assigned = args(m, project)?.get(PROJECT_UNITS).and_then(Value::as_ref);
    let mut units = vec![];
    for id in assigned.and_then(|u| m.get(u)?.args().ok()?.get(ASSIGNED_UNITS).map(Value::as_refs)).unwrap_or_default() {
        let Some(e) = m.get(id) else { continue };
        let kind = if e.type_name() == "IFCMONETARYUNIT" { "MONETARYUNIT".to_string() } else { e.args().ok().and_then(|a| Some(a.get(UNIT_TYPE)?.as_enum()?.to_uppercase())).unwrap_or_default() };
        units.push((kind, id, si_scale(m, id)));
    }
    let mut applications = vec![];
    for e in m.by_type("IFCAPPLICATION") {
        let a = args(m, e.id())?;
        applications.push((e.id(), [1, 2, 3].map(|i| text(a.get(i)))));
    }
    Ok(About { project, contexts, places, units, applications })
}

/// The units of a file by kind. Lengths and angles have one when it declares none: metre and radian.
fn units_of(file: &About) -> BTreeMap<String, Option<SiScale>> {
    let si = |kind: &str| (kind.to_string(), Some(SiScale { factor: 1.0, offset: 0.0 }));
    let mut units = BTreeMap::from([si("LENGTHUNIT"), si("PLANEANGLEUNIT")]);
    units.extend(file.units.iter().map(|(kind, _, scale)| (kind.clone(), *scale)));
    units
}

/// What says where a file is on the map, with what is only there for it: the coordinate
/// operations, or the property sets of IFC2X3.
fn map_entities(m: &Model) -> Result<HashSet<u64>> {
    let mut found = HashSet::new();
    for ty in ["IFCMAPCONVERSION", "IFCMAPCONVERSIONSCALED", "IFCRIGIDOPERATION"] {
        for e in m.by_type(ty) {
            found.insert(e.id());
            found.extend(args(m, e.id())?.get(1).and_then(Value::as_ref));
        }
    }
    for e in m.by_type("IFCWELLKNOWNTEXT") {
        if args(m, e.id())?.iter().any(|v| v.as_ref().is_some_and(|r| found.contains(&r))) {
            found.insert(e.id());
        }
    }
    if m.schema().to_ascii_uppercase().starts_with("IFC2X") {
        for e in m.by_type("IFCPROPERTYSET") {
            let a = args(m, e.id())?;
            if ["epset_mapconversion", "epset_projectedcrs"].contains(&text(a.get(ROOT_NAME)).to_lowercase().as_str()) {
                found.insert(e.id());
                found.extend(a.get(4).map(Value::as_refs).unwrap_or_default());
            }
        }
        for e in m.by_type("IFCRELDEFINESBYPROPERTIES") {
            if !found.is_empty() && args(m, e.id())?.get(5).and_then(Value::as_ref).is_some_and(|set| found.contains(&set)) {
                found.insert(e.id());
            }
        }
    }
    Ok(found)
}

/// The `IfcPropertyEnumeration`s of a file: id, name, and the values as they are written.
fn enumerations(m: &Model) -> Result<Vec<(u64, String, String)>> {
    let of = |e: ifcnext::Entity| {
        let fields = raw::split(e.raw_args()).map_err(|_| Error::refused(format!("#{}: its line cannot be read", e.id())))?;
        let unit = args(m, e.id())?.get(ENUMERATION_UNIT).and_then(Value::as_ref).and_then(|u| m.get(u)).map(|u| u.to_step()).unwrap_or_default();
        let unit = unit.split_once('=').map_or("", |u| u.1).to_string();
        let values = fields.get(ENUMERATION_VALUES).map(|v| String::from_utf8_lossy(v).trim().to_string()).unwrap_or_default();
        Ok((e.id(), text(args(m, e.id())?.get(ENUMERATION_NAME)), values + &unit))
    };
    m.by_type("IFCPROPERTYENUMERATION").map(of).collect()
}

/// A GlobalId; the usual 22 letters need no memory of their own.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Guid {
    Usual([u8; 22]),
    Odd(Box<[u8]>),
}

impl Guid {
    /// Of the arguments of an object, `None` when it has none.
    fn of(args: &[u8]) -> Option<Guid> {
        if let Some(g) = raw::guid_of(args) {
            return Some(Guid::new(g));
        }
        let first = raw::split(args).ok()?.first()?.trim_ascii();
        first.strip_prefix(b"'")?.strip_suffix(b"'").map(Guid::new)
    }

    fn new(text: &[u8]) -> Guid {
        text.try_into().map_or_else(|_| Guid::Odd(text.into()), Guid::Usual)
    }

    fn as_bytes(&self) -> &[u8] {
        match self {
            Guid::Usual(g) => g,
            Guid::Odd(g) => g,
        }
    }
}

/// Every object, relationship and property set of a file with its GlobalId, as it is
/// written: one of a wrong length is still to be the only one.
fn guids(m: &Model) -> Vec<(u64, Guid)> {
    let schema = tables::of(&m.schema());
    let rooted: Vec<&String> = m.type_names().iter().filter(|t| schema.is_a(t, "IFCROOT")).collect();
    let all = rooted.par_iter().flat_map_iter(|t| m.by_type(t)).filter_map(|e| Some((e.id(), Guid::of(e.raw_args())?)));
    let mut all: Vec<(u64, Guid)> = all.collect();
    all.sort_unstable();
    all
}

/// What the output has so far, with its ids.
struct Output {
    project: u64,
    contexts: Vec<Context>,
    places: Vec<SpatialPlace>,
    units: BTreeMap<String, Option<SiScale>>,
    applications: Vec<(u64, [String; 3])>,
    precision: Option<String>,
    guids: HashSet<Guid>,
    /// The lists of values that properties name, by their name in the file and the values.
    enumerations: HashMap<(String, String), u64>,
    /// Their names in the output: none may have the name of another.
    enumeration_names: HashSet<String>,
    /// Something says where the model is on the map.
    on_map: bool,
    next: u64,
    /// What the project of the first file has to name, too.
    new_contexts: Vec<u64>,
    new_units: Vec<u64>,
}

impl Output {
    fn new(m: &Model, inputs: &[PathBuf], next: u64) -> Result<Output> {
        let file = about(m, &inputs[0])?;
        Ok(Output {
            project: file.project,
            units: units_of(&file),
            contexts: file.contexts,
            places: file.places,
            precision: m.by_type("IFCGEOMETRICREPRESENTATIONCONTEXT").next().and_then(|e| Some(String::from_utf8_lossy(raw::split(e.raw_args()).ok()?.get(PRECISION)?).into_owned())),
            applications: file.applications,
            enumeration_names: enumerations(m)?.into_iter().map(|(_, name, _)| name).collect(),
            enumerations: enumerations(m)?.into_iter().map(|(id, name, values)| ((name, values), id)).collect(),
            guids: guids(m).into_iter().map(|(_, g)| g).collect(),
            on_map: !map_entities(m)?.is_empty(),
            // one spare id, for a project without units
            next: next + 1,
            new_contexts: vec![],
            new_units: vec![],
        })
    }

    /// Add the file `m`: how it is written.
    fn add<'m>(&mut self, m: &'m Model, path: &Path, moved: Option<&Transform>, o: &MergeOptions, result: &mut Merged) -> Result<Plan<'m>> {
        let file = about(m, path)?;
        let schema = tables::of(&m.schema());
        let offset = self.next;
        let own = units_of(&file);
        let mut plan = Plan {
            m,
            schema,
            ids: FxMap::default(),
            offset,
            dropped: HashSet::new(),
            joined: HashSet::from([file.project]),
            values: FxMap::default(),
            conversions: Conversions::default(),
            measures: m.type_names().iter().map(|t| (t.as_str(), measures(schema, t))).filter(|(_, m)| !m.is_empty()).collect(),
            root: None,
            extra: vec![],
        };
        plan.replace(file.project, self.project);
        for (kind, scale) in &own {
            if let (Some(from), Some(Some(to))) = (scale, self.units.get(kind)) {
                if (from.factor / to.factor - 1.0).abs() > 1e-12 || from.offset != to.offset {
                    plan.conversions.insert(kind.clone(), (*from, *to));
                }
            }
        }
        for (kind, id, scale) in &file.units {
            if !self.units.contains_key(kind) {
                self.units.insert(kind.clone(), *scale);
                self.new_units.push(id + offset);
            }
        }
        for (id, names) in file.applications {
            match self.applications.iter().find(|(_, known)| *known == names) {
                Some((known, _)) => plan.replace(id, *known),
                None => {
                    // no two may have one identifier: another version says so
                    if self.applications.iter().any(|(_, known)| known[2] == names[2]) {
                        plan.values.insert(id, (APPLICATION_IDENTIFIER, step::string(&format!("{} {}", names[2], names[0]))));
                    }
                    self.applications.push((id + offset, names));
                }
            }
        }
        self.add_enumerations(&mut plan, path, result)?;
        plan.dropped.extend(args(m, file.project)?.get(PROJECT_UNITS).and_then(Value::as_ref));
        self.add_contexts(file.contexts, &mut plan);
        self.add_places(file.places, o.join, &mut plan);
        let to_map = map_entities(m)?;
        if !to_map.is_empty() {
            if self.on_map || plan.conversions.contains_key("LENGTHUNIT") {
                if !self.on_map {
                    result.warnings.push(format!("the place on the map that {} gives is left out: its lengths were converted", path.display()));
                }
                plan.dropped.extend(to_map);
            } else {
                self.on_map = true;
                result.warnings.push(format!("the place on the map is the one of {}", path.display()));
            }
        }
        let new_guids = self.renew_guids(&mut plan, result.models.len());
        self.next = offset + m.max_id() + 1;
        if let Some(t) = moved {
            self.add_root(t, &mut plan);
        }
        let joined = |id: &u64| (*id != file.project).then(|| Some((m.type_of(*id)?.to_string(), text(m.args(*id).ok()?.get(ROOT_NAME)))))?;
        let mut ids: Vec<u64> = plan.joined.iter().copied().collect();
        ids.sort_unstable();
        result.models.push(MergedModel {
            path: path.to_path_buf(),
            entities: 0,
            joined: ids.iter().filter_map(joined).collect(),
            new_guids,
            converted: plan.conversions.contains_key("LENGTHUNIT"),
            moved: moved.is_some(),
        });
        Ok(plan)
    }

    /// The same list of values once; another one with a name that is taken gets a name of its own.
    fn add_enumerations(&mut self, plan: &mut Plan, path: &Path, result: &mut Merged) -> Result<()> {
        for (id, name, values) in enumerations(plan.m)? {
            // lengths and the like get other numbers
            let values = if plan.conversions.is_empty() { values } else { format!("{values} converted from {}", path.display()) };
            let list = (name, values);
            if let Some(known) = self.enumerations.get(&list) {
                plan.replace(id, *known);
                continue;
            }
            let name = &list.0;
            if !self.enumeration_names.insert(name.clone()) {
                let new = (2..).map(|n| format!("{name} {n}")).find(|new| self.enumeration_names.insert(new.clone())).expect("a free name");
                result.warnings.push(format!("{}: the list of values {name:?} is another one than that of an earlier file: it is named {new:?}", path.display()));
                plan.values.insert(id, (ENUMERATION_NAME, step::string(&new)));
            }
            self.enumerations.insert(list, id + plan.offset);
        }
        Ok(())
    }

    /// New GlobalIds for the objects of the file number `nth` whose own is taken; how many.
    fn renew_guids(&mut self, plan: &mut Plan, nth: usize) -> u64 {
        let mut new_guids = 0;
        for (id, g) in guids(plan.m) {
            if plan.dropped.contains(&id) || self.guids.insert(g.clone()) {
                continue;
            }
            let old = String::from_utf8_lossy(g.as_bytes()).into_owned();
            let new = (0..).map(|n| guid::from_key(&format!("merge {old} {} {n}", nth))).find(|new| self.guids.insert(Guid::new(new.as_bytes())));
            new_guids += 1;
            plan.values.extend(new.map(|new| (id, (0, format!("'{new}'")))));
        }
        new_guids
    }

    /// The placement that moves the whole file by `t`.
    fn add_root(&mut self, t: &Transform, plan: &mut Plan) {
        let unit = self.units["LENGTHUNIT"].map_or(1.0, |u| u.factor);
        let id = self.next;
        let (x, at) = (t.x * (1.0 / t.x.len()), t.t * (1.0 / unit));
        let point = |v: V3| step::reals(&[rounded(v.x), rounded(v.y), rounded(v.z)]);
        plan.extra = format!(
            "#{id}=IFCCARTESIANPOINT({});\n#{}=IFCDIRECTION({});\n#{}=IFCDIRECTION({});\n#{}=IFCAXIS2PLACEMENT3D(#{id},#{},#{});\n#{}=IFCLOCALPLACEMENT($,#{});\n",
            point(at), id + 1, point(v3(0.0, 0.0, 1.0)), id + 2, point(x), id + 3, id + 1, id + 2, id + 4, id + 3
        )
        .into_bytes();
        plan.root = Some(id + 4);
        self.next += 5;
    }

    /// One context of each kind; those that no earlier file has stay.
    fn add_contexts(&mut self, contexts: Vec<Context>, plan: &mut Plan) {
        for mut c in contexts {
            c.parent = c.parent.map(|p| plan.id(p));
            let near = |a: &[f64; 9], b: &[f64; 9]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
            match self.contexts.iter().find(|k| k.parent == c.parent && k.kind == c.kind && k.view == c.view && near(&k.world, &c.world)) {
                Some(k) => plan.replace(c.id, k.id),
                None => {
                    if let (None, Some(precision)) = (c.parent, &self.precision) {
                        plan.values.insert(c.id, (PRECISION, precision.clone()));
                    }
                    c.id += plan.offset;
                    if c.parent.is_none() {
                        self.new_contexts.push(c.id);
                    }
                    self.contexts.push(c);
                }
            }
        }
    }

    /// The sites, buildings and storeys that an earlier file has, from the project down.
    fn add_places(&mut self, mut places: Vec<SpatialPlace>, join: bool, plan: &mut Plan) {
        let mut taken: HashSet<u64> = HashSet::new();
        loop {
            let same = |p: &SpatialPlace, k: &SpatialPlace| {
                let level = p.elevation.zip(k.elevation).is_none_or(|(a, b)| (a - b).abs() < SAME_ELEVATION);
                let parent = p.parent.filter(|p| plan.joined.contains(p)).map(|p| plan.id(p));
                k.class == p.class && (k.guid == p.guid || (!p.name.is_empty() && k.name.eq_ignore_ascii_case(&p.name) && level && parent.is_some() && k.parent == parent))
            };
            let found = places.iter().enumerate().filter(|(_, p)| join && !p.shaped).find_map(|(i, p)| {
                let mut all = self.places.iter().filter(|k| !taken.contains(&k.id) && same(p, k));
                // of two with the name none is surely the one
                let k = all.next().filter(|_| all.next().is_none())?;
                Some((i, k.id))
            });
            let Some((i, id)) = found else { break };
            let p = places.swap_remove(i);
            plan.joined.insert(p.id);
            plan.replace(p.id, id);
            taken.insert(id);
        }
        for mut p in places {
            p.id += plan.offset;
            p.parent = p.parent.map(|p| plan.id(p));
            self.places.push(p);
        }
    }
}

/// How the numbers of a unit kind change, for those that do.
type Conversions = FxMap<String, (SiScale, SiScale)>;

/// How one file is written into the output.
struct Plan<'m> {
    m: &'m Model,
    schema: &'static Tables,
    /// Id in the file → id in the output, where that is not `id + offset`.
    ids: FxMap<u64, u64>,
    offset: u64,
    dropped: HashSet<u64>,
    /// Places that an earlier file has.
    joined: HashSet<u64>,
    /// An argument that gets another value: a GlobalId that is taken, and the like.
    values: FxMap<u64, (usize, String)>,
    conversions: Conversions,
    /// Per entity type: the unit kind of its plain numbers, by argument.
    measures: FxMap<&'m str, Vec<(usize, String)>>,
    /// The placement that all others of the file are in.
    root: Option<u64>,
    /// The statements of `root`.
    extra: Vec<u8>,
}

impl Plan<'_> {
    /// `id` of the file is `known` in the output, which an earlier file has.
    fn replace(&mut self, id: u64, known: u64) {
        self.ids.insert(id, known);
        self.dropped.insert(id);
    }

    fn id(&self, id: u64) -> u64 {
        self.ids.get(&id).copied().unwrap_or(id + self.offset)
    }

    /// The statement of `id` in the output; nothing when it is left out.
    fn statement(&self, id: u64, out: &mut Vec<u8>) -> Result<bool> {
        let Some(e) = self.m.get(id).filter(|_| !self.dropped.contains(&id)) else { return Ok(false) };
        let ty = e.type_name();
        let mut raw_args = std::borrow::Cow::Borrowed(e.raw_args());
        if ty.starts_with("IFCREL") && !self.joined.is_empty() && SAID_ONCE.iter().any(|t| ty.starts_with(t)) {
            let related = if matches!(ty, "IFCRELAGGREGATES" | "IFCRELNESTS" | "IFCRELDECLARES") { REL_RELATED } else { REL_OBJECTS };
            let items = raw::split(&raw_args)?;
            let list: Vec<&[u8]> = items.get(related).filter(|l| l.first() == Some(&b'(')).map(|l| raw::split(l)).transpose()?.unwrap_or_default();
            let kept: Vec<&[u8]> = list.iter().copied().filter(|i| !raw::reference_of(i).is_some_and(|r| self.joined.contains(&r))).collect();
            if kept.len() < list.len() {
                if kept.is_empty() {
                    return Ok(false);
                }
                raw_args = raw::replace_arg(&raw_args, related, &raw::join_bytes(&kept))?.into();
            }
        }
        if let Some((at, value)) = self.values.get(&id) {
            raw_args = raw::replace_arg(&raw_args, *at, value.as_bytes())?.into();
        }
        if let Some(root) = self.root.filter(|_| ty == "IFCLOCALPLACEMENT") {
            if raw::split(&raw_args)?.first() == Some(&&b"$"[..]) {
                // (an id of the output: it must not be moved up again)
                raw_args = raw::replace_arg(&raw_args, 0, format!("#{}", root - self.offset).as_bytes())?.into();
            }
        }
        let _ = write!(out, "#{}={ty}", self.id(id));
        self.arguments(ty, &raw_args, out)?;
        out.extend_from_slice(b";\n");
        Ok(true)
    }

    fn arguments(&self, ty: &str, raw_args: &[u8], out: &mut Vec<u8>) -> Result<()> {
        let plain = if self.conversions.is_empty() { None } else { self.measures.get(ty) };
        let angles = (!self.conversions.is_empty()).then(|| self.parameters(ty, raw_args)).flatten();
        // a value with a unit of its own is in that unit
        let named = |a: &[Value]| own_unit(self.m, ty, a).is_some() || (ty == "IFCPROPERTYTABLEVALUE" && a.iter().skip(5).any(|v| v.as_ref().is_some()));
        let own = (ty.starts_with("IFCPROPERTY") || ty.starts_with("IFCQUANTITY")) && ifcnext::parse_args(raw_args).is_ok_and(|a| named(&a));
        if self.conversions.is_empty() || own || ty == "IFCMEASUREWITHUNIT" {
            self.copy(raw_args, None, false, None, out);
            return Ok(());
        }
        out.push(b'(');
        for (i, item) in raw::split(raw_args)?.into_iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            let scale = plain.and_then(|p| p.iter().find(|(at, _)| *at == i)).and_then(|(_, kind)| self.conversions.get(kind));
            let angle = angles.as_ref().filter(|a| a.contains(&i)).and_then(|_| self.conversions.get("PLANEANGLEUNIT"));
            self.copy(item, scale.or(angle), true, angle, out);
        }
        out.push(b')');
        Ok(())
    }

    /// The arguments of `ty` that are positions on a circle or an ellipse: angles, though their
    /// type does not say so.
    fn parameters(&self, ty: &str, raw_args: &[u8]) -> Option<Vec<usize>> {
        self.conversions.get("PLANEANGLEUNIT")?;
        let at = |name: &str| self.schema.position(ty, name);
        let (curve, ends) = if ty == "IFCTRIMMEDCURVE" { (0, vec![1, 2]) } else { (at("Directrix")?, vec![at("StartParam")?, at("EndParam")?]) };
        let mut curve = raw::reference_of(raw::split(raw_args).ok()?.get(curve)?)?;
        for _ in 0..8 {
            let e = self.m.get(curve)?;
            match e.type_name() {
                "IFCCIRCLE" | "IFCELLIPSE" => return Some(ends),
                "IFCTRIMMEDCURVE" => curve = e.args().ok()?.first()?.as_ref()?,
                _ => return None,
            }
        }
        None
    }

    /// Copy `s` with the ids of the output. `scale` is for its plain numbers; with `typed`, those in
    /// `IFCLENGTHMEASURE(..)` and the like are converted, too, and those in
    /// `IFCPARAMETERVALUE(..)` by `parameter`.
    fn copy(&self, s: &[u8], scale: Option<&(SiScale, SiScale)>, typed: bool, parameter: Option<&(SiScale, SiScale)>, out: &mut Vec<u8>) {
        let mut inside: Option<Option<&(SiScale, SiScale)>> = None;
        let mut i = 0;
        while i < s.len() {
            let c = s[i];
            if c == b'#' {
                let end = (i + 1..s.len()).find(|&k| !s[k].is_ascii_digit()).unwrap_or(s.len());
                match std::str::from_utf8(&s[i + 1..end]).ok().and_then(|d| d.parse::<u64>().ok()) {
                    Some(id) => {
                        let _ = write!(out, "#{}", self.id(id));
                    }
                    None => out.extend_from_slice(&s[i..end]),
                }
                i = end;
            } else if c.is_ascii_alphabetic() {
                let end = (i..s.len()).find(|&k| !(s[k].is_ascii_alphanumeric() || s[k] == b'_')).unwrap_or(s.len());
                if typed && s.get(end) == Some(&b'(') {
                    let name = String::from_utf8_lossy(&s[i..end]).to_ascii_uppercase();
                    let kind = measure_unit_type(&name);
                    inside = Some(if name == "IFCPARAMETERVALUE" { parameter } else { kind.and_then(|k| self.conversions.get(&k)) });
                }
                out.extend_from_slice(&s[i..end]);
                i = end;
            } else if c == b'.' && s.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
                // an enumeration
                let end = (i + 1..s.len()).find(|&k| s[k] == b'.').map_or(s.len(), |k| k + 1);
                out.extend_from_slice(&s[i..end]);
                i = end;
            } else if c.is_ascii_digit() || matches!(c, b'-' | b'+') {
                let end = (i + 1..s.len()).find(|&k| !matches!(s[k], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')).unwrap_or(s.len());
                let number = std::str::from_utf8(&s[i..end]).ok().and_then(|n| n.parse::<f64>().ok());
                match (inside.unwrap_or(scale), number) {
                    (Some(&(from, to)), Some(n)) => out.extend_from_slice(step::real(rounded(from.convert(n, to))).as_bytes()),
                    _ => out.extend_from_slice(&s[i..end]),
                }
                i = end;
            } else {
                if c == b')' {
                    inside = None;
                }
                let end = raw::token_end(s, i);
                out.extend_from_slice(&s[i..end]);
                i = end;
            }
        }
    }
}

/// Without the rounding of a conversion: 15 digits, which is what a file means.
fn rounded(x: f64) -> f64 {
    format!("{x:.14e}").parse().unwrap_or(x)
}

/// Which argument of `ty` holds plain numbers of which unit kind.
fn measures(schema: &Tables, ty: &str) -> Vec<(usize, String)> {
    let kind = |t: &str| schema.bases(t).into_iter().find_map(measure_unit_type);
    schema.attributes(ty).into_iter().filter(|(_, a)| matches!(a.kind, Kind::Real | Kind::Aggregate)).filter_map(|(i, a)| Some((i, kind(a.ty?)?))).collect()
}

/// How each file moves to stand right to the first, and what to say about it.
fn moves(models: &[(&Path, &Model)], o: &MergeOptions, warnings: &mut Vec<String>) -> Vec<Option<Transform>> {
    let mut out = vec![None; models.len()];
    let positions: Vec<Option<MapPosition>> = models.iter().map(|(_, m)| MapPosition::of(m)).collect();
    if !o.map || positions.iter().all(Option::is_none) {
        return out;
    }
    let as_they_are = "coordinates stay as they are in the files, which is right only if the models share one origin";
    if let Some(i) = positions.iter().position(Option::is_none) {
        warnings.push(format!("{} does not say where it is on the map and other files do: {as_they_are}", models[i].0.display()));
        return out;
    }
    let positions: Vec<MapPosition> = positions.into_iter().flatten().collect();
    if let Some(i) = positions.iter().position(|p| !p.same_crs(&positions[0])) {
        warnings.push(format!("{} uses another coordinate reference system than {}: {as_they_are}", models[i].0.display(), models[0].0.display()));
        return out;
    }
    let all: Option<Vec<Transform>> = positions.iter().map(|p| p.to_map).collect();
    let Some((to_first, all)) = all.and_then(|all| Some((all[0].inverse()?, all))) else {
        warnings.push(format!("the place of a model is given as latitude and longitude: {as_they_are}"));
        return out;
    };
    for (i, t) in all.iter().enumerate().skip(1) {
        let t = to_first.mul(t);
        let far = |p: V3| (t.point(p) - p).len();
        // a tenth of a millimetre at 1 km is the rounding of the file
        if far(V3::ZERO).max(far(V3::X * 1e3)) < 1e-4 {
            continue;
        }
        if (t.x.len() - 1.0).abs() > 1e-9 {
            warnings.push(format!("{} has another map scale than {}: its size was kept", models[i].0.display(), models[0].0.display()));
        }
        out[i] = Some(t);
    }
    out
}

/// Put `inputs` together: the first with the objects of the others. Without `output` the result
/// is only counted. All files must have the same schema.
pub fn merge(inputs: &[PathBuf], output: Option<&Path>, o: &MergeOptions) -> Result<Merged> {
    if inputs.len() < 2 {
        bail!("give two files or more to merge");
    }
    let mut first = Editor::open(&inputs[0]).map_err(|e| e.within(inputs[0].display().to_string()))?;
    let others = inputs[1..].iter().map(|p| Model::open(p).map_err(|e| unreadable(e).within(p.display().to_string()))).collect::<Result<Vec<Model>>>()?;
    let mut result = Merged::default();
    let (plans, contexts, units) = {
        let models: Vec<(&Path, &Model)> = inputs.iter().map(PathBuf::as_path).zip(std::iter::once(first.model()).chain(&others)).collect();
        let family = |m: &Model| m.schema().to_ascii_uppercase().chars().take(6).collect::<String>();
        if let Some((p, m)) = models.iter().find(|(_, m)| family(m) != family(models[0].1)) {
            bail!("{} is {} and {} is {}: only files of one schema can be merged", models[0].0.display(), models[0].1.schema(), p.display(), m.schema());
        }
        let moves = moves(&models, o, &mut result.warnings);
        let mut out = Output::new(first.model(), inputs, first.next_id())?;
        result.models.push(MergedModel { path: inputs[0].clone(), ..MergedModel::default() });
        let plans = others.iter().zip(&inputs[1..]).zip(&moves[1..]).map(|((m, path), t)| out.add(m, path, t.as_ref(), o, &mut result)).collect::<Result<Vec<Plan>>>()?;
        (plans, out.new_contexts, out.new_units)
    };
    add_to_project(&mut first, &contexts, &units)?;
    let mut entities = vec![0u64; plans.len()];
    let mut rest = |out: &mut dyn Write| -> Result<u64> {
        let mut n = 0;
        for (plan, count) in plans.iter().zip(&mut entities) {
            out.write_all(&plan.extra)?;
            n += plan.extra.len() as u64;
            *count = plan.extra.iter().filter(|b| **b == b'\n').count() as u64;
            let ids: Vec<u64> = plan.m.iter().map(|e| e.id()).collect();
            for some in ids.chunks(CHUNK * 128) {
                let parts = some
                    .par_chunks(CHUNK)
                    .map(|ids| {
                        let mut text = Vec::with_capacity(ids.len() * 64);
                        let mut written = 0u64;
                        for &id in ids {
                            written += plan.statement(id, &mut text)? as u64;
                        }
                        Ok((text, written))
                    })
                    .collect::<Result<Vec<(Vec<u8>, u64)>>>()?;
                for (text, written) in parts {
                    out.write_all(&text)?;
                    n += text.len() as u64;
                    *count += written;
                }
            }
        }
        Ok(n)
    };
    result.bytes = match output {
        None => first.write_with(&mut std::io::sink(), &mut rest)?,
        Some(path) => {
            if inputs.iter().any(|i| crate::save::same_file(i, path)) {
                bail!("the output {} is one of the files to merge", path.display());
            }
            result.path = path.to_path_buf();
            write_file(&first, path, o.overwrite, &mut rest)?
        }
    };
    result.models[0].entities = first.len();
    for (model, n) in result.models[1..].iter_mut().zip(&entities) {
        model.entities = *n;
    }
    result.entities = result.models.iter().map(|m| m.entities).sum();
    Ok(result)
}

fn write_file(first: &Editor, path: &Path, overwrite: bool, rest: &mut dyn FnMut(&mut dyn Write) -> Result<u64>) -> Result<u64> {
    let io = |what: &str, e: std::io::Error| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::new(crate::ErrorKind::Exists, format!("{} exists (pass \"overwrite\": true to replace it)", path.display())),
        _ => Error::new(crate::ErrorKind::Io, format!("cannot {what} {}: {e}", path.display())),
    };
    if !overwrite && path.exists() {
        return Err(io("write", std::io::ErrorKind::AlreadyExists.into()));
    }
    let tmp = atomic::TempFile::new(path);
    let mut w = std::io::BufWriter::with_capacity(4 << 20, atomic::create(tmp.path(), path).map_err(|e| io("create", e))?);
    let n = first.write_with(&mut w, rest)?;
    w.into_inner().map_err(|e| io("write", e.into_error()))?.sync_all().map_err(|e| io("write", e))?;
    let _lock = atomic::lock(path);
    atomic::persist(tmp.path(), path, overwrite).map_err(|e| io("write", e))?;
    Ok(n)
}

/// Contexts and units that only later files have, for the project of the first.
fn add_to_project(first: &mut Editor, contexts: &[u64], units: &[u64]) -> Result<()> {
    let project = first.ids_of("IFCPROJECT")[0];
    let longer = |list: &[u8], ids: &[u64]| -> Result<Vec<u8>> {
        let mut items: Vec<Vec<u8>> = if list.first() == Some(&b'(') { raw::split(list)?.into_iter().map(<[u8]>::to_vec).collect() } else { vec![] };
        items.extend(ids.iter().map(|id| format!("#{id}").into_bytes()));
        Ok(raw::join_bytes(&items))
    };
    let edit = |ed: &mut Editor, id: u64, at: usize, ids: &[u64]| -> Result<()> {
        let args = ed.type_and_args(id).expect("exists").1;
        let list = raw::split(args)?.get(at).copied().unwrap_or_default().to_vec();
        let args = raw::replace_arg(args, at, &longer(&list, ids)?)?;
        ed.put_args(id, args)
    };
    if !contexts.is_empty() {
        edit(first, project, PROJECT_CONTEXTS, contexts)?;
    }
    if !units.is_empty() {
        match first.args(project)?.get(PROJECT_UNITS).and_then(Value::as_ref) {
            Some(u) => edit(first, u, ASSIGNED_UNITS, units)?,
            None => {
                // written with the first of the other files, whose ids start after it
                let args = format!("({})", step::refs(units));
                let id = first.add("IFCUNITASSIGNMENT", args);
                let args = raw::replace_arg(first.type_and_args(project).expect("exists").1, PROJECT_UNITS, format!("#{id}").as_bytes())?;
                first.put_args(project, args)?;
            }
        }
    }
    Ok(())
}
