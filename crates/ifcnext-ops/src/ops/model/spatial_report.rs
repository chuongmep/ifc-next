//! What a storey or container query cannot see: objects without one, shared storey
//! names, and doors or windows on another storey than their host.

use crate::OpResult;
use ifcnext::query::{StoreyMismatch, Query};
use ifcnext::Model;
use serde_json::{json, Value as Json};

/// For a query whose filters read `storey` or `container`: `{"fields",
/// "candidates", "unassigned", "duplicate_storeys": [{"name","count"}]}` (the
/// objects that pass the other filters, how many of them have no storey /
/// container, so that no filter on those fields can match them, and storey
/// names several storeys share or none has), with a storey filter also
/// `"host_mismatch": n, "host_mismatches": [{"id","name","storey","host",
/// "host_name","host_storey"}]` (the doors, windows, ... not on the storey of
/// the element whose opening they fill; the first [`HOST_LISTED`]), and
/// plain-language warnings.
pub(super) fn spatial_report(m: &Model, q: &Query) -> OpResult<Option<(Json, Vec<String>)>> {
    let Some(c) = q.spatial_coverage(m)? else { return Ok(None) };
    let mut w = Vec::new();
    if c.unassigned > 0 {
        let f = c.fields.join(" / ");
        w.push(format!(
            "{} of the {} spaces and elements that pass the other filters have no {f} ({NO_PATH}), so no {f} filter can match them and they are not in this answer; list them with where=[\"!{}?\"]",
            c.unassigned, c.candidates, c.fields[0],
        ));
    }
    w.extend(storey_name_warnings(&c.duplicate_storeys));
    w.extend(host_warnings(&c.storey_mismatches, true));
    let mut spatial = json!({
        "fields": c.fields,
        "candidates": c.candidates,
        "unassigned": c.unassigned,
        "duplicate_storeys": c.duplicate_storeys.iter().map(|(n, k)| json!({"name": n, "count": k})).collect::<Vec<_>>(),
    });
    if c.fields.iter().any(|f| f == "storey") {
        spatial["host_mismatch"] = json!(c.storey_mismatches.len());
        spatial["host_mismatches"] = c.storey_mismatches.iter().take(HOST_LISTED).map(|h| json!({"id": h.id, "name": h.name, "storey": h.storey, "host": h.host, "host_name": h.host_name, "host_storey": h.host_storey})).collect();
    }
    Ok(Some((spatial, w)))
}

/// Host mismatches listed in a reply (all are counted).
const HOST_LISTED: usize = 20;

/// Notes on elements filling an opening of a host on another storey; `listed`:
/// the reply carries them in `spatial.host_mismatches`.
pub(super) fn host_warnings(hs: &[StoreyMismatch], listed: bool) -> Vec<String> {
    let n = |k: usize| if k == 1 { "1 element".to_string() } else { format!("{k} elements") };
    let see = if listed { "; see spatial.host_mismatches" } else { "; a count with where=[\"storey=...\"] lists them" };
    let name = |id: u64, n: &Option<String>| match n {
        Some(n) => format!("#{id} {n:?}"),
        None => format!("#{id}"),
    };
    let on = |s: &str| if s.is_empty() { "an unnamed storey".to_string() } else { format!("{s:?}") };
    let mut w = Vec::new();
    let other: Vec<&StoreyMismatch> = hs.iter().filter(|h| h.storey.is_some()).collect();
    if let Some(h) = other.first() {
        w.push(format!(
            "{} that {} an opening {} on another storey than the element the opening is in (e.g. {} is on {}, its host {} on {}): the storey in the model may be wrong, so a storey count may be off{see}",
            n(other.len()),
            if other.len() == 1 { "fills" } else { "fill" },
            if other.len() == 1 { "is" } else { "are" }, name(h.id, &h.name), on(h.storey.as_deref().unwrap_or_default()), name(h.host, &h.host_name), on(&h.host_storey),
        ));
    }
    let none: Vec<&StoreyMismatch> = hs.iter().filter(|h| h.storey.is_none()).collect();
    if let Some(h) = none.first() {
        w.push(format!(
            "{} on no storey {} an opening in an element that is on one (e.g. {} in {} on {}): {} probably {} on the host's storey{see}",
            n(none.len()),
            if none.len() == 1 { "fills" } else { "fill" }, name(h.id, &h.name), name(h.host, &h.host_name), on(&h.host_storey),
            if none.len() == 1 { "it" } else { "they" },
            if none.len() == 1 { "belongs" } else { "belong" },
        ));
    }
    w
}

/// Why an object has no storey / container.
pub(super) const NO_PATH: &str = "no IfcRelContainedInSpatialStructure / IfcRelAggregates / IfcRelNests path to a named one";

/// Notes on storey names several storeys share (or none has).
pub(super) fn storey_name_warnings(dups: &[(String, usize)]) -> Vec<String> {
    let mut w = Vec::new();
    for (name, n) in dups {
        if name.is_empty() {
            let (s, v) = if *n == 1 { ("storey has", "it") } else { ("storeys have", "them") };
            w.push(format!("{n} {s} no name: elements on {v} have no storey value"));
        } else {
            w.push(format!("{n} storeys are named {name:?}: a storey filter matches them together"));
        }
    }
    w
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::query::{count, group};
    use super::*;

    /// Doors on "Level 3": two contained there (in two storeys sharing the
    /// name), one only filling an opening of a wall on it, one on an unnamed
    /// storey. D2 and D4 also fill openings in that wall, which is on the
    /// first "Level 3".
    pub(in crate::ops::model) fn doors() -> Model {
        let data = "\
#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);
#2=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'Level 3',$,$,$,$,$,.ELEMENT.,6000.);
#3=IFCBUILDINGSTOREY('2aS3BCk291UvhgP2a6eflL',$,'level 3',$,$,$,$,$,.ELEMENT.,6000.);
#4=IFCBUILDINGSTOREY('3aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,.ELEMENT.,9000.);
#5=IFCRELAGGREGATES('4aS3BCk291UvhgP2a6eflL',$,$,$,#1,(#2,#3,#4));
#10=IFCDOOR('5aS3BCk291UvhgP2a6eflL',$,'D1',$,$,$,$,$,2100.,900.,$,$,$);
#11=IFCDOOR('6aS3BCk291UvhgP2a6eflL',$,'D2',$,$,$,$,$,2100.,900.,$,$,$);
#12=IFCDOOR('7aS3BCk291UvhgP2a6eflL',$,'D3',$,$,$,$,$,2100.,900.,$,$,$);
#13=IFCDOOR('8aS3BCk291UvhgP2a6eflL',$,'D4',$,$,$,$,$,2100.,900.,$,$,$);
#20=IFCWALL('9aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#21=IFCOPENINGELEMENT('AaS3BCk291UvhgP2a6eflL',$,'O1',$,$,$,$,$,$);
#22=IFCRELVOIDSELEMENT('BaS3BCk291UvhgP2a6eflL',$,$,$,#20,#21);
#23=IFCRELFILLSELEMENT('CaS3BCk291UvhgP2a6eflL',$,$,$,#21,#12);
#24=IFCOPENINGELEMENT('GaS3BCk291UvhgP2a6eflL',$,'O2',$,$,$,$,$,$);
#25=IFCRELVOIDSELEMENT('HaS3BCk291UvhgP2a6eflL',$,$,$,#20,#24);
#26=IFCRELFILLSELEMENT('IaS3BCk291UvhgP2a6eflL',$,$,$,#24,#13);
#27=IFCOPENINGELEMENT('JaS3BCk291UvhgP2a6eflL',$,'O3',$,$,$,$,$,$);
#28=IFCRELVOIDSELEMENT('KaS3BCk291UvhgP2a6eflL',$,$,$,#20,#27);
#29=IFCRELFILLSELEMENT('LaS3BCk291UvhgP2a6eflL',$,$,$,#27,#11);
#30=IFCRELCONTAINEDINSPATIALSTRUCTURE('DaS3BCk291UvhgP2a6eflL',$,$,$,(#10,#20),#2);
#31=IFCRELCONTAINEDINSPATIALSTRUCTURE('EaS3BCk291UvhgP2a6eflL',$,$,$,(#11),#3);
#32=IFCRELCONTAINEDINSPATIALSTRUCTURE('FaS3BCk291UvhgP2a6eflL',$,$,$,(#13),#4);
";
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        Model::from_bytes(f.into_bytes()).unwrap()
    }

    #[test]
    fn storey_counts_report_what_they_cannot_see() {
        let m = doors();
        let r = count(&m, &json!({"types": ["IfcDoor"], "where": ["storey=Level 3"]})).unwrap();
        assert_eq!(r["count"], 2, "{r}");
        assert_eq!(
            r["spatial"],
            json!({
                "fields": ["storey"], "candidates": 4, "unassigned": 2,
                "duplicate_storeys": [{"name": "", "count": 1}, {"name": "Level 3", "count": 2}],
                // storeys compare as objects: "level 3" is not the wall's "Level 3"
                "host_mismatch": 3,
                "host_mismatches": [
                    {"id": 11, "name": "D2", "storey": "level 3", "host": 20, "host_name": "W1", "host_storey": "Level 3"},
                    {"id": 12, "name": "D3", "storey": null, "host": 20, "host_name": "W1", "host_storey": "Level 3"},
                    {"id": 13, "name": "D4", "storey": "", "host": 20, "host_name": "W1", "host_storey": "Level 3"},
                ],
            })
        );
        let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert_eq!(w.len(), 5, "{w:?}");
        assert!(w[0].starts_with("2 of the 4 spaces and elements that pass the other filters have no storey"), "{w:?}");
        assert!(w[1].contains("1 storey has no name"), "{w:?}");
        assert!(w[2].contains("2 storeys are named \"Level 3\""), "{w:?}");
        assert!(w[3].starts_with("2 elements that fill an opening are on another storey than the element the opening is in (e.g. #11 \"D2\" is on \"level 3\", its host #20 \"W1\" on \"Level 3\")"), "{w:?}");
        assert!(w[3].ends_with("see spatial.host_mismatches"), "{w:?}");
        assert!(w[4].starts_with("1 element on no storey fills an opening in an element that is on one (e.g. #12 \"D3\" in #20 \"W1\" on \"Level 3\"): it probably belongs"), "{w:?}");
        // the wall is on the storey: no warning about it, but the storey names still
        let r = count(&m, &json!({"types": ["IfcWall"], "where": ["storey=Level 3"]})).unwrap();
        assert_eq!((&r["count"], &r["spatial"]["unassigned"], r["warnings"].as_array().unwrap().len()), (&json!(1), &json!(0), 2));
        // no spatial filter: the reply is unchanged
        assert_eq!(count(&m, &json!({"types": ["IfcDoor"]})).unwrap(), json!({"count": 4}));
        assert_eq!(count(&m, &json!({"types": ["IfcDoor"], "where": ["name=D1"]})).unwrap(), json!({"count": 1}));
        // no types: the project, storeys and the opening are not "unassigned"
        assert_eq!(count(&m, &json!({"where": ["storey=Level 3"]})).unwrap()["spatial"]["candidates"], 5);
        // container filters do not mention storey names (D4's container is the unnamed storey)
        let r = count(&m, &json!({"types": ["IfcDoor"], "where": ["container~level"]})).unwrap();
        assert_eq!((&r["spatial"]["unassigned"], r["warnings"].as_array().unwrap().len()), (&json!(2), 1), "{r}");
    }

    #[test]
    fn storey_groups_report_what_they_cannot_see() {
        let m = doors();
        let r = group(&m, &json!({"types": ["IfcDoor"], "by": ["storey"]})).unwrap();
        let empty = r["rows"].as_array().unwrap().iter().find(|g| g["keys"] == json!([""])).unwrap();
        assert_eq!(empty["count"], 2);
        assert!(r.get("spatial").is_none(), "{r}");
        let w = r["warnings"].as_array().unwrap();
        assert_eq!(w.len(), 5, "{w:?}");
        assert!(w[0].as_str().unwrap().starts_with("2 of the 4 spaces and elements matched have no storey"), "{w:?}");
        // no spatial.host_mismatches here: the warning says how to get them
        assert!(w[3].as_str().unwrap().ends_with("a count with where=[\"storey=...\"] lists them"), "{w:?}");
        // with a storey filter too: one report, no repeated storey names or hosts
        // (and no empty-key row: the filter leaves only storeys named "Level 3")
        let r = group(&m, &json!({"types": ["IfcDoor"], "where": ["storey=Level 3"], "by": ["storey"]})).unwrap();
        assert_eq!((&r["spatial"]["unassigned"], &r["spatial"]["host_mismatch"]), (&json!(2), &json!(3)));
        assert_eq!(r["warnings"].as_array().unwrap().len(), 5, "{r}");
        // nothing to say: no warnings key
        let r = group(&m, &json!({"types": ["IfcWall"], "by": ["type"]})).unwrap();
        assert!(r.get("warnings").is_none(), "{r}");
    }
}
