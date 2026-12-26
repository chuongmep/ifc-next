//! The streaming [`Writer`]: file header, project structure and GlobalIds.
//! What it writes is split by subject: `geometry` (meshes, extrusions,
//! styles), `products` (storeys, materials, types, elements, openings),
//! `props` (property and quantity sets) and `rels` (relationships).

mod geometry;
mod products;
mod props;
mod rels;

use crate::{atomic, guid, layout, step, Base, Error, ErrorKind, Id, LengthUnit, Options, Placement, Result, Rgba, Schema, Summary};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Tessellation,
    Brep,
    Surface,
    Swept,
}

struct Storey {
    id: Id,
    placement: Id,
    /// World placement of the storey's object placement.
    frame: Placement,
    elements: Vec<Id>,
    spaces: Vec<Id>,
    /// Already in the file the writer appends to (see [`Writer::append`]).
    existing: bool,
}

/// The streaming writer.
pub struct Writer<W: Write> {
    w: BufWriter<W>,
    opts: Options,
    next: Id,
    counter: u64,
    /// The `IfcOwnerHistory` of new entities.
    owner_history: Id,
    body_context: Id,
    origin_placement_3d: Id,
    origin_placement_2d: Id,
    dir_x: Id,
    dir_z: Id,
    pub(crate) project: Id,
    pub(crate) site: Id,
    pub(crate) building: Id,
    building_placement: Id,
    building_frame: Placement,
    storeys: Vec<Storey>,
    building_elements: Vec<Id>,
    building_spaces: Vec<Id>,
    /// material → (colour, associated objects)
    materials: HashMap<Id, (Option<Rgba>, Vec<Id>)>,
    /// type → (entity name, occurrences)
    types: HashMap<Id, (&'static str, Vec<Id>)>,
    items: HashMap<Id, Kind>,
    styled: HashSet<Id>,
    styles: HashMap<[u64; 4], Id>,
    elements: HashSet<Id>,
    /// Those of `elements` that are spaces: no openings, and no opening filled.
    spaces: HashSet<Id>,
    /// element → (container placement, its world placement), for openings
    element_containers: HashMap<Id, (Id, Placement)>,
    /// Appending to an existing file: ids below this one belong to it.
    append_from: Option<Id>,
    openings: HashSet<Id>,
    warned: HashSet<String>,
    last_guid: String,
    /// GlobalIds written so far (each must be unique in the file).
    guids: HashSet<String>,
    /// GlobalIds already in the file appended to (see [`Writer::set_guid_check`]).
    guid_taken: Option<GuidCheck>,
    /// What objects of the file appended to are (see [`Writer::set_external_check`]).
    external_check: Option<ExternalCheck>,
    summary: Summary,
    /// Writing a file by [`Writer::create`]: the temporary file written to
    /// and the target it is renamed over by [`Writer::finish`]. Declared
    /// after `w`, so the file is closed before an unfinished one is removed.
    commit: Option<(atomic::TempFile, PathBuf)>,
}

/// Tells whether a GlobalId is already used by the file a writer appends to.
pub type GuidCheck = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// What an id of the file appended to is used as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The type object of an element (`IfcTypeObject`).
    Type,
    /// A material (`IfcMaterial`, a layer set, ...).
    Material,
    /// The object a property or quantity set is attached to.
    Target,
}

/// Checks that an id of the file a writer appends to exists and can be used
/// in a [`Role`]; `Err` says why not.
pub type ExternalCheck = Box<dyn Fn(Id, Role) -> std::result::Result<(), String> + Send + Sync>;

impl Writer<File> {
    /// Write the header and project structure of a new file at `path`.
    ///
    /// The file is written to a temporary file next to `path` and renamed
    /// over it by [`Writer::finish`]: until then an existing file at `path`
    /// is left as it is, and a writer dropped without finishing (or failing)
    /// removes its temporary file and changes nothing.
    pub fn create(path: impl AsRef<Path>, mut opts: Options) -> Result<Writer<File>> {
        let p = path.as_ref();
        if opts.file_name.is_empty() {
            opts.file_name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let tmp = atomic::TempFile::new(p);
        let f = File::create(tmp.path()).map_err(|e| Error::new(ErrorKind::Io, format!("cannot create {}: {e}", p.display())))?;
        let mut w = Writer::new_raw(f, opts);
        w.commit = Some((tmp, p.to_path_buf()));
        w.start()?;
        Ok(w)
    }
}

impl<W: Write> Writer<W> {
    /// Start writing to `out`: header, units, contexts, project, site and building.
    pub fn new(out: W, opts: Options) -> Result<Writer<W>> {
        let mut w = Writer::new_raw(out, opts);
        w.start()?;
        Ok(w)
    }

    fn new_raw(out: W, opts: Options) -> Writer<W> {
        Writer {
            w: BufWriter::with_capacity(1 << 20, out),
            opts,
            next: 1,
            counter: 0,
            owner_history: 0,
            body_context: 0,
            origin_placement_3d: 0,
            origin_placement_2d: 0,
            dir_x: 0,
            dir_z: 0,
            project: 0,
            site: 0,
            building: 0,
            building_placement: 0,
            building_frame: Placement::default(),
            storeys: Vec::new(),
            building_elements: Vec::new(),
            building_spaces: Vec::new(),
            materials: HashMap::new(),
            types: HashMap::new(),
            items: HashMap::new(),
            styled: HashSet::new(),
            styles: HashMap::new(),
            elements: HashSet::new(),
            spaces: HashSet::new(),
            element_containers: HashMap::new(),
            append_from: None,
            openings: HashSet::new(),
            warned: HashSet::new(),
            last_guid: String::new(),
            guids: HashSet::new(),
            guid_taken: None,
            external_check: None,
            summary: Summary::default(),
            commit: None,
        }
    }

    /// Append to an existing file instead of starting one: entities are
    /// numbered from `base.next_id` and written to `out` as bare `#id=...;`
    /// lines (no header, no project structure). Storeys, materials and types
    /// of the file may be used by id, and property sets may target any of
    /// its objects. Relationships are not written: [`Writer::take_relations`]
    /// hands them over so that the caller can merge them into the file's own.
    /// Lengths are in `opts.length_unit`, which must be the file's unit, and
    /// placements are local to the element's storey (or the building): the
    /// storey's own placement is not undone, so models placed at survey
    /// coordinates or rotated to true north are edited in their own frame.
    pub fn append(out: W, opts: Options, base: &Base) -> Result<Writer<W>> {
        let mut w = Writer::new_raw(out, opts);
        w.next = base.next_id.max(1);
        w.append_from = Some(w.next);
        w.project = base.project;
        w.site = base.site.unwrap_or(0);
        w.building = base.building.unwrap_or(0);
        w.building_placement = base.building_placement.unwrap_or(0);
        w.body_context = base.body_context;
        for s in &base.storeys {
            w.storeys.push(Storey { id: s.id, placement: s.placement, frame: Placement::default(), elements: vec![], spaces: vec![], existing: true });
        }
        match base.owner_history {
            Some(id) => w.owner_history = id,
            None => w.write_owner_history(w.opts.timestamp.unwrap_or_else(now))?,
        }
        w.shared_geometry()?;
        Ok(w)
    }

    /// Whether `id` belongs to the file this writer appends to; an error when
    /// it does but cannot be used as `role` (see [`Writer::set_external_check`]).
    fn external(&self, id: Id, role: Role) -> Result<bool> {
        if !self.append_from.is_some_and(|f| id < f && id > 0) {
            return Ok(false);
        }
        if let Some(check) = &self.external_check {
            check(id, role).map_err(Error::refused)?;
        }
        Ok(true)
    }

    /// How to tell what the objects of the file appended to are: types,
    /// materials and property set targets given by id are checked with it
    /// before anything is written. Without it, any id below the first new
    /// one is accepted.
    pub fn set_external_check(&mut self, check: ExternalCheck) {
        self.external_check = Some(check);
    }


    /// Output schema.
    pub fn schema(&self) -> Schema {
        self.opts.schema
    }

    /// The options this writer was created with.
    pub fn options(&self) -> &Options {
        &self.opts
    }

    /// IFC4 or newer: IFC2X3 lays out some entities otherwise.
    fn ifc4(&self) -> bool {
        self.opts.schema != Schema::Ifc2x3
    }

    /// Write `#id=body;` and return the id.
    fn write_entity(&mut self, body: &str) -> Result<Id> {
        let id = self.next;
        self.next += 1;
        writeln!(self.w, "#{id}={body};")?;
        Ok(id)
    }

    /// A fresh GlobalId (seeded or random), never one used before in the file.
    fn new_guid(&mut self) -> String {
        loop {
            self.counter += 1;
            let g = match &self.opts.seed {
                Some(s) => guid::from_key(&format!("{s}/{}", self.counter)),
                None => guid::new(),
            };
            if !self.guid_used(&g) {
                self.guids.insert(g.clone());
                return g;
            }
        }
    }

    fn guid_used(&self, g: &str) -> bool {
        self.guids.contains(g) || self.guid_taken.as_ref().is_some_and(|f| f(g))
    }

    /// GlobalIds of the file this writer appends to: `taken(guid)` says
    /// whether it is in use there, so that new objects cannot repeat one.
    pub fn set_guid_check(&mut self, taken: GuidCheck) {
        self.guid_taken = Some(taken);
    }

    /// GlobalId from an explicit guid (22-char IFC form or UUID), a stable key, or a fresh one.
    /// A GlobalId the file already uses is an error (GlobalIds are unique in a file).
    /// Callers check before writing anything, so a refused request leaves no trace.
    fn guid_for(&mut self, guid: Option<&str>, key: Option<&str>) -> Result<String> {
        match self.check_guid(guid, key)? {
            Some(g) => {
                self.guids.insert(g.clone());
                Ok(g)
            }
            None => Ok(self.new_guid()),
        }
    }

    /// Check an explicit `guid` / `key` without using it: the GlobalId it
    /// gives (`None` when both are absent, i.e. a fresh one), or an error
    /// when it is invalid or already used in the file.
    pub fn check_guid(&self, guid: Option<&str>, key: Option<&str>) -> Result<Option<String>> {
        let g = match (guid, key) {
            (Some(g), _) if guid::is_valid(g) => g.to_string(),
            (Some(g), _) => match guid::parse_uuid(g) {
                Some(u) => guid::compress(u),
                None => bail!("invalid GlobalId {g:?} (expected 22 IFC base-64 characters or a UUID)"),
            },
            (None, Some(k)) => guid::from_key(k),
            (None, None) => return Ok(None),
        };
        if self.guid_used(&g) {
            match guid {
                Some(x) => bail!("duplicate GlobalId {g:?} (from guid {x:?}): it is already used in this file; GlobalIds must be unique"),
                None => bail!("duplicate GlobalId {g:?} (from key {:?}): the key was already used in this file; keys and GlobalIds must be unique", key.unwrap_or_default()),
            }
        }
        Ok(Some(g))
    }

    pub(crate) fn warn(&mut self, msg: String) {
        if self.warned.insert(msg.clone()) && self.summary.warnings.len() < 200 {
            self.summary.warnings.push(msg);
        }
    }

    /// Write what every new file starts with.
    fn start(&mut self) -> Result<()> {
        let time = self.opts.timestamp.unwrap_or_else(now);
        self.write_header(time)?;
        self.write_owner_history(time)?;
        let units = self.write_units()?;
        self.shared_geometry()?;
        let context = self.write_contexts()?;
        self.write_project_structure(units, context)
    }

    fn write_header(&mut self, time: i64) -> Result<()> {
        let o = &self.opts;
        let view = if self.ifc4() { "ReferenceView_V1.2" } else { "CoordinationView_V2.0" };
        let preprocessor = format!("ifcnext-write {}", env!("CARGO_PKG_VERSION"));
        write!(
            self.w,
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [{view}]'),'2;1');\nFILE_NAME({},{},({}),({}),{},{},'');\nFILE_SCHEMA(('{}'));\nENDSEC;\nDATA;\n",
            step::string(&o.file_name),
            step::string(&step::timestamp(time)),
            step::string(&o.author),
            step::string(&o.organization),
            step::string(&preprocessor),
            step::string(format!("{} {}", o.application, o.application_version).trim()),
            o.schema.name(),
        )?;
        Ok(())
    }

    /// The units of the project; returns the `IfcUnitAssignment`.
    fn write_units(&mut self) -> Result<Id> {
        let (prefix, conversion) = match self.opts.length_unit {
            LengthUnit::Metre => ("$", None),
            LengthUnit::Centimetre => (".CENTI.", None),
            LengthUnit::Millimetre => (".MILLI.", None),
            LengthUnit::Foot => ("$", Some(("FOOT", 0.3048))),
            LengthUnit::Inch => ("$", Some(("INCH", 0.0254))),
        };
        let si_length = self.write_entity(&format!("IFCSIUNIT(*,.LENGTHUNIT.,{prefix},.METRE.)"))?;
        let length = match conversion {
            None => si_length,
            Some((name, metres)) => {
                let dimensions = self.write_entity("IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0)")?;
                let factor = self.write_entity(&format!("IFCMEASUREWITHUNIT(IFCLENGTHMEASURE({}),#{si_length})", step::real(metres)))?;
                self.write_entity(&format!("IFCCONVERSIONBASEDUNIT(#{dimensions},.LENGTHUNIT.,'{name}',#{factor})"))?
            }
        };
        let mut units = vec![length];
        for unit in [".AREAUNIT.,$,.SQUARE_METRE.", ".VOLUMEUNIT.,$,.CUBIC_METRE.", ".PLANEANGLEUNIT.,$,.RADIAN.", ".MASSUNIT.,.KILO.,.GRAM.", ".TIMEUNIT.,$,.SECOND."] {
            units.push(self.write_entity(&format!("IFCSIUNIT(*,{unit})"))?);
        }
        self.write_entity(&format!("IFCUNITASSIGNMENT({})", step::refs(&units)))
    }

    /// The 'Model' context, which is returned, and its 'Body' sub-context.
    fn write_contexts(&mut self) -> Result<Id> {
        let north = self.write_entity("IFCDIRECTION((0.,1.))")?;
        let precision = 1e-5 / self.opts.length_unit.metres();
        let context = self.write_entity(&format!("IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,{},#{},#{north})", step::real(precision), self.origin_placement_3d))?;
        self.body_context = self.write_entity(&format!("IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#{context},$,.MODEL_VIEW.,$)"))?;
        Ok(context)
    }

    /// Project, site and building.
    fn write_project_structure(&mut self, units: Id, context: Id) -> Result<()> {
        let (history, origin) = (self.owner_history, self.origin_placement_3d);
        let guid = self.structure_guid("project")?;
        self.project = self.write_entity(&format!("IFCPROJECT('{guid}',#{history},{},$,$,$,$,(#{context}),#{units})", step::string(&self.opts.project)))?;
        let site_placement = self.write_entity(&format!("IFCLOCALPLACEMENT($,#{origin})"))?;
        let guid = self.structure_guid("site")?;
        self.site = self.write_entity(&format!("IFCSITE('{guid}',#{history},{},$,$,#{site_placement},$,$,.ELEMENT.,$,$,$,$,$)", step::string(&self.opts.site)))?;
        self.building_placement = self.write_entity(&format!("IFCLOCALPLACEMENT(#{site_placement},#{origin})"))?;
        let guid = self.structure_guid("building")?;
        let name = step::string(&self.opts.building);
        self.building = self.write_entity(&format!("IFCBUILDING('{guid}',#{history},{name},$,$,#{},$,$,.ELEMENT.,$,$,$)", self.building_placement))?;
        Ok(())
    }

    /// GlobalId of the project, site or building (`part`): from the project
    /// key, when there is one.
    fn structure_guid(&mut self, part: &str) -> Result<String> {
        let key = self.opts.project_key.as_ref().map(|key| format!("{key}/{part}"));
        self.guid_for(None, key.as_deref())
    }

    /// Shared origin, axes and 2D placement used by geometry.
    fn shared_geometry(&mut self) -> Result<()> {
        let origin = self.write_entity("IFCCARTESIANPOINT((0.,0.,0.))")?;
        self.dir_z = self.write_entity("IFCDIRECTION((0.,0.,1.))")?;
        self.dir_x = self.write_entity("IFCDIRECTION((1.,0.,0.))")?;
        self.origin_placement_3d = self.write_entity(&format!("IFCAXIS2PLACEMENT3D(#{origin},#{},#{})", self.dir_z, self.dir_x))?;
        let o2 = self.write_entity("IFCCARTESIANPOINT((0.,0.))")?;
        self.origin_placement_2d = self.write_entity(&format!("IFCAXIS2PLACEMENT2D(#{o2},$)"))?;
        Ok(())
    }

    /// Owner history (mandatory in IFC2X3).
    fn write_owner_history(&mut self, ts: i64) -> Result<()> {
        let o = self.opts.clone();
        let identifier = o.application.replace(' ', "");
        let owner = layout::Owner {
            person: if o.author.is_empty() { "Unknown" } else { &o.author },
            organization: if o.organization.is_empty() { "Unknown" } else { &o.organization },
            version: &o.application_version,
            application: &o.application,
            identifier: &identifier,
            change: "ADDED",
            time: ts,
        };
        self.owner_history = layout::owner_history(&owner, |ent, args| self.write_entity(&format!("{ent}{args}")))?;
        Ok(())
    }

    /// GlobalId of the last element added.
    pub fn last_guid(&self) -> &str {
        &self.last_guid
    }

    /// Entities written so far.
    pub fn entities(&self) -> u64 {
        self.next - 1
    }

    /// The summary so far (entities counts only what this writer added).
    pub fn summary(&self) -> Summary {
        let mut s = self.summary.clone();
        s.entities = self.next - self.append_from.unwrap_or(1);
        s
    }

    /// The `IfcOwnerHistory` of new entities.
    pub fn owner_history_id(&self) -> Id {
        self.owner_history
    }

    /// Next id this writer will use.
    pub fn next_id(&self) -> Id {
        self.next
    }

    /// Write the relationships, close the file and return the summary.
    pub fn finish(mut self) -> Result<Summary> {
        self.write_relationships()?;
        write!(self.w, "ENDSEC;\nEND-ISO-10303-21;\n")?;
        self.w.flush()?;
        if let Some((tmp, target)) = self.commit.take() {
            atomic::commit(tmp.path(), &target).map_err(|e| Error::new(ErrorKind::Io, format!("cannot write {}: {e}", target.display())))?;
        }
        let mut s = std::mem::take(&mut self.summary);
        s.entities = self.next - 1;
        Ok(s)
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Writer<Vec<u8>> {
    /// Take what was written so far (appending writers write to memory).
    pub fn drain(&mut self) -> Result<Vec<u8>> {
        self.w.flush()?;
        Ok(std::mem::take(self.w.get_mut()))
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) fn cube() -> (Vec<f64>, Vec<u32>) {
        let p = vec![0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 1., 1., 0., 1., 1., 1., 1., 0., 1., 1.];
        let i = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        (p, i)
    }

    pub(crate) fn opts(schema: Schema) -> Options {
        Options { schema, timestamp: Some(1_798_761_600), seed: Some("test".into()), file_name: "t.ifc".into(), ..Options::default() }
    }

    pub(crate) fn write(schema: Schema, f: impl FnOnce(&mut Writer<&mut Vec<u8>>)) -> String {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, opts(schema)).unwrap();
        f(&mut w);
        w.finish().unwrap();
        String::from_utf8(buf).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::write;
    use crate::Schema;

    #[test]
    fn header_and_structure() {
        let s = write(Schema::Ifc4, |_| {});
        assert!(s.starts_with("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [ReferenceView_V1.2]'),'2;1');\nFILE_NAME('t.ifc','2027-01-01T00:00:00'"), "{s}");
        assert!(s.contains("FILE_SCHEMA(('IFC4'));"));
        assert!(s.contains("IFCPROJECT('"));
        assert!(s.contains("IFCSITE('"));
        assert!(s.contains("IFCBUILDING('"));
        assert!(s.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"));
        assert_eq!(s.matches("IFCRELAGGREGATES").count(), 2);
        // deterministic with a seed
        assert_eq!(s, write(Schema::Ifc4, |_| {}));
    }
}
