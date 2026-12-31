//! Storeys, materials, types, elements, openings and their fillings.

use super::{Role, Storey, Writer};
use crate::schema::tables::Attr;
use crate::schema::{self, Def, Schema, Slot};
use crate::{step, ElementDef, Id, OpeningDef, Placement, PropValue, Result, Rgba, StoreyDef, TypeDef};
use std::fmt::Write as _;
use std::io::Write;

const PROXY_TYPE: &str = "IFCBUILDINGELEMENTPROXYTYPE";

impl<W: Write> Writer<W> {
    /// Add a storey (its placement is at Z = elevation).
    pub fn add_storey(&mut self, s: &StoreyDef) -> Result<Id> {
        if !s.elevation.is_finite() {
            bail!("storey elevation is not finite");
        }
        if self.building_placement == 0 {
            bail!("the file has no building to add a storey to");
        }
        let local = Placement::at([0.0, 0.0, s.elevation]);
        let frame = self.building_frame.compose(&local)?;
        self.check_sets(&s.psets, &[])?;
        let g = self.guid_for(s.guid.as_deref(), s.key.as_deref())?;
        let ax = self.axis3(&local)?;
        let pl = self.write_entity(&format!("IFCLOCALPLACEMENT(#{},#{ax})", self.building_placement))?;
        let id = self.write_entity(&format!(
            "IFCBUILDINGSTOREY('{g}',#{},{},$,$,#{pl},$,{},.ELEMENT.,{})",
            self.owner_history,
            step::string(&s.name),
            step::opt_string(s.long_name.as_deref()),
            step::real(s.elevation)
        ))?;
        self.storeys.push(Storey { id, placement: pl, frame, elements: vec![], spaces: vec![], existing: false });
        self.summary.storeys += 1;
        for p in &s.psets {
            self.add_pset(id, p)?;
        }
        Ok(id)
    }

    /// Add a material, optionally coloured (the colour is used for elements
    /// associated with it whose geometry has no colour of its own).
    pub fn add_material(&mut self, name: &str, color: Option<Rgba>, category: Option<&str>) -> Result<Id> {
        let id = if self.ifc4() {
            self.write_entity(&format!("IFCMATERIAL({},$,{})", step::string(name), step::opt_string(category)))?
        } else {
            self.write_entity(&format!("IFCMATERIAL({})", step::string(name)))?
        };
        if let Some(c) = color {
            let s = self.style(c)?;
            let si = self.write_entity(&format!("IFCSTYLEDITEM($,(#{s}),$)"))?;
            let sr = self.write_entity(&format!("IFCSTYLEDREPRESENTATION(#{},$,$,(#{si}))", self.body_context))?;
            self.write_entity(&format!("IFCMATERIALDEFINITIONREPRESENTATION($,$,(#{sr}),#{id})"))?;
        }
        self.materials.insert(id, (color, vec![]));
        self.summary.materials += 1;
        Ok(id)
    }

    /// Add an element type. Property sets are attached to the type and
    /// inherited by its occurrences.
    pub fn add_type(&mut self, t: &TypeDef) -> Result<Id> {
        let mut class = t.class.trim().to_string();
        for suffix in ["Type", "TYPE", "type", "Style", "STYLE"] {
            if class.len() > 3 + suffix.len() && class.ends_with(suffix) {
                class.truncate(class.len() - suffix.len());
                break;
            }
        }
        let (mut def, known) = schema::resolve(&class, self.opts.schema);
        if !known {
            let ty = def.ty.as_ref().map_or(PROXY_TYPE, |ty| ty.0);
            self.warn(format!("{}: written as {ty}", self.not_written(&t.class)));
        } else if def.ty.is_none() {
            self.warn(format!("{} has no type entity in {}: written as {PROXY_TYPE}", t.class, self.opts.schema.name()));
        }
        if def.ty.is_none() {
            def = schema::resolve("IfcBuildingElementProxy", self.opts.schema).0;
        }
        let (ent, slots) = def.ty.as_ref().expect("proxy has a type");
        // checked before anything is written, and before the GlobalId is
        // taken: a refused request can be repeated with the same key
        // (an external material is adopted by associate_material)
        self.adopt_external(t.material, Role::Material)?;
        self.check_sets(&t.psets, &[])?;
        let own = OwnValues::of(ent, slots, &t.attributes, self.opts.schema)?;
        let g = self.guid_for(t.guid.as_deref(), t.key.as_deref())?;
        let mut psets = vec![];
        for p in &t.psets {
            if let Some(id) = self.write_property_set(p)? {
                psets.push(id);
            }
        }
        let mut s = format!(
            "{ent}('{g}',#{},{},{},$,{},$,{}",
            self.owner_history,
            step::opt_string(t.name.as_deref()),
            step::opt_string(t.description.as_deref()),
            if psets.is_empty() { "$".into() } else { step::refs(&psets) },
            step::opt_string(t.tag.as_deref())
        );
        let (predefined_type, custom) = self.predefined_type(slots, t.predefined_type.as_deref());
        render_slots(&mut s, slots, |slot| match slot {
            Slot::ElemType => Some(step::opt_string(t.element_type.as_deref().or(custom))),
            Slot::Pt(_) => Some(step::enumeration(&predefined_type)),
            Slot::Own { attr, .. } => own.value(attr),
            _ => None,
        });
        s.push(')');
        self.warn_left_out(ent, &own);
        let id = self.write_entity(&s)?;
        self.types.insert(id, (ent, vec![]));
        if let Some(m) = t.material {
            self.associate_material(m, id)?;
        }
        self.summary.types += 1;
        self.summary.psets += psets.len() as u64;
        Ok(id)
    }

    fn associate_material(&mut self, m: Id, obj: Id) -> Result<()> {
        if !self.materials.contains_key(&m) && self.external(m, Role::Material)? {
            self.materials.insert(m, (None, vec![]));
        }
        match self.materials.get_mut(&m) {
            Some(e) => {
                e.1.push(obj);
                Ok(())
            }
            None => bail!("#{m} is not a material added to this writer"),
        }
    }

    /// Placement and world frame of the container of an element: `storey`,
    /// or the building.
    fn resolve_container(&self, storey: Option<Id>) -> Result<(Id, Placement)> {
        match storey {
            Some(s) => match self.storeys.iter().find(|x| x.id == s) {
                Some(st) => Ok((st.placement, st.frame)),
                None => bail!("#{s} is not a storey added to this writer"),
            },
            None if self.building_placement == 0 => bail!("the file has no building: give the element a storey"),
            None => Ok((self.building_placement, self.building_frame)),
        }
    }

    /// A type or material (`role`) given by id: `Some(id)` when it is not
    /// this writer's but one of the file appended to (to adopt once the
    /// request is accepted), `None` when it is this writer's or not given,
    /// an error when it is neither.
    fn adopt_external(&self, id: Option<Id>, role: Role) -> Result<Option<Id>> {
        let Some(id) = id else { return Ok(None) };
        let (ours, what) = match role {
            Role::Type => (self.types.contains_key(&id), "type"),
            Role::Material => (self.materials.contains_key(&id), "material"),
            Role::Target => (self.elements.contains(&id), "element"),
        };
        if ours {
            return Ok(None);
        }
        if !self.external(id, role)? {
            bail!("#{id} is not a {what} added to this writer");
        }
        Ok(Some(id))
    }

    /// Everything about an element that can be refused, checked without
    /// writing: the container, the type and material, the geometry items,
    /// the placement, the property and quantity sets and the GlobalId.
    fn plan_element(&self, el: &ElementDef) -> Result<ElementPlan> {
        let (parent_placement, frame) = self.resolve_container(el.storey)?;
        let new_type = self.adopt_external(el.type_id, Role::Type)?;
        let new_material = self.adopt_external(el.material, Role::Material)?;
        self.item_kinds(&el.items)?;
        // placement relative to the container (appending: already local)
        let relative = if self.append_from.is_some() { el.placement } else { el.placement.relative_to(&frame)? };
        relative.axes()?;
        self.check_sets(&el.psets, &el.quantities)?;
        if schema::is_space(&el.class) {
            if let Some((name, _)) = el.attributes.first() {
                bail!("a space takes no attributes by name (given {name:?}): use long_name, predefined_type or a property set");
            }
        } else {
            let def = self.occurrence(el).def;
            OwnValues::of(def.entity, &def.slots, &el.attributes, self.opts.schema)?;
        }
        self.check_guid(el.guid.as_deref(), el.key.as_deref())?;
        Ok(ElementPlan { parent_placement, frame, new_type, new_material, relative })
    }

    /// Check an element as [`Writer::add_element`] would, without writing
    /// anything. Run it before writing the geometry the element will use,
    /// so a refused request leaves nothing behind.
    pub fn check_element(&self, el: &ElementDef) -> Result<()> {
        self.plan_element(el).map(|_| ())
    }

    /// Add an element (or space). Returns its id, for [`Writer::add_pset`].
    pub fn add_element(&mut self, el: &ElementDef) -> Result<Id> {
        let ElementPlan { parent_placement, frame, new_type, new_material, relative } = self.plan_element(el)?;
        // checked before anything is written (and the GlobalId taken last)
        let guid = self.guid_for(el.guid.as_deref(), el.key.as_deref())?;
        if let Some(t) = new_type {
            self.types.insert(t, ("", vec![]));
        }
        if let Some(m) = new_material {
            self.materials.insert(m, (None, vec![]));
        }
        self.color_plain_items(el)?;
        let axes = self.axis3(&relative)?;
        let placement = self.write_entity(&format!("IFCLOCALPLACEMENT(#{parent_placement},#{axes})"))?;
        let shape = self.body_shape(&el.items)?;
        self.last_guid.clone_from(&guid);
        let product = ProductParts { guid, placement, shape };
        let id = if schema::is_space(&el.class) { self.write_space(el, &product)? } else { self.write_product(el, &product)? };
        self.elements.insert(id);
        self.element_containers.insert(id, (parent_placement, frame));
        if let Some(t) = el.type_id {
            self.types.get_mut(&t).expect("checked").1.push(id);
        }
        if let Some(m) = el.material {
            self.associate_material(m, id)?;
        }
        for p in &el.psets {
            self.add_pset(id, p)?;
        }
        for q in &el.quantities {
            self.add_quantities(id, q)?;
        }
        Ok(id)
    }

    /// Colour the items of `el` that have no colour of their own with that of
    /// the element, or else of its material.
    fn color_plain_items(&mut self, el: &ElementDef) -> Result<()> {
        let of_material = || el.material.and_then(|m| self.materials.get(&m)).and_then(|(color, _)| *color);
        let Some(color) = el.color.or_else(of_material) else { return Ok(()) };
        for &item in &el.items {
            self.style_item(item, color)?;
        }
        Ok(())
    }

    /// The start of a product's entity: its name and the arguments from
    /// GlobalId to Representation.
    fn product_head(&self, entity: &str, object_type: Option<&str>, el: &ElementDef, product: &ProductParts) -> String {
        format!(
            "{entity}('{}',#{},{},{},{},#{},{}",
            product.guid,
            self.owner_history,
            step::opt_string(el.name.as_deref()),
            step::opt_string(el.description.as_deref()),
            step::opt_string(object_type),
            product.placement,
            product.shape,
        )
    }

    /// The storey `id`, when the element is in one (else it is in the building).
    fn storey_mut(&mut self, id: Option<Id>) -> Option<&mut Storey> {
        let id = id?;
        self.storeys.iter_mut().find(|s| s.id == id)
    }

    /// Write `el` as an `IfcSpace` of its storey, or of the building.
    fn write_space(&mut self, el: &ElementDef, product: &ProductParts) -> Result<Id> {
        let (predefined_type, custom) = self.predefined_type(&[Slot::Pt("IFCSPACETYPEENUM")], el.predefined_type.as_deref().filter(|_| self.ifc4()));
        let mut s = self.product_head("IFCSPACE", el.object_type.as_deref().or(custom), el, product);
        let _ = write!(s, ",{},.ELEMENT.,", step::opt_string(el.long_name.as_deref()));
        if self.ifc4() {
            s.push_str(&step::enumeration(&predefined_type));
        } else {
            s.push_str(".INTERNAL.");
        }
        s.push_str(",$)");
        let id = self.write_entity(&s)?;
        match self.storey_mut(el.storey) {
            Some(storey) => storey.spaces.push(id),
            None => self.building_spaces.push(id),
        }
        self.spaces.insert(id);
        self.summary.spaces += 1;
        Ok(id)
    }

    /// The entity `el` is written as.
    fn occurrence(&self, el: &ElementDef) -> Occurrence {
        let (def, known) = schema::resolve(&el.class, self.opts.schema);
        let Some(own) = schema::needs_attributes(&el.class, self.opts.schema) else {
            return Occurrence { def, known, missing: vec![] };
        };
        let missing = own.missing(el.attributes.iter().map(|(name, _)| name.as_str()));
        if missing.is_empty() {
            Occurrence { def: own, known: true, missing }
        } else {
            Occurrence { def, known, missing }
        }
    }

    /// Why an element or type is not of `class` in the file.
    fn not_written(&self, class: &str) -> String {
        let schema = self.opts.schema;
        if schema::has(class, schema) {
            format!("{class:?} is a class of {}, but not one that ifcnext writes as an element", schema.name())
        } else {
            format!("{} has no class {class:?}", schema.name())
        }
    }

    fn warn_left_out(&mut self, entity: &str, own: &OwnValues) {
        if !own.left_out.is_empty() {
            self.warn(format!("{entity} has no {} in {}: not written", own.left_out.join(", "), self.opts.schema.name()));
        }
    }

    /// Write `el` as an element of its class (a proxy for an unknown one),
    /// contained in its storey, or in the building.
    fn write_product(&mut self, el: &ElementDef, product: &ProductParts) -> Result<Id> {
        let Occurrence { def, known, missing } = self.occurrence(el);
        let own = OwnValues::of(def.entity, &def.slots, &el.attributes, self.opts.schema)?;
        self.warn_left_out(def.entity, &own);
        if !missing.is_empty() {
            self.warn(format!("{} needs the attributes {} in {}: written as {} (ObjectType keeps the class)", el.class, missing.join(", "), self.opts.schema.name(), def.entity));
        } else if !known {
            self.warn(format!("{}: written as {} (ObjectType keeps the class)", self.not_written(&el.class), def.entity));
        }
        if let Some(needs) = schema::unmet_rule(def.entity, self.opts.schema) {
            let class = el.class.trim();
            // IfcWallStandardCase, IfcSlabElementedCase
            let suffix = ["standardcase", "elementedcase"].into_iter().find(|s| class.to_ascii_lowercase().ends_with(s)).map_or(0, str::len);
            let plain = &class[..class.len() - suffix];
            self.warn(format!("{} needs {needs}, which is not written, so the file breaks a rule of {}: {plain} has no such rule", class, self.opts.schema.name()));
        }
        // a class only the type object names (IfcDuctSegment in IFC2X3) needs one
        let kept = known && (el.type_id.is_some() || def.entity == schema::full_name(&el.class));
        let (predefined_type, custom) = self.predefined_type(&def.slots, el.predefined_type.as_deref().filter(|_| known));
        let object_type = el.object_type.as_deref().or(if kept { custom } else { Some(el.class.as_str()) });
        let mut s = self.product_head(def.entity, object_type, el, product);
        s.push(',');
        s.push_str(&step::opt_string(el.tag.as_deref()));
        render_slots(&mut s, &def.slots, |slot| match slot {
            Slot::Pt(_) => Some(step::enumeration(&predefined_type)),
            Slot::Height => el.overall_height.map(step::real),
            Slot::Width => el.overall_width.map(step::real),
            Slot::Own { attr, .. } => own.value(attr),
            _ => None,
        });
        s.push(')');
        let id = self.write_entity(&s)?;
        match self.storey_mut(el.storey) {
            Some(storey) => storey.elements.push(id),
            None => self.building_elements.push(id),
        }
        self.summary.elements += 1;
        Ok(id)
    }

    /// The PredefinedType to write in the `Pt` slot of `slots` for the value
    /// `given`. A value its enumeration does not have is written as
    /// `USERDEFINED` and returned as well, for the attribute that names it.
    fn predefined_type<'a>(&mut self, slots: &[Slot], given: Option<&'a str>) -> (String, Option<&'a str>) {
        let enumeration = slots.iter().find_map(|s| if let Slot::Pt(ty) = s { Some(*ty) } else { None });
        let (Some(ty), Some(given)) = (enumeration, given) else { return ("NOTDEFINED".into(), None) };
        match schema::enum_value(ty, given, self.opts.schema) {
            Ok(value) => (value, None),
            Err(values) => {
                self.warn(format!("{given:?} is not a predefined type of {} in {ty}: written as USERDEFINED (values: {})", self.opts.schema.name(), values.join(", ")));
                ("USERDEFINED".into(), Some(given))
            }
        }
    }

    fn check_not_space(&self, id: Id) -> Result<()> {
        if self.spaces.contains(&id) {
            bail!("#{id} is a space: only elements can have openings or fill them");
        }
        Ok(())
    }

    /// Cut an opening into `host` (an element added to this writer):
    /// `IfcOpeningElement` + `IfcRelVoidsElement`. Returns the opening id.
    pub fn add_opening(&mut self, host: Id, o: &OpeningDef) -> Result<Id> {
        let Some(&(parent_pl, frame)) = self.element_containers.get(&host) else {
            bail!("#{host} is not an element added to this writer")
        };
        self.check_not_space(host)?;
        if o.items.is_empty() {
            bail!("an opening needs geometry (the solid to cut)");
        }
        self.item_kinds(&o.items)?;
        let rel = if self.append_from.is_some() { o.placement } else { o.placement.relative_to(&frame)? };
        rel.axes()?;
        let g = self.guid_for(o.guid.as_deref(), o.key.as_deref())?;
        let shape = self.body_shape(&o.items)?;
        let ax = self.axis3(&rel)?;
        let pl = self.write_entity(&format!("IFCLOCALPLACEMENT(#{parent_pl},#{ax})"))?;
        let tail = if self.ifc4() { ",$,.OPENING.)" } else { ",$)" };
        let id = self.write_entity(&format!("IFCOPENINGELEMENT('{g}',#{},{},$,$,#{pl},{shape}{tail}", self.owner_history, step::opt_string(o.name.as_deref())))?;
        self.write_relationship("IFCRELVOIDSELEMENT", format!("#{host}"), format!("#{id}"))?;
        self.openings.insert(id);
        self.summary.openings += 1;
        Ok(id)
    }

    /// What [`Writer::add_opening`] would refuse about an opening's host
    /// (`None`: an element not written yet), its existing geometry `items`
    /// and its placement, checked without writing anything. Whether the
    /// opening has any geometry at all is left to the caller, which may
    /// still have new items to write.
    #[cfg(feature = "json")]
    pub(crate) fn check_opening_parts(&self, host: Option<Id>, items: &[Id], placement: &Placement) -> Result<()> {
        if let Some(host) = host {
            if !self.element_containers.contains_key(&host) {
                bail!("#{host} is not an element added to this writer");
            }
            self.check_not_space(host)?;
        }
        self.item_kinds(items)?;
        match host.and_then(|h| self.element_containers.get(&h)) {
            Some((_, frame)) if self.append_from.is_none() => placement.relative_to(frame)?.axes()?,
            _ => placement.axes()?,
        };
        Ok(())
    }

    /// Whether `id` is an element added to this writer (one an opening can
    /// be filled with).
    #[cfg(feature = "json")]
    pub(crate) fn is_element(&self, id: Id) -> bool {
        self.elements.contains(&id) && !self.spaces.contains(&id)
    }

    /// Fill an opening with an element (a door or window): `IfcRelFillsElement`.
    pub fn add_fill(&mut self, opening: Id, element: Id) -> Result<()> {
        if !self.openings.contains(&opening) {
            bail!("#{opening} is not an opening added to this writer");
        }
        if !self.elements.contains(&element) {
            bail!("#{element} is not an element added to this writer");
        }
        self.check_not_space(element)?;
        self.write_relationship("IFCRELFILLSELEMENT", format!("#{opening}"), format!("#{element}"))
    }
}

/// What [`Writer::plan_element`] resolved for an accepted element.
struct ElementPlan {
    parent_placement: Id,
    /// World placement of the container.
    frame: Placement,
    new_type: Option<Id>,
    new_material: Option<Id>,
    /// Placement relative to the container.
    relative: Placement,
}

/// What an element's entity refers to, already written.
struct ProductParts {
    guid: String,
    placement: Id,
    /// `#id` of the product definition shape, or `$`.
    shape: String,
}

/// What an element is written as.
struct Occurrence {
    def: &'static Def,
    /// Whether the file keeps the class asked for.
    known: bool,
    /// The attributes the class asked for would need.
    missing: Vec<&'static str>,
}

/// The values given by name for the attributes only one class has.
struct OwnValues {
    /// Attribute name and STEP parameter.
    values: Vec<(&'static str, String)>,
    /// Names the entity does not have but another schema or class has.
    left_out: Vec<&'static str>,
}

impl OwnValues {
    /// Check the values `given` for `entity` and its `slots`.
    fn of(entity: &str, slots: &[Slot], given: &[(String, PropValue)], schema: Schema) -> Result<OwnValues> {
        let mut out = OwnValues { values: vec![], left_out: vec![] };
        for (name, value) in given {
            let own = slots.iter().find_map(|s| match s {
                Slot::Own { attr, .. } if attr.name.eq_ignore_ascii_case(name) => Some(attr),
                _ => None,
            });
            if let Some(attr) = own {
                if out.value(attr).is_some() {
                    bail!("attribute {name:?} is given twice");
                }
                out.values.push((attr.name, value.to_attribute(attr, schema)?));
            } else if let Some(field) = given_elsewhere(name, entity, slots, schema) {
                bail!("attribute {name:?} is given by {field}, not by attributes");
            } else if let Some(name) = schema::element_attribute(name) {
                out.left_out.push(name);
            } else {
                let names: Vec<&str> = slots.iter().filter_map(|s| if let Slot::Own { attr, .. } = s { Some(attr.name) } else { None }).collect();
                bail!("no element has the attribute {name:?} (of {entity} in {}: {})", schema.name(), if names.is_empty() { "none".into() } else { names.join(", ") });
            }
        }
        Ok(out)
    }

    fn value(&self, attr: &Attr) -> Option<String> {
        self.values.iter().find(|(name, _)| *name == attr.name).map(|(_, value)| value.clone())
    }
}

/// The field that gives the attribute `name` of `entity`, when one does.
fn given_elsewhere(name: &str, entity: &str, slots: &[Slot], schema: Schema) -> Option<&'static str> {
    const FIELDS: &[(&str, &str)] = &[
        ("GlobalId", "guid or key"),
        ("Name", "name"),
        ("Description", "description"),
        ("ObjectType", "object_type"),
        ("ObjectPlacement", "placement"),
        ("Representation", "the geometry"),
        ("Tag", "tag"),
        ("PredefinedType", "predefined_type"),
        ("ElementType", "element_type"),
        ("OverallHeight", "overall_height"),
        ("OverallWidth", "overall_width"),
        ("HasPropertySets", "psets"),
    ];
    if let Some((_, field)) = FIELDS.iter().find(|(attribute, _)| attribute.eq_ignore_ascii_case(name)) {
        return Some(field);
    }
    // the slots are the last attributes; IFC2X3 names some PredefinedType after the class (ShapeType, BarRole)
    let all = schema.tables().attributes(entity);
    let own = all.iter().rev().zip(slots.iter().rev());
    own.into_iter().any(|((_, a), slot)| matches!(slot, Slot::Pt(_)) && a.name.eq_ignore_ascii_case(name)).then_some("predefined_type")
}

/// Append `slots` to `s`, each after a comma, as `value` gives them; without
/// a value, what the slot has instead (`$` for most).
fn render_slots(s: &mut String, slots: &[Slot], value: impl Fn(&Slot) -> Option<String>) {
    for slot in slots {
        s.push(',');
        s.push_str(&match slot {
            Slot::Own { default: Some(default), .. } => value(slot).unwrap_or_else(|| default.to_string()),
            _ => value(slot).unwrap_or_else(|| "$".into()),
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::writer::testing::{cube, write};
    use crate::*;

    #[test]
    fn element_with_everything_ifc4() {
        let s = write(Schema::Ifc4, |w| {
            let l = w.add_storey(&StoreyDef { name: "L1".into(), elevation: 3.0, ..Default::default() }).unwrap();
            let m = w.add_material("Concrete", Some([0.5, 0.5, 0.5, 1.0]), None).unwrap();
            let t = w.add_type(&TypeDef { class: "IfcWallType".into(), name: Some("WT".into()), predefined_type: Some("solidwall".into()), ..Default::default() }).unwrap();
            let (p, i) = cube();
            let mesh = w.add_mesh(&Mesh { positions: &p, indices: &i, color: None }).unwrap();
            let e = w
                .add_element(&ElementDef {
                    class: "IfcWall".into(),
                    name: Some("W'1".into()),
                    key: Some("k1".into()),
                    storey: Some(l),
                    placement: Placement::at([1.0, 2.0, 3.0]),
                    items: vec![mesh],
                    type_id: Some(t),
                    material: Some(m),
                    psets: vec![PropertySet { name: "Pset_WallCommon".into(), properties: vec![("IsExternal".into(), PropValue::Bool(true)), ("Width".into(), PropValue::Typed("IfcLengthMeasure".into(), Box::new(PropValue::Integer(2))))] }],
                    quantities: vec![QuantitySet { name: "Qto".into(), quantities: vec![("NetVolume".into(), QuantityKind::Volume, 1.0)] }],
                    ..Default::default()
                })
                .unwrap();
            assert!(e > mesh);
        });
        assert!(s.contains(&format!("IFCWALL('{}',", guid::from_key("k1"))), "{s}");
        assert!(s.contains(",'W''1',$,$,"));
        assert!(s.contains(",.NOTDEFINED.);"));
        assert!(s.contains("IFCWALLTYPE("));
        assert!(s.contains(",.SOLIDWALL.);"));
        assert!(s.contains("IFCTRIANGULATEDFACESET(#"));
        assert!(s.contains(",$,.T.,((1,2,3),"), "closed cube, vertices renumbered in first-use order");
        assert!(s.contains("IFCBOOLEAN(.T.)"));
        assert!(s.contains("IFCLENGTHMEASURE(2.)"));
        assert!(s.contains("IFCQUANTITYVOLUME('NetVolume',$,$,1.,$)"));
        // element placed relative to the storey at z=3
        assert!(s.contains("IFCCARTESIANPOINT((1.,2.,0.))"));
        assert!(s.contains("IFCRELDEFINESBYTYPE("));
        assert!(s.contains("IFCRELASSOCIATESMATERIAL("));
        assert!(s.contains("IFCRELCONTAINEDINSPATIALSTRUCTURE("));
        assert!(s.contains("'Body','Tessellation'"));
        // material colour styles the mesh
        assert!(s.contains("IFCSTYLEDITEM(#"));
    }
}
