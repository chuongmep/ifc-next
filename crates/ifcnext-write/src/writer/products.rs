//! Storeys, materials, types, elements, openings and their fillings.

use super::{Role, Storey, Writer};
use crate::{schema, step, ElementDef, Id, OpeningDef, Placement, Result, Rgba, StoreyDef, TypeDef};
use std::fmt::Write as _;
use std::io::Write;

impl<W: Write> Writer<W> {
    /// Add a storey (its placement is at Z = elevation).
    pub fn add_storey(&mut self, s: &StoreyDef) -> Result<Id> {
        if !s.elevation.is_finite() {
            bail!("storey elevation is not finite");
        }
        if self.building_pl == 0 {
            bail!("the file has no building to add a storey to");
        }
        let local = Placement::at([0.0, 0.0, s.elevation]);
        let frame = self.building_frame.compose(&local)?;
        Self::check_sets(&s.psets, &[])?;
        let g = self.guid_for(s.guid.as_deref(), s.key.as_deref())?;
        let ax = self.axis3(&local)?;
        let pl = self.e(&format!("IFCLOCALPLACEMENT(#{},#{ax})", self.building_pl))?;
        let id = self.e(&format!(
            "IFCBUILDINGSTOREY('{g}',#{},{},$,$,#{pl},$,{},.ELEMENT.,{})",
            self.oh,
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
            self.e(&format!("IFCMATERIAL({},$,{})", step::string(name), step::opt_string(category)))?
        } else {
            self.e(&format!("IFCMATERIAL({})", step::string(name)))?
        };
        if let Some(c) = color {
            let s = self.style(c)?;
            let si = self.e(&format!("IFCSTYLEDITEM($,(#{s}),$)"))?;
            let sr = self.e(&format!("IFCSTYLEDREPRESENTATION(#{},$,$,(#{si}))", self.body))?;
            self.e(&format!("IFCMATERIALDEFINITIONREPRESENTATION($,$,(#{sr}),#{id})"))?;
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
            self.warn(format!("unknown class {:?}: written as a building element proxy type", t.class));
        }
        if def.ty.is_none() {
            self.warn(format!("{} has no type entity in {}: written as IfcBuildingElementProxyType", t.class, self.opts.schema.name()));
            def = schema::resolve("IfcBuildingElementProxy", self.opts.schema).0;
        }
        let (ent, slots) = def.ty.expect("proxy has a type");
        // checked before anything is written, and before the GlobalId is
        // taken: a refused request can be repeated with the same key
        if let Some(m) = t.material {
            if !self.materials.contains_key(&m) && !self.external(m, Role::Material)? {
                bail!("#{m} is not a material added to this writer");
            }
        }
        Self::check_sets(&t.psets, &[])?;
        let g = self.guid_for(t.guid.as_deref(), t.key.as_deref())?;
        let mut psets = vec![];
        for p in &t.psets {
            if let Some(id) = self.pset_entity(p)? {
                psets.push(id);
            }
        }
        let mut s = format!(
            "{ent}('{g}',#{},{},{},$,{},$,{}",
            self.oh,
            step::opt_string(t.name.as_deref()),
            step::opt_string(t.description.as_deref()),
            if psets.is_empty() { "$".into() } else { step::refs(&psets) },
            step::opt_string(t.tag.as_deref())
        );
        for slot in slots {
            s.push(',');
            s.push_str(&match slot {
                schema::Slot::ElemType => step::opt_string(t.element_type.as_deref()),
                schema::Slot::Pt => step::enumeration(t.predefined_type.as_deref().unwrap_or("NOTDEFINED")),
                schema::Slot::Lit(l) => l.to_string(),
                _ => "$".into(),
            });
        }
        s.push(')');
        let id = self.e(&s)?;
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

    /// Add an element (or space). Returns its id, for [`Writer::add_pset`].
    pub fn add_element(&mut self, el: &ElementDef) -> Result<Id> {
        let space = schema::is_space(&el.class);
        // container placement
        let (parent_pl, frame) = match el.storey {
            Some(s) => match self.storeys.iter().find(|x| x.id == s) {
                Some(st) => (st.placement, st.frame),
                None => bail!("#{s} is not a storey added to this writer"),
            },
            None if self.building_pl == 0 => bail!("the file has no building: give the element a storey"),
            None => (self.building_pl, self.building_frame),
        };
        let new_type = match el.type_id {
            Some(t) if !self.types.contains_key(&t) => {
                if !self.external(t, Role::Type)? {
                    bail!("#{t} is not a type added to this writer");
                }
                Some(t)
            }
            _ => None,
        };
        let new_material = match el.material {
            Some(m) if !self.materials.contains_key(&m) => {
                if !self.external(m, Role::Material)? {
                    bail!("#{m} is not a material added to this writer");
                }
                Some(m)
            }
            _ => None,
        };
        self.item_kinds(&el.items)?;
        // placement relative to the container (appending: already local)
        let rel = if self.first_id.is_some() { el.placement } else { el.placement.relative_to(&frame)? };
        Self::check_sets(&el.psets, &el.quantities)?;
        // checked before anything is written (and the GlobalId taken last)
        let g = self.guid_for(el.guid.as_deref(), el.key.as_deref())?;
        if let Some(t) = new_type {
            self.types.insert(t, ("", vec![]));
        }
        if let Some(m) = new_material {
            self.materials.insert(m, (None, vec![]));
        }
        // colour items that have none
        let color = el.color.or_else(|| el.material.and_then(|m| self.materials.get(&m).and_then(|x| x.0)));
        if let Some(c) = color {
            for &i in &el.items {
                self.style_item(i, c)?;
            }
        }
        let ax = self.axis3(&rel)?;
        let pl = self.e(&format!("IFCLOCALPLACEMENT(#{parent_pl},#{ax})"))?;
        let shape = self.body_shape(&el.items)?;
        self.last_guid.clone_from(&g);
        let head = |ent: &str, ot: Option<&str>, oh: Id| {
            format!(
                "{ent}('{g}',#{oh},{},{},{},#{pl},{shape}",
                step::opt_string(el.name.as_deref()),
                step::opt_string(el.description.as_deref()),
                step::opt_string(ot),
            )
        };
        let id = if space {
            let mut s = head("IFCSPACE", el.object_type.as_deref(), self.oh);
            let _ = write!(s, ",{},.ELEMENT.,", step::opt_string(el.long_name.as_deref()));
            if self.ifc4() {
                s.push_str(&step::enumeration(el.predefined_type.as_deref().unwrap_or("NOTDEFINED")));
            } else {
                s.push_str(".INTERNAL.");
            }
            s.push_str(",$)");
            let id = self.e(&s)?;
            match el.storey.and_then(|st| self.storeys.iter_mut().find(|x| x.id == st)) {
                Some(st) => st.spaces.push(id),
                None => self.building_spaces.push(id),
            }
            self.summary.spaces += 1;
            id
        } else {
            let (def, known) = schema::resolve(&el.class, self.opts.schema);
            if !known {
                self.warn(format!("unknown class {:?}: written as IfcBuildingElementProxy (ObjectType keeps the class)", el.class));
            }
            let ot = if known { el.object_type.clone() } else { el.object_type.clone().or_else(|| Some(el.class.clone())) };
            let mut s = head(def.entity, ot.as_deref(), self.oh);
            s.push(',');
            s.push_str(&step::opt_string(el.tag.as_deref()));
            for slot in def.slots {
                s.push(',');
                s.push_str(&match slot {
                    schema::Slot::Pt => step::enumeration(if known { el.predefined_type.as_deref().unwrap_or("NOTDEFINED") } else { "NOTDEFINED" }),
                    schema::Slot::Height => el.overall_height.map(step::real).unwrap_or_else(|| "$".into()),
                    schema::Slot::Width => el.overall_width.map(step::real).unwrap_or_else(|| "$".into()),
                    schema::Slot::Lit(l) => l.to_string(),
                    _ => "$".into(),
                });
            }
            s.push(')');
            let id = self.e(&s)?;
            match el.storey.and_then(|st| self.storeys.iter_mut().find(|x| x.id == st)) {
                Some(st) => st.elements.push(id),
                None => self.building_elements.push(id),
            }
            self.summary.elements += 1;
            id
        };
        self.elements.insert(id);
        self.el_parent.insert(id, (parent_pl, frame));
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

    /// Cut an opening into `host` (an element added to this writer):
    /// `IfcOpeningElement` + `IfcRelVoidsElement`. Returns the opening id.
    pub fn add_opening(&mut self, host: Id, o: &OpeningDef) -> Result<Id> {
        let Some(&(parent_pl, frame)) = self.el_parent.get(&host) else {
            bail!("#{host} is not an element added to this writer")
        };
        if o.items.is_empty() {
            bail!("an opening needs geometry (the solid to cut)");
        }
        self.item_kinds(&o.items)?;
        let rel = if self.first_id.is_some() { o.placement } else { o.placement.relative_to(&frame)? };
        let g = self.guid_for(o.guid.as_deref(), o.key.as_deref())?;
        let shape = self.body_shape(&o.items)?;
        let ax = self.axis3(&rel)?;
        let pl = self.e(&format!("IFCLOCALPLACEMENT(#{parent_pl},#{ax})"))?;
        let tail = if self.ifc4() { ",$,.OPENING.)" } else { ",$)" };
        let id = self.e(&format!("IFCOPENINGELEMENT('{g}',#{},{},$,$,#{pl},{shape}{tail}", self.oh, step::opt_string(o.name.as_deref())))?;
        let g2 = self.new_guid();
        self.e(&format!("IFCRELVOIDSELEMENT('{g2}',#{},$,$,#{host},#{id})", self.oh))?;
        self.openings.insert(id);
        self.summary.openings += 1;
        Ok(id)
    }

    /// Fill an opening with an element (a door or window): `IfcRelFillsElement`.
    pub fn add_fill(&mut self, opening: Id, element: Id) -> Result<()> {
        if !self.openings.contains(&opening) {
            bail!("#{opening} is not an opening added to this writer");
        }
        if !self.elements.contains(&element) {
            bail!("#{element} is not an element added to this writer");
        }
        let g = self.new_guid();
        self.e(&format!("IFCRELFILLSELEMENT('{g}',#{},$,$,#{opening},#{element})", self.oh))?;
        Ok(())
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
