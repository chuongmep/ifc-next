//! Relationships: written by [`Writer::finish`], or handed over by
//! appending writers ([`Writer::take_relations`]).

use super::Writer;
use crate::{layout, step, Id, Relations, Result};
use std::io::Write;

impl<W: Write> Writer<W> {

    /// Appending writers: the relationships gathered so far (they are then
    /// forgotten, so each one is handed over once), and the summary.
    pub fn take_relations(&mut self) -> Relations {
        let mut r = Relations::default();
        let new_storeys: Vec<Id> = self.storeys.iter().filter(|s| !s.existing).map(|s| s.id).collect();
        let mut sub = new_storeys;
        sub.append(&mut self.building_spaces);
        if !sub.is_empty() {
            r.aggregates.push((self.building, sub));
        }
        if !self.building_elements.is_empty() {
            r.contained.push((self.building, std::mem::take(&mut self.building_elements)));
        }
        for s in self.storeys.iter_mut() {
            s.existing = true;
            if !s.spaces.is_empty() {
                r.aggregates.push((s.id, std::mem::take(&mut s.spaces)));
            }
            if !s.elements.is_empty() {
                r.contained.push((s.id, std::mem::take(&mut s.elements)));
            }
        }
        let mut types: Vec<(Id, Vec<Id>)> = self.types.iter_mut().map(|(k, v)| (*k, std::mem::take(&mut v.1))).filter(|t| !t.1.is_empty()).collect();
        types.sort();
        r.types = types;
        let mut mats: Vec<(Id, Vec<Id>)> = self.materials.iter_mut().map(|(k, v)| (*k, std::mem::take(&mut v.1))).filter(|m| !m.1.is_empty()).collect();
        mats.sort();
        r.materials = mats;
        r
    }

    /// A relationship `ent` between `a` and `b` (STEP text), with a new GlobalId.
    pub(super) fn write_relationship(&mut self, ent: &str, a: String, b: String) -> Result<()> {
        let g = self.new_guid();
        self.write_entity(&format!("{ent}{}", layout::relationship(&g, &format!("#{}", self.owner_history), &a, &b)))?;
        Ok(())
    }

    pub(super) fn write_relationships(&mut self) -> Result<()> {
        let (project, site, building) = (self.project, self.site, self.building);
        self.write_relationship("IFCRELAGGREGATES", format!("#{project}"), format!("(#{site})"))?;
        self.write_relationship("IFCRELAGGREGATES", format!("#{site}"), format!("(#{building})"))?;
        let mut sub: Vec<Id> = self.storeys.iter().map(|s| s.id).collect();
        sub.extend(self.building_spaces.iter().copied());
        if !sub.is_empty() {
            self.write_relationship("IFCRELAGGREGATES", format!("#{building}"), step::refs(&sub))?;
        }
        if !self.building_elements.is_empty() {
            let els = std::mem::take(&mut self.building_elements);
            self.write_relationship("IFCRELCONTAINEDINSPATIALSTRUCTURE", step::refs(&els), format!("#{building}"))?;
        }
        let storeys = std::mem::take(&mut self.storeys);
        for s in &storeys {
            if !s.spaces.is_empty() {
                self.write_relationship("IFCRELAGGREGATES", format!("#{}", s.id), step::refs(&s.spaces))?;
            }
            if !s.elements.is_empty() {
                self.write_relationship("IFCRELCONTAINEDINSPATIALSTRUCTURE", step::refs(&s.elements), format!("#{}", s.id))?;
            }
        }
        let mut types: Vec<(Id, Vec<Id>)> = self.types.drain().map(|(k, v)| (k, v.1)).filter(|t| !t.1.is_empty()).collect();
        types.sort();
        for (t, occ) in types {
            self.write_relationship("IFCRELDEFINESBYTYPE", step::refs(&occ), format!("#{t}"))?;
        }
        let mut mats: Vec<(Id, Vec<Id>)> = self.materials.drain().map(|(k, v)| (k, v.1)).filter(|m| !m.1.is_empty()).collect();
        mats.sort();
        for (m, objs) in mats {
            self.write_relationship("IFCRELASSOCIATESMATERIAL", step::refs(&objs), format!("#{m}"))?;
        }
        Ok(())
    }
}
