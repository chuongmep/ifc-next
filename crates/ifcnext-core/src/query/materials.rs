//! Material takeoff: what every element is made of, and how much of it.
//!
//! The volume of an element is split over the layers of its material by their
//! thickness, over its constituents by their fraction (or by the widths or
//! volumes that its quantities give for them), and belongs whole to a single
//! material. When the file does not say how to split it, it is not guessed.

use super::index::{NeededFields, RecordBuilder};
use super::record::{FieldValue, Record};
use super::Query;
use crate::geom::{Kernel, Settings};
use crate::units::{own_unit, si_scale, Units};
use crate::{attr, FxMap, FxSet, Model, Result, Value};
use rayon::prelude::*;

/// What a [`Part`] is in the material of its element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartKind {
    /// The whole element is of this material, or it is one of an `IfcMaterialList`.
    Material,
    /// `IfcMaterialLayer`.
    Layer,
    /// `IfcMaterialProfile`.
    Profile,
    /// `IfcMaterialConstituent`.
    Constituent,
}

impl PartKind {
    /// `material`, `layer`, `profile` or `constituent`.
    pub fn as_str(self) -> &'static str {
        match self {
            PartKind::Material => "material",
            PartKind::Layer => "layer",
            PartKind::Profile => "profile",
            PartKind::Constituent => "constituent",
        }
    }
}

/// A part of the material of an element.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// What it is.
    pub kind: PartKind,
    /// Name of the layer, profile or constituent.
    pub name: Option<String>,
    /// Id of the `IfcMaterial`; `None` for a layer without one, such as an air gap.
    pub material: Option<u64>,
    /// Metres, of a layer.
    pub thickness: Option<f64>,
    /// Share of the volume of the element, 0 to 1; `None` when the file does not say.
    pub share: Option<f64>,
}

/// Where the volume of an element comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeSource {
    /// `NetVolume` of a quantity set.
    Stated,
    /// The volume of its shape.
    Shape,
}

/// One element of a [`Takeoff`].
#[derive(Clone, Debug)]
pub struct ElementMaterial {
    /// Its record with `id`, `guid`, `type`, `name`, `storey` and `type_name`.
    pub record: Record,
    /// Its layers, profiles, constituents or materials; none without a material.
    pub parts: Vec<Part>,
    /// m³.
    pub volume: Option<f64>,
    /// Where `volume` comes from.
    pub source: Option<VolumeSource>,
    /// It is made of other elements that have a volume: it has none here, not to count it twice.
    pub counted_in_parts: bool,
}

/// An `IfcMaterial`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Material {
    /// `Name`.
    pub name: Option<String>,
    /// `Category` (IFC4), such as `concrete`.
    pub category: Option<String>,
    /// kg/m³, from its properties.
    pub density: Option<f64>,
}

/// Elements with their materials ([`takeoff`]).
#[derive(Clone, Debug, Default)]
pub struct Takeoff {
    /// In id order.
    pub elements: Vec<ElementMaterial>,
    /// The materials that the parts name, by id.
    pub materials: FxMap<u64, Material>,
}

/// The materials of the elements that `q` selects (its `select` does not count). Openings, spaces and
/// types are not elements here. With `shapes`, the volume of an element that states none is that of its shape.
pub fn takeoff(m: &Model, q: &Query, shapes: bool) -> Result<Takeoff> {
    let units = Units::of(m);
    let volume_unit = units.si_scale("VOLUMEUNIT").map_or(1.0, |s| s.factor);
    let index = RecordBuilder::new(m, NeededFields { material: true, ..NeededFields::default() });
    let length_unit = Kernel::units(m).0;
    let mut q = q.clone();
    q.select = Some(["guid", "name", "storey", "type_name", "props"].map(String::from).to_vec());
    let mut elements = Vec::new();
    q.run_batches(m, 1 << 14, |records| {
        elements.par_extend(records.par_iter().filter(|r| is_element(m, r.id, &index)).map(|r| {
            let parts = index.material_of(r.id).map(|id| parts_of(m, id, length_unit, r)).unwrap_or_default();
            let volume = stated_volume(r).map(|v| v * volume_unit);
            let record = Record { id: r.id, fields: r.fields.clone(), props: vec![] };
            ElementMaterial { record, parts, volume, source: volume.map(|_| VolumeSource::Stated), counted_in_parts: false }
        }));
        true
    })?;
    if shapes {
        measure(m, &mut elements);
    }
    leave_out_wholes(m, &mut elements);
    let ids: FxSet<u64> = elements.iter().flat_map(|e| e.parts.iter().filter_map(|p| p.material)).collect();
    let mut materials: FxMap<u64, Material> = ids.into_iter().map(|id| (id, material(m, id))).collect();
    densities(m, &units, &mut materials);
    Ok(Takeoff { elements, materials })
}

/// A physical occurrence that has a shape, or a material: an assembly may have no shape of its own.
fn is_element(m: &Model, id: u64, index: &RecordBuilder) -> bool {
    let shaped = || m.args(id).is_ok_and(|a| a.get(attr::REPRESENTATION).and_then(|v| v.as_ref()).and_then(|r| m.type_of(r)).is_some_and(crate::common::is_product_shape));
    m.type_of(id).is_some_and(|ty| crate::types::is_physical(ty) && !super::is_type_object(ty)) && (index.material_of(id).is_some() || shaped())
}

/// The `NetVolume` that the quantities of a record state, in the unit of the project;
/// 0 counts as none.
pub fn stated_volume(r: &Record) -> Option<f64> {
    net_volume(r).filter(|v| *v > 0.0)
}

/// The number that a record has as `NetVolume`.
pub fn net_volume(r: &Record) -> Option<f64> {
    let volumes = || r.props.iter().filter(|(_, name, _)| name.eq_ignore_ascii_case("NetVolume"));
    let standard = volumes().find(|(set, ..)| set.starts_with("Qto_")).or_else(|| volumes().next());
    standard.and_then(|(_, _, v)| v.as_num()).filter(|v| v.is_finite())
}

/// Fewest segments of a full circle where its volume counts: a polygon with 24 covers 1.1 %
/// less than its circle, which a pipe lost; one with 96 covers 0.07 % less.
const SEGMENTS: usize = 96;

/// The volumes of the shapes of the elements that state none.
fn measure(m: &Model, elements: &mut [ElementMaterial]) {
    if elements.iter().all(|e| e.volume.is_some()) {
        return;
    }
    let kernel = Kernel::new(m, Settings { segments: SEGMENTS, ..Settings::default() });
    let scale = Kernel::units(m).0.powi(3);
    elements.par_iter_mut().filter(|e| e.volume.is_none()).for_each(|e| {
        let shape = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kernel.shape(e.record.id)));
        let Ok(Ok(Some(shape))) = shape else { return };
        if let Some(volume) = shape.solid_volume().map(|v| v * scale).filter(|v| v.is_finite() && *v > 0.0) {
            (e.volume, e.source) = (Some(volume), Some(VolumeSource::Shape));
        }
    });
}

/// A whole whose parts have volumes does not count beside them.
fn leave_out_wholes(m: &Model, elements: &mut [ElementMaterial]) {
    let with_volume: FxSet<u64> = elements.iter().filter(|e| e.volume.is_some()).map(|e| e.record.id).collect();
    let wholes: FxSet<u64> = super::index::rel_pairs(m, attr::AGGREGATES).into_iter().filter(|(part, _)| with_volume.contains(part)).map(|(_, whole)| whole).collect();
    for e in elements.iter_mut().filter(|e| e.volume.is_some() && wholes.contains(&e.record.id)) {
        (e.volume, e.source, e.counted_in_parts) = (None, None, true);
    }
}

fn text(a: &[Value], i: usize) -> Option<String> {
    attr::text(a, i).filter(|s| !s.trim().is_empty())
}

fn material(m: &Model, id: u64) -> Material {
    let a = m.args(id).unwrap_or_default();
    Material { name: text(&a, attr::MATERIAL_NAME), category: text(&a, attr::MATERIAL_CATEGORY), density: None }
}

/// The parts of the material selection `id` of the element `r`.
fn parts_of(m: &Model, id: u64, length_unit: f64, r: &Record) -> Vec<Part> {
    let Some(ty) = m.type_of(id) else { return vec![] };
    let Ok(a) = m.args(id) else { return vec![] };
    let refs = |i: usize| a.get(i).map(|v| v.as_refs()).unwrap_or_default();
    let mut parts = match ty {
        "IFCMATERIALLAYERSETUSAGE" | "IFCMATERIALPROFILESETUSAGE" | "IFCMATERIALPROFILESETUSAGETAPERING" => {
            // the set it uses, never another usage
            return match a.get(attr::MATERIAL_USAGE_SET).and_then(|v| v.as_ref()) {
                Some(set) if m.type_of(set).is_some_and(|t| t.ends_with("SET")) => parts_of(m, set, length_unit, r),
                _ => vec![],
            };
        }
        "IFCMATERIAL" => vec![Part { kind: PartKind::Material, name: None, material: Some(id), thickness: None, share: None }],
        "IFCMATERIALLIST" => refs(attr::MATERIAL_LAYERS).into_iter().map(|id| Part { kind: PartKind::Material, name: None, material: Some(id), thickness: None, share: None }).collect(),
        "IFCMATERIALLAYERSET" => refs(attr::MATERIAL_LAYERS).into_iter().filter_map(|id| layer(m, id, length_unit)).collect(),
        "IFCMATERIALLAYER" | "IFCMATERIALLAYERWITHOFFSETS" => layer(m, id, length_unit).into_iter().collect(),
        "IFCMATERIALPROFILESET" => refs(attr::MATERIAL_SET_ITEMS).into_iter().filter_map(|id| named_part(m, id, PartKind::Profile)).collect(),
        "IFCMATERIALPROFILE" | "IFCMATERIALPROFILEWITHOFFSETS" => named_part(m, id, PartKind::Profile).into_iter().collect(),
        "IFCMATERIALCONSTITUENTSET" => refs(attr::MATERIAL_SET_ITEMS).into_iter().filter_map(|id| named_part(m, id, PartKind::Constituent)).collect(),
        "IFCMATERIALCONSTITUENT" => named_part(m, id, PartKind::Constituent).into_iter().collect(),
        _ => vec![],
    };
    set_shares(&mut parts, r);
    parts
}

fn layer(m: &Model, id: u64, length_unit: f64) -> Option<Part> {
    let a = m.args(id).ok()?;
    let thickness = a.get(attr::LAYER_THICKNESS).and_then(|v| v.as_f64()).map(|t| t * length_unit);
    Some(Part { kind: PartKind::Layer, name: text(&a, attr::LAYER_NAME), material: a.get(attr::MATERIAL_LAYER_MATERIAL).and_then(|v| v.as_ref()), thickness, share: None })
}

fn named_part(m: &Model, id: u64, kind: PartKind) -> Option<Part> {
    let a = m.args(id).ok()?;
    let share = (kind == PartKind::Constituent).then(|| a.get(attr::CONSTITUENT_FRACTION).and_then(|v| v.as_f64())).flatten();
    Some(Part { kind, name: text(&a, attr::MATERIAL_NAME), material: a.get(attr::MATERIAL_PART_MATERIAL).and_then(|v| v.as_ref()), thickness: None, share })
}

/// How the volume is split over the parts, as far as the file says.
fn set_shares(parts: &mut [Part], r: &Record) {
    if let [one] = parts {
        one.share = Some(1.0);
        return;
    }
    let fractions: Option<Vec<f64>> = parts.iter().map(|p| p.share).collect();
    let weights = fractions
        .filter(|f| (f.iter().sum::<f64>() - 1.0).abs() < 0.01)
        .or_else(|| parts.iter().map(|p| p.thickness).collect())
        .or_else(|| ["NetVolume", "Volume", "GrossVolume", "Width"].iter().find_map(|q| parts.iter().map(|p| quantity_of(r, p.name.as_deref()?, q)).collect()));
    let whole: f64 = weights.iter().flatten().sum();
    let split = weights.filter(|w| whole > 0.0 && whole.is_finite() && w.iter().all(|w| *w >= 0.0));
    for (i, p) in parts.iter_mut().enumerate() {
        p.share = split.as_ref().map(|w| w[i] / whole);
    }
}

/// A quantity that the element gives for its part `name` (an `IfcPhysicalComplexQuantity`).
fn quantity_of(r: &Record, name: &str, quantity: &str) -> Option<f64> {
    let (_, _, value) = r.props.iter().find(|(_, p, _)| p.rsplit_once(": ").is_some_and(|(n, q)| n == name && q.eq_ignore_ascii_case(quantity)))?;
    match value {
        FieldValue::Num(n) => Some(*n),
        _ => None,
    }
}

/// `MassDensity` of the materials, from their property sets (IFC4) or their
/// general properties (IFC2X3).
fn densities(m: &Model, units: &Units, materials: &mut FxMap<u64, Material>) {
    let project = units.si_scale("MASSDENSITYUNIT").map_or(1.0, |s| s.factor);
    let mut set = |id: Option<u64>, density: Option<f64>| {
        if let (Some(material), Some(density)) = (id.and_then(|id| materials.get_mut(&id)), density.filter(|d| *d > 0.0)) {
            material.density.get_or_insert(density);
        }
    };
    // IfcGeneralMaterialProperties(Material, MolecularWeight, Porosity, MassDensity)
    for e in m.by_type("IFCGENERALMATERIALPROPERTIES") {
        let Ok(a) = e.args() else { continue };
        set(a.first().and_then(|v| v.as_ref()), a.get(3).and_then(|v| v.as_f64()).map(|d| d * project));
    }
    // IfcMaterialProperties(Name, Description, Properties, Material)
    for e in m.by_type("IFCMATERIALPROPERTIES") {
        let Ok(a) = e.args() else { continue };
        let density = a.get(2).map(|v| v.as_refs()).unwrap_or_default().into_iter().find_map(|p| {
            let (ty, pa) = (m.type_of(p)?, m.args(p).ok()?);
            if ty != "IFCPROPERTYSINGLEVALUE" || attr::text(&pa, attr::PROP_NAME)? != "MassDensity" {
                return None;
            }
            let own = own_unit(m, ty, &pa).and_then(|u| si_scale(m, u)).map_or(project, |s| s.factor);
            Some(pa.get(attr::PROP_VALUE)?.as_f64()? * own)
        });
        set(a.get(3).and_then(|v| v.as_ref()), density);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall of 5 x 0.3 x 3 m in a millimetre model, with `lines` added.
    fn takeoff_of(lines: &str) -> Takeoff {
        let data = "#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#2=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);\n#3=IFCUNITASSIGNMENT((#1,#2));\n\
#4=IFCCARTESIANPOINT((0.,0.,0.));\n#5=IFCAXIS2PLACEMENT3D(#4,$,$);\n#6=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#5,$);\n\
#7=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#6),#3);\n#8=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,5000.,300.);\n#9=IFCDIRECTION((0.,0.,1.));\n\
#10=IFCEXTRUDEDAREASOLID(#8,#5,#9,3000.);\n#11=IFCSHAPEREPRESENTATION(#6,'Body','SweptSolid',(#10));\n#12=IFCPRODUCTDEFINITIONSHAPE($,$,(#11));\n\
#13=IFCLOCALPLACEMENT($,#5);\n#14=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'W',$,$,#13,#12,$,$);\n\
#20=IFCMATERIAL('Brick',$,'masonry');\n#21=IFCMATERIAL('Wool',$,'insulation');\n";
        let f = format!("ISO-10303-21;\nHEADER;FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}{lines}ENDSEC;\nEND-ISO-10303-21;\n");
        takeoff(&Model::from_bytes(f.into_bytes()).unwrap(), &Query::default(), true).unwrap()
    }

    fn shares(t: &Takeoff) -> Vec<Option<f64>> {
        t.elements[0].parts.iter().map(|p| p.share.map(|s| (s * 1e6).round() / 1e6)).collect()
    }

    const OF_WALL: &str = "IFCRELASSOCIATESMATERIAL('2aS3BCk291UvhgP2a6eflL',$,$,$,(#14)";

    #[test]
    fn layers_share_by_thickness_and_an_air_gap_has_no_material() {
        let t = takeoff_of(&format!("#30=IFCMATERIALLAYER(#20,100.,$,'Outer',$,$,$);\n#31=IFCMATERIALLAYER($,50.,.T.,'Gap',$,$,$);\n#32=IFCMATERIALLAYER(#20,150.,$,'Inner',$,$,$);\n\
#33=IFCMATERIALLAYERSET((#30,#31,#32),'Set',$);\n#34=IFCMATERIALLAYERSETUSAGE(#33,.AXIS2.,.POSITIVE.,0.,$);\n#35={OF_WALL},#34);\n"));
        assert_eq!(t.elements.len(), 1);
        assert_eq!((t.elements[0].volume.map(|v| (v * 1e6).round() / 1e6), t.elements[0].source), (Some(4.5), Some(VolumeSource::Shape)));
        assert_eq!(shares(&t), [Some(0.333333), Some(0.166667), Some(0.5)]);
        let p = &t.elements[0].parts;
        assert_eq!((p[1].material, p[1].name.as_deref(), p[1].thickness), (None, Some("Gap"), Some(0.05)));
        assert_eq!((p[0].material, p[2].material), (Some(20), Some(20)), "both layers of one material are kept");
        assert_eq!(t.materials[&20], Material { name: Some("Brick".into()), category: Some("masonry".into()), density: None });
    }

    #[test]
    fn constituents_share_by_fraction_or_by_their_quantities() {
        let set = |f: &str| format!("#30=IFCMATERIALCONSTITUENT('Core',$,#20,{f},$);\n#31=IFCMATERIALCONSTITUENT('Cover',$,#21,{f},$);\n#32=IFCMATERIALCONSTITUENTSET('S',$,(#30,#31));\n#33={OF_WALL},#32);\n");
        assert_eq!(shares(&takeoff_of(&set("0.5"))), [Some(0.5), Some(0.5)]);
        assert_eq!(shares(&takeoff_of(&set("0.7"))), [None, None], "fractions that are not a split");
        assert_eq!(shares(&takeoff_of(&set("$"))), [None, None], "not guessed");
        let widths = "#40=IFCQUANTITYLENGTH('Width',$,$,75.,$);\n#41=IFCPHYSICALCOMPLEXQUANTITY('Core',$,(#40),'layer',$,$);\n#42=IFCQUANTITYLENGTH('Width',$,$,225.,$);\n\
#43=IFCPHYSICALCOMPLEXQUANTITY('Cover',$,(#42),'layer',$,$);\n#44=IFCQUANTITYVOLUME('NetVolume',$,$,4.,$);\n#45=IFCELEMENTQUANTITY('3aS3BCk291UvhgP2a6eflL',$,'Qto_WallBaseQuantities',$,$,(#41,#43,#44));\n\
#46=IFCRELDEFINESBYPROPERTIES('4aS3BCk291UvhgP2a6eflL',$,$,$,(#14),#45);\n";
        let t = takeoff_of(&(set("$") + widths));
        assert_eq!(shares(&t), [Some(0.25), Some(0.75)], "the widths of the layers in the quantities, as Revit writes them");
        assert_eq!((t.elements[0].volume, t.elements[0].source), (Some(4.0), Some(VolumeSource::Stated)));
    }

    #[test]
    fn a_round_column_has_the_volume_of_its_circle() {
        let t = takeoff_of(
            "#30=IFCCIRCLEPROFILEDEF(.AREA.,$,$,50.);\n#31=IFCEXTRUDEDAREASOLID(#30,#5,#9,3000.);\n#32=IFCSHAPEREPRESENTATION(#6,'Body','SweptSolid',(#31));\n\
#33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));\n#34=IFCCOLUMN('3aS3BCk291UvhgP2a6eflL',$,'C',$,$,#13,#33,$,$);\n",
        );
        let volume = t.elements.iter().find(|e| e.record.id == 34).and_then(|e| e.volume).unwrap();
        let circle = std::f64::consts::PI * 0.05 * 0.05 * 3.0;
        assert!(volume < circle && volume > 0.999 * circle, "{volume} for {circle}");
    }

    #[test]
    fn lists_are_not_split_and_density_is_in_si() {
        let t = takeoff_of(&format!("#30=IFCMATERIALLIST((#20,#21));\n#31={OF_WALL},#30);\n#32=IFCPROPERTYSINGLEVALUE('MassDensity',$,IFCMASSDENSITYMEASURE(1800.),$);\n\
#33=IFCMATERIALPROPERTIES('Pset_MaterialCommon',$,(#32),#20);\n"));
        assert_eq!(shares(&t), [None, None]);
        assert_eq!((t.materials[&20].density, t.materials[&21].density), (Some(1800.0), None));
    }

    #[test]
    fn a_whole_does_not_count_beside_its_parts() {
        let t = takeoff_of(&format!("#30={OF_WALL},#20);\n#31=IFCCURTAINWALL('3aS3BCk291UvhgP2a6eflL',$,'C',$,$,#13,#12,$,$);\n\
#32=IFCRELAGGREGATES('4aS3BCk291UvhgP2a6eflL',$,$,$,#31,(#14));\n"));
        let whole = t.elements.iter().find(|e| e.record.id == 31).unwrap();
        assert!(whole.counted_in_parts && whole.volume.is_none());
    }
}
