//! Element queries for agents and data pipelines.
//!
//! Every IFC object (an entity with a GlobalId that is not a relationship or
//! a property definition) becomes a flat [`Record`]: built-in fields
//! (`id`, `type`, `guid`, `name`, `description`, `object_type`, `tag`,
//! `storey`, `container`, `type_name`, `material`, `classification`) plus every property
//! and quantity as `Pset.Property`. Records can be filtered (`--where`),
//! projected (`--select`) and grouped, and are produced in parallel
//! batches so memory stays bounded on huge files.
//!
//! In an IFC2X3 model, a type glob that names an IFC4 class IFC2X3 lacks
//! (`IfcDuctSegment`) also selects the generic occurrences typed for it
//! (`IfcFlowSegment` with `IfcDuctSegmentType`): see [`StandIns`].

mod coverage;
pub(crate) mod facts;
pub(crate) mod facts_later;
mod facts_make;
mod filter;
mod group;
mod index;
pub mod materials;
mod record;
mod stand_in;

pub use coverage::{duplicate_storey_names, storey_mismatches, StoreyMismatch, SpatialCoverage};
pub use filter::{wildcard, Filter, FilterOp};
pub use group::{group, GroupRow};
pub(crate) use index::{referenced_pairs, rel_pairs};
pub use index::{RecordBuilder, NeededFields};
pub(crate) use index::is_type_object;
pub use record::{Record, FieldValue, FIELDS};
pub use stand_in::StandIns;

use crate::{attr, Model, Result};
use rayon::prelude::*;

/// Entity types whose instances are objects: rooted (GlobalId first) and not
/// relationships or property definitions.
pub fn object_types(m: &Model) -> Vec<String> {
    const NOT_OBJECTS: &[&str] = &["IFCPROPERTYSET", "IFCELEMENTQUANTITY", "IFCPROPERTYSETTEMPLATE", "IFCPROPERTYTEMPLATE", "IFCSIMPLEPROPERTYTEMPLATE", "IFCCOMPLEXPROPERTYTEMPLATE"];
    m.type_counts()
        .into_iter()
        .filter(|(t, _)| !t.starts_with("IFCREL") && !NOT_OBJECTS.contains(t) && !t.starts_with("IFCPRE") && !t.ends_with("PROPERTIES"))
        .filter(|(t, _)| {
            // the first readable instance decides, unless only its GlobalId is broken
            let Some(a) = m.by_type(t).find_map(|e| e.args().ok()) else { return false };
            attr::has_global_id(&a)
                || (attr::looks_like_object(&a) && m.by_type(t).any(|e| e.args().is_ok_and(|a| attr::has_global_id(&a) || attr::looks_like_product(m, &a))))
        })
        .map(|(t, _)| t.to_string())
        .collect()
}

/// A query over objects.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// Type globs, case-insensitive (`IfcWall*`); empty = all object types.
    /// In an IFC2X3 model they also select the stand-ins of the IFC4 classes
    /// they match ([`Query::stand_ins`]).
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
    pub fn need(&self) -> NeededFields {
        match &self.select {
            None => NeededFields::all(),
            Some(sel) => NeededFields::for_fields(Some(sel.iter().map(String::as_str).chain(self.filters.iter().map(|f| f.field.as_str())))),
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

    /// The occurrences of an IFC2X3 model that the type globs select for an
    /// IFC4 class, besides the entity types of [`Query::resolve_types`] (an
    /// occurrence whose own class is selected is not one of them). Empty for
    /// other schemas and when `types` is empty.
    pub fn stand_ins(&self, m: &Model) -> StandIns {
        self.stand_ins_beside(m, &self.resolve_types(m))
    }

    fn stand_ins_beside(&self, m: &Model, types: &[String]) -> StandIns {
        let mut s = StandIns::find(m, &self.types);
        if !s.is_empty() {
            s.retain(|id| m.type_of(id).is_some_and(|t| !types.iter().any(|x| x == t)));
        }
        s
    }

    /// Number of matches; answered from the index alone when there are no
    /// filters.
    pub fn count(&self, m: &Model) -> Result<usize> {
        if self.filters.is_empty() {
            let types = self.resolve_types(m);
            let n: usize = types.iter().map(|t| m.count_of(t)).sum::<usize>() + self.stand_ins_beside(m, &types).len();
            return Ok(self.limit.map_or(n, |l| n.min(l)));
        }
        let mut q = self.clone();
        q.select = Some(vec!["id".into()]);
        if let Some(found) = facts::Found::of(m, &q) {
            return Ok(self.limit.map_or(found.len(), |l| found.len().min(l)));
        }
        q.run(m, |_| true)
    }

    /// The ids of the types asked for, in order (the filters not applied yet).
    fn candidates(&self, m: &Model) -> Vec<u64> {
        let types = self.resolve_types(m);
        let mut ids: Vec<u64> = types.iter().flat_map(|t| m.by_type(t).map(|e| e.id())).collect();
        ids.extend(self.stand_ins_beside(m, &types).ids());
        ids.par_sort_unstable();
        ids
    }

    /// Digest all matching records (the limit does not count) on every core:
    /// `add` takes the records of one stretch of the ids in, the digests come
    /// back in id order.
    fn digest<T: Default + Send>(&self, m: &Model, add: impl Fn(&mut T, &Record) + Sync) -> Vec<T> {
        const STRETCH: usize = 1 << 12;
        let ix = RecordBuilder::new(m, self.need()).comparable();
        self.candidates(m)
            .par_chunks(STRETCH)
            .map(|ids| {
                let mut digest = T::default();
                for r in ids.iter().filter_map(|&id| Some(ix.record(&m.get(id)?))).filter(|r| self.filters.iter().all(|f| f.matches(r))) {
                    add(&mut digest, &r);
                }
                digest
            })
            .collect()
    }

    /// Stream matching records in id order to `sink` (return `false` to
    /// stop). Records are built in parallel batches. Returns the number of
    /// records passed to `sink`.
    pub fn run(&self, m: &Model, mut sink: impl FnMut(&Record) -> bool) -> Result<usize> {
        let mut n = 0;
        self.run_batches(m, 1 << 16, |records| {
            records.iter().all(|r| {
                n += 1;
                sink(r)
            })
        })?;
        Ok(n)
    }

    /// As [`Query::run`], with up to `size` records at a time, for a `sink` that
    /// works on them in parallel. Returns the number of records passed to it.
    pub fn run_batches(&self, m: &Model, size: usize, mut sink: impl FnMut(&[Record]) -> bool) -> Result<usize> {
        let size = size.max(1);
        if let Some(found) = facts::Found::of(m, self) {
            return Ok(found.each(self.need(), self.limit, size, &mut sink));
        }
        let ix = RecordBuilder::new(m, self.need()).comparable();
        let mut n = 0;
        for chunk in self.candidates(m).chunks(size) {
            let mut recs: Vec<Record> = chunk
                .par_iter()
                .filter_map(|&id| {
                    let e = m.get(id)?;
                    let r = ix.record(&e);
                    self.filters.iter().all(|f| f.matches(&r)).then_some(r)
                })
                .collect();
            recs.truncate(self.limit.map_or(usize::MAX, |l| l - n));
            n += recs.len();
            if (!recs.is_empty() && !sink(&recs)) || self.limit == Some(n) {
                break;
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn model() -> Model {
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
#46=IFCMATERIAL('Steel',$,$);
#47=IFCRELASSOCIATESMATERIAL('KaS3BCk291UvhgP2a6eflL',$,$,$,(#30),#46);
#50=IFCCLASSIFICATION($,$,$,'Uniclass',$,$,$);
#51=IFCCLASSIFICATIONREFERENCE($,'21.10','Walls',#50,$,$);
#52=IFCCLASSIFICATIONREFERENCE($,'Ss_25','Wall systems',#50,$,$);
#53=IFCCLASSIFICATIONREFERENCE($,$,'Doors',#50,$,$);
#54=IFCRELASSOCIATESCLASSIFICATION('GaS3BCk291UvhgP2a6eflL',$,$,$,(#30),#51);
#55=IFCRELASSOCIATESCLASSIFICATION('HaS3BCk291UvhgP2a6eflL',$,$,$,(#11),#52);
#56=IFCRELASSOCIATESCLASSIFICATION('IaS3BCk291UvhgP2a6eflL',$,$,$,(#11),#51);
#57=IFCRELASSOCIATESCLASSIFICATION('JaS3BCk291UvhgP2a6eflL',$,$,$,(#12),#53);
"#;
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        Model::from_bytes(f.into_bytes()).unwrap()
    }

    pub(super) fn ids(m: &Model, q: &Query) -> Vec<u64> {
        let mut v = vec![];
        q.run(m, |r| {
            v.push(r.id);
            true
        })
        .unwrap();
        v
    }

    #[test]
    fn a_digest_sees_what_run_sees() {
        let m = model();
        let q = Query { filters: vec![Filter::parse("name~W").unwrap()], limit: Some(1), ..Query::default() };
        let found: Vec<Vec<u64>> = q.digest(&m, |v: &mut Vec<u64>, r| v.push(r.id));
        assert_eq!(found.concat(), ids(&m, &Query { limit: None, ..q }));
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
        let ix = RecordBuilder::new(&m, NeededFields::for_fields(Some(["id", "type"])));
        assert_eq!(ix.record(&m.get(10).unwrap()).get("name"), Some(&FieldValue::Null));
    }
}
