//! `set_map_position`: where the model stands on the map.

use crate::attr::{CONTEXT_TYPE, REL_DEFS, REL_OBJECTS, ROOT_NAME};
use crate::edits::rel_defs;
use crate::overlay::Operation;
use crate::{bail, raw, Editor, Error, Result};
use ifcnext::geom::Kernel;
use ifcnext::Value;
use ifcnext_write::step;
use serde_json::{json, Value as Json};

/// The place of a model on the map, as `info` gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// The coordinate reference system, e.g. `EPSG:25832`.
    pub crs: String,
    /// The east coordinate of the origin of the model, in metres.
    pub east: f64,
    /// Its north coordinate.
    pub north: f64,
    /// Its height.
    pub height: f64,
    /// The angle from east to the x axis of the model, counter-clockwise, in degrees.
    pub rotation: f64,
}

/// What gives the place: the entities of IFC4 and later.
const OPERATIONS: &[&str] = &["IFCMAPCONVERSION", "IFCMAPCONVERSIONSCALED", "IFCRIGIDOPERATION"];
/// IfcCoordinateOperation: SourceCRS, TargetCRS.
const SOURCE: usize = 0;
const TARGET: usize = 1;
/// IfcProjectedCRS.MapUnit, its last attribute.
const MAP_UNIT: usize = 6;
/// The property sets buildingSMART proposed for IFC2X3.
const CONVERSION_SET: &str = "ePSet_MapConversion";
const CRS_SET: &str = "ePSet_ProjectedCRS";

impl Editor {
    /// Say where the model is on the map, in place of what the file said. IFC4 and later get an
    /// `IfcMapConversion`, IFC2X3 the property sets `ePSet_MapConversion` and
    /// `ePSet_ProjectedCRS` of the site. No coordinate of the model changes.
    /// Returns the ids of what holds it.
    pub fn set_map_position(&mut self, place: &Place) -> Result<Vec<u64>> {
        if place.crs.trim().is_empty() {
            bail!("the coordinate reference system needs a name, such as \"EPSG:25832\"");
        }
        if ![place.east, place.north, place.height, place.rotation].iter().all(|x| x.is_finite()) {
            bail!("east, north, height and rotation must be finite numbers");
        }
        self.atomic(Operation::Edit, |ed| if ed.ifc2x3() { ed.map_property_sets(place) } else { ed.map_conversion(place) })
    }

    fn map_conversion(&mut self, place: &Place) -> Result<Vec<u64>> {
        let old: Vec<u64> = OPERATIONS.iter().flat_map(|t| self.ids_of(t)).collect();
        // (one for plans has to say the same)
        let mut contexts = vec![];
        for &id in &old {
            let source = self.args(id)?.get(SOURCE).and_then(Value::as_ref).ok_or_else(|| Error::refused(format!("#{id} has no source context")))?;
            contexts.push((source, Some(id)));
        }
        if contexts.is_empty() {
            let all = self.ids_of("IFCGEOMETRICREPRESENTATIONCONTEXT");
            let model = all.iter().copied().find(|&c| self.str_arg(c, CONTEXT_TYPE).is_some_and(|t| t.eq_ignore_ascii_case("Model")));
            contexts.push((model.or(all.first().copied()).ok_or_else(|| Error::refused("the file has no geometric representation context"))?, None));
        }
        let crs = self.projected_crs(place, old.first().copied())?;
        let (x, y) = x_axis(place);
        let numbers = [place.east, place.north, place.height, x, y, self.model_unit()].map(step::real).join(",");
        Ok(contexts
            .into_iter()
            .map(|(context, id)| {
                let args = format!("(#{context},#{crs},{numbers})");
                match id {
                    Some(id) => {
                        self.put(id, "IFCMAPCONVERSION", args);
                        id
                    }
                    None => self.add("IFCMAPCONVERSION", args),
                }
            })
            .collect())
    }

    /// The `IfcProjectedCRS` of `place` in metres: the one that `operation` had, or a new one.
    fn projected_crs(&mut self, place: &Place, operation: Option<u64>) -> Result<u64> {
        let metre = match self.ids_of("IFCSIUNIT").into_iter().find(|&u| self.type_and_args(u).is_some_and(|(_, a)| is_metre(a))) {
            Some(u) => u,
            None => self.add("IFCSIUNIT", "(*,.LENGTHUNIT.,$,.METRE.)"),
        };
        let old = operation.and_then(|o| self.args(o).ok()?.get(TARGET)?.as_ref());
        let same = old.is_some_and(|c| self.type_of(c) == Some("IFCPROJECTEDCRS") && self.str_arg(c, 0).as_deref() == Some(&place.crs));
        if let Some(id) = old.filter(|_| same) {
            // its datum and projection still hold
            let args = raw::set_arg(self.type_and_args(id).expect("exists").1, MAP_UNIT, &format!("#{metre}"))?;
            self.put_args(id, args.into_bytes())?;
            return Ok(id);
        }
        let args = format!("({},$,$,$,$,$,#{metre})", step::string(&place.crs));
        let Some(id) = old else { return Ok(self.add("IFCPROJECTEDCRS", args)) };
        self.put(id, "IFCPROJECTEDCRS", args);
        // the description of the old system
        for text in self.ids_of("IFCWELLKNOWNTEXT") {
            if self.args(text)?.iter().any(|v| v.as_ref() == Some(id)) {
                self.remove(text);
            }
        }
        Ok(id)
    }

    fn map_property_sets(&mut self, place: &Place) -> Result<Vec<u64>> {
        let mut owners = self.owners_of_set(CONVERSION_SET)?;
        if owners.is_empty() {
            owners.push(*self.ids_of("IFCSITE").first().ok_or_else(|| Error::refused("the file has no IfcSite: IFC2X3 keeps the place on the map there"))?);
        }
        let (x, y) = x_axis(place);
        let typed = |ty: &str, value: Json| json!({"type": ty, "value": value});
        let own = |list: Vec<(&str, Json)>| list.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Vec<_>>();
        let conversion = own(vec![
            ("TargetCRS", typed("IfcLabel", json!(place.crs))),
            ("Eastings", typed("IfcLengthMeasure", json!(place.east))),
            ("Northings", typed("IfcLengthMeasure", json!(place.north))),
            ("OrthogonalHeight", typed("IfcLengthMeasure", json!(place.height))),
            ("XAxisAbscissa", typed("IfcReal", json!(x))),
            ("XAxisOrdinate", typed("IfcReal", json!(y))),
            ("Scale", typed("IfcReal", json!(self.model_unit()))),
        ]);
        let crs = own(vec![("Name", typed("IfcLabel", json!(place.crs))), ("MapUnit", typed("IfcIdentifier", json!("METRE")))]);
        let mut sets = vec![];
        for owner in owners {
            sets.push(self.set_properties(owner, CONVERSION_SET, &conversion)?.0);
            self.set_properties(owner, CRS_SET, &crs)?;
        }
        Ok(sets)
    }

    /// The objects that have a property set of this name.
    fn owners_of_set(&self, name: &str) -> Result<Vec<u64>> {
        let sets: Vec<u64> = self.ids_of("IFCPROPERTYSET").into_iter().filter(|&s| self.str_arg(s, ROOT_NAME).as_deref() == Some(name)).collect();
        let mut owners = vec![];
        if !sets.is_empty() {
            for rel in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let a = self.args(rel)?;
                if rel_defs(a.get(REL_DEFS)).iter().any(|d| sets.contains(d)) {
                    owners.extend(a.get(REL_OBJECTS).map(Value::as_refs).unwrap_or_default());
                }
            }
        }
        Ok(owners)
    }

    /// Metres in one length unit of the model.
    fn model_unit(&self) -> f64 {
        Kernel::units(self.model()).0
    }
}

/// XAxisAbscissa and XAxisOrdinate; a quarter turn gives 0 and 1, not 6E-17 and 1.
fn x_axis(place: &Place) -> (f64, f64) {
    let (sin, cos) = place.rotation.to_radians().sin_cos();
    let clean = |v: f64| (v * 1e15).round() / 1e15 + 0.0;
    (clean(cos), clean(sin))
}

/// Whether these are the arguments of the `IfcSIUnit` metre.
fn is_metre(args: &[u8]) -> bool {
    raw::split(args).is_ok_and(|a| a.len() == 4 && a[1].eq_ignore_ascii_case(b".LENGTHUNIT.") && a[2] == b"$" && a[3].eq_ignore_ascii_case(b".METRE."))
}
