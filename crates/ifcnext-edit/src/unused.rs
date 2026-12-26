//! `remove_unused`: takes out the geometry that no object uses.

use crate::edits::without_refs;
use crate::overlay::Operation;
use crate::{raw, Editor, Result};
use ifcnext::{FxMap, Value};
use ifcnext_write::schema::tables::{self, Tables};
use std::collections::{BTreeMap, HashSet};

/// What goes when nothing leads to it. Everything else in a file stays, and so does what it refers to.
const GEOMETRY: &[&str] = &[
    "IFCREPRESENTATIONITEM", "IFCREPRESENTATION", "IFCPRODUCTDEFINITIONSHAPE", "IFCREPRESENTATIONMAP", "IFCPROFILEDEF", "IFCOBJECTPLACEMENT",
    // how it looks
    "IFCPRESENTATIONITEM", "IFCPRESENTATIONSTYLE", "IFCPRESENTATIONSTYLEASSIGNMENT", "IFCCOLOURSPECIFICATION", "IFCSURFACESTYLESHADING",
];

/// What says something about a piece of geometry, and the attribute that names it: it does not keep that piece, and goes with it.
const ABOUT: &[(&str, &str)] = &[("IFCSTYLEDITEM", "Item"), ("IFCSHAPEASPECT", "PartOfProductDefinitionShape"), ("IFCINDEXEDCOLOURMAP", "MappedTo"), ("IFCTEXTURECOORDINATE", "MappedTo")];

const LAYER: &str = "IFCPRESENTATIONLAYERASSIGNMENT";
/// AssignedItems
const LAYER_ITEMS: usize = 2;

/// What [`Editor::remove_unused`] took out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unused {
    /// The number of entities.
    pub removed: usize,
    /// How many of each type.
    pub types: BTreeMap<String, usize>,
}

/// How [`Editor::remove_unused`] treats the entities of a type.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// It stays, and keeps what it refers to.
    Root,
    /// It stays when something that stays refers to it.
    Geometry,
    /// It stays when the geometry at this argument does.
    About(usize),
    /// It loses the items that go.
    Layer,
}

fn part_of(ty: &str, schema: &Tables) -> Part {
    if schema.is_a(ty, LAYER) {
        return Part::Layer;
    }
    let about = ABOUT.iter().find(|(sup, _)| schema.is_a(ty, sup)).and_then(|(_, attribute)| schema.position(ty, attribute));
    match about {
        Some(at) => Part::About(at),
        None if GEOMETRY.iter().any(|sup| schema.is_a(ty, sup)) => Part::Geometry,
        None => Part::Root,
    }
}

impl Editor {
    /// Remove the shapes, profiles, placements and styles that no object of the file uses, such as
    /// those of deleted elements. Objects, types, materials and properties stay, used or not.
    pub fn remove_unused(&mut self) -> Result<Unused> {
        self.atomic(Operation::Edit, |ed| ed.remove_unused_unguarded())
    }

    fn remove_unused_unguarded(&mut self) -> Result<Unused> {
        let schema = tables::of(&self.schema());
        let mut may_go: Vec<(String, Vec<u64>)> = vec![];
        let mut layers = vec![];
        let mut todo: Vec<u64> = vec![];
        // geometry → what is said about it
        let mut about: FxMap<u64, Vec<u64>> = FxMap::default();
        for ty in self.type_names() {
            let ids = self.ids_of(&ty);
            match part_of(&ty, schema) {
                Part::Root => {
                    todo.extend(ids);
                    continue;
                }
                Part::Layer => {
                    layers.extend(ids);
                    continue;
                }
                Part::Geometry => {}
                Part::About(at) => {
                    for &id in &ids {
                        match self.args(id)?.get(at).and_then(Value::as_ref) {
                            Some(target) => about.entry(target).or_default().push(id),
                            // the style of a material has no item: its representation keeps it
                            None if schema.is_a(&ty, "IFCSTYLEDITEM") => {}
                            None => todo.push(id),
                        }
                    }
                }
            }
            may_go.push((ty, ids));
        }
        let mut stays: HashSet<u64> = todo.iter().copied().collect();
        self.reach(todo, &about, &mut stays);
        // a layer that keeps an item keeps its styles
        for &layer in &layers {
            let args = self.args(layer)?;
            let items = args.get(LAYER_ITEMS).map(Value::as_refs).unwrap_or_default();
            if items.is_empty() || items.iter().any(|i| stays.contains(i)) {
                let mut styles = vec![];
                raw::each_reference(self.type_and_args(layer).expect("exists").1, |r| styles.push(r));
                styles.retain(|r| !items.contains(r) && stays.insert(*r));
                self.reach(styles, &about, &mut stays);
            }
        }
        let mut out = Unused::default();
        let mut gone: HashSet<u64> = HashSet::new();
        for (ty, mut ids) in may_go {
            ids.retain(|id| !stays.contains(id));
            if !ids.is_empty() {
                out.removed += ids.len();
                out.types.insert(ty, ids.len());
                gone.extend(ids);
            }
        }
        for layer in layers {
            let Some((ty, args)) = self.type_and_args(layer) else { continue };
            let mut hit = false;
            raw::each_reference(args, |r| hit |= gone.contains(&r));
            if !hit {
                continue;
            }
            match without_refs(args, &gone)? {
                Some(args) => self.put_args(layer, args)?,
                None => {
                    *out.types.entry(ty.to_string()).or_default() += 1;
                    out.removed += 1;
                    self.remove(layer);
                }
            }
        }
        for id in gone {
            self.remove(id);
        }
        Ok(out)
    }

    /// Add to `stays` all that `todo` leads to.
    fn reach(&self, mut todo: Vec<u64>, about: &FxMap<u64, Vec<u64>>, stays: &mut HashSet<u64>) {
        while let Some(id) = todo.pop() {
            let mut reach = |target: u64| {
                if stays.insert(target) {
                    todo.push(target);
                }
            };
            if let Some((_, args)) = self.type_and_args(id) {
                raw::each_reference(args, &mut reach);
            }
            about.get(&id).into_iter().flatten().copied().for_each(reach);
        }
    }
}
