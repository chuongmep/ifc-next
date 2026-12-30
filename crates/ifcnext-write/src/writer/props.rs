//! Property and quantity sets.

use super::{Role, Writer};
use crate::{layout, step, Id, PropertySet, QuantitySet, Result};
use std::io::Write;

impl<W: Write> Writer<W> {
    /// Property and quantity sets that cannot be written (bad value types,
    /// non-finite quantities): refused before anything is written.
    pub(super) fn check_sets(&self, psets: &[PropertySet], quantities: &[QuantitySet]) -> Result<()> {
        for p in psets {
            for (name, v) in &p.properties {
                v.to_step_in(self.opts.schema).map_err(|e| e.within(format!("property {name:?} of {:?}", p.name)))?;
            }
        }
        for q in quantities {
            for (name, kind, v) in &q.quantities {
                if !v.is_finite() {
                    bail!("quantity {name:?} is not finite");
                }
                layout::quantity_value(kind.entity(), *v, self.opts.schema).map_err(|e| e.within(format!("quantity {name:?} of {:?}", q.name)))?;
            }
        }
        Ok(())
    }

    pub(super) fn check_target(&self, target: Id) -> Result<()> {
        if target != 0 && (self.elements.contains(&target) || self.storeys.iter().any(|s| s.id == target) || target == self.building || target == self.site || target == self.project || self.external(target, Role::Target)?) {
            Ok(())
        } else {
            bail!("#{target} is not an element, storey, building, site or project of this writer")
        }
    }

    /// Properties without the relationship; `None` for an empty set.
    pub(super) fn write_property_set(&mut self, p: &PropertySet) -> Result<Option<Id>> {
        let mut props = Vec::with_capacity(p.properties.len());
        for (name, v) in &p.properties {
            let v = v.to_step_in(self.opts.schema)?;
            props.push(self.write_entity(&format!("IFCPROPERTYSINGLEVALUE{}", layout::property_single_value(name, &v)))?);
        }
        if props.is_empty() {
            return Ok(None);
        }
        let g = self.new_guid();
        Ok(Some(self.write_entity(&format!("IFCPROPERTYSET{}", layout::property_set(&g, &format!("#{}", self.owner_history), &p.name, &step::refs(&props))))?))
    }

    pub(super) fn attach_set(&mut self, target: Id, def: Id) -> Result<()> {
        self.write_relationship("IFCRELDEFINESBYPROPERTIES", format!("(#{target})"), format!("#{def}"))
    }

    /// Attach a property set to an element (or storey / building / site /
    /// project). Empty sets are skipped (`Ok(None)`).
    pub fn add_pset(&mut self, target: Id, p: &PropertySet) -> Result<Option<Id>> {
        self.check_target(target)?;
        self.check_sets(std::slice::from_ref(p), &[])?;
        let Some(id) = self.write_property_set(p)? else { return Ok(None) };
        self.attach_set(target, id)?;
        self.summary.psets += 1;
        Ok(Some(id))
    }

    /// Attach a quantity set (`IfcElementQuantity`).
    pub fn add_quantities(&mut self, target: Id, q: &QuantitySet) -> Result<Option<Id>> {
        self.check_target(target)?;
        self.check_sets(&[], std::slice::from_ref(q))?;
        let mut qs = Vec::with_capacity(q.quantities.len());
        for (name, kind, v) in &q.quantities {
            if *v < 0.0 {
                self.warn(format!("quantity {name:?} of {:?} is {v}: IFC has no quantity below 0", q.name));
            }
            let value = layout::quantity_value(kind.entity(), *v, self.opts.schema)?;
            qs.push(self.write_entity(&format!("{}{}", kind.entity(), layout::quantity(name, &value, self.opts.schema)))?);
        }
        if qs.is_empty() {
            return Ok(None);
        }
        let g = self.new_guid();
        let id = self.write_entity(&format!("IFCELEMENTQUANTITY{}", layout::element_quantity(&g, &format!("#{}", self.owner_history), &q.name, &step::refs(&qs))))?;
        self.attach_set(target, id)?;
        self.summary.psets += 1;
        Ok(Some(id))
    }
}
