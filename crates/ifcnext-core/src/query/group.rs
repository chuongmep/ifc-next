//! Counts and sums of matching records by key.

use super::record::{FieldValue, Record};
use super::Query;
use super::facts::Found;
use crate::{FxMap, Model, Result};

/// A group: key values, record count, sums.
pub type GroupRow = (Vec<String>, usize, Vec<f64>);

/// Sort group rows by descending count, then by key.
fn sort_groups(rows: &mut [GroupRow]) {
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

/// Group matching records by `keys`, counting them and summing the `sums` fields. Rows are sorted by descending count.
pub fn group(m: &Model, q: &Query, keys: &[String], sums: &[String]) -> Result<Vec<GroupRow>> {
    if q.filters.is_empty() && sums.is_empty() && q.limit.is_none() && keys.iter().all(|k| k == "type") && !keys.is_empty() && q.stand_ins(m).is_empty() {
        // straight from the index
        let mut rows: Vec<GroupRow> = q.resolve_types(m).into_iter().map(|t| (vec![t.clone(); keys.len()], m.count_of(&t), vec![])).filter(|r| r.1 > 0).collect();
        sort_groups(&mut rows);
        return Ok(rows);
    }
    let mut q = q.clone();
    let mut sel: Vec<String> = keys.to_vec();
    sel.extend(sums.iter().cloned());
    q.select = Some(sel);
    if q.limit.is_none() {
        if let Some(g) = Found::of(m, &q).and_then(|found| found.group(keys, sums)) {
            let mut rows: Vec<GroupRow> = g.into_iter().map(|(k, (c, s))| (k, c, s)).collect();
            sort_groups(&mut rows);
            return Ok(rows);
        }
    }
    let key_of = |r: &Record| -> Vec<String> { keys.iter().map(|f| r.get(f).map(FieldValue::to_text).unwrap_or_default()).collect() };
    let mut g: FxMap<Vec<String>, (usize, Vec<f64>)> = FxMap::default();
    if sums.is_empty() && q.limit.is_none() {
        // (sums stay on one thread: adding in another order rounds differently)
        for counts in q.digest(m, |g: &mut FxMap<Vec<String>, usize>, r| *g.entry(key_of(r)).or_insert(0) += 1) {
            for (k, n) in counts {
                g.entry(k).or_default().0 += n;
            }
        }
        let mut rows: Vec<GroupRow> = g.into_iter().map(|(k, (c, s))| (k, c, s)).collect();
        sort_groups(&mut rows);
        return Ok(rows);
    }
    q.run(m, |r| {
        let k = key_of(r);
        let e = g.entry(k).or_insert_with(|| (0, vec![0.0; sums.len()]));
        e.0 += 1;
        for (i, s) in sums.iter().enumerate() {
            e.1[i] += r.get(s).and_then(FieldValue::as_num).unwrap_or(0.0);
        }
        true
    })?;
    let mut rows: Vec<GroupRow> = g.into_iter().map(|(k, (c, s))| (k, c, s)).collect();
    sort_groups(&mut rows);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::tests::model;

    /// IFClite issue 11469: a quantity in mm² was added to others in m².
    #[test]
    fn values_with_a_unit_of_their_own_are_added_in_the_project_unit() {
        let build = |assigned: &str| {
            let walls: String = [("$", "10."), ("$", "5."), ("#4", "5."), ("#5", "5000000.")]
                .iter()
                .enumerate()
                .map(|(i, (unit, area))| {
                    let (w, a, q, r, l, p, s) = (100 + i, 200 + i, 300 + i, 400 + i, 500 + i, 600 + i, 700 + i);
                    let length = ["IFCLENGTHMEASURE(1000.),$", "IFCLENGTHMEASURE(1.5),#6", "IFCLENGTHMEASURE(2.),#7", "IFCINTEGER(9007199254740993),$"][i];
                    format!(
                        "#{w}=IFCWALL('{w:022}',$,'W{i}',$,$,$,$,$,$);\n#{a}=IFCQUANTITYAREA('Area',$,{unit},{area},$);\n#{q}=IFCELEMENTQUANTITY('{q:022}',$,'Q',$,$,(#{a}));\n\
                         #{r}=IFCRELDEFINESBYPROPERTIES('{r:022}',$,$,$,(#{w}),#{q});\n#{l}=IFCPROPERTYSINGLEVALUE('Len',$,{length});\n#{p}=IFCPROPERTYSET('{p:022}',$,'P',$,(#{l}));\n\
                         #{s}=IFCRELDEFINESBYPROPERTIES('{s:022}',$,$,$,(#{w}),#{p});\n"
                    )
                })
                .collect();
            let text = format!(
                "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('{:022}',$,'p',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT(({assigned}));\n\
                 #3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#4=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n#5=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n\
                 #6=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#7=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'FOOT',#8);\n#8=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(304.8),#3);\n{walls}ENDSEC;\nEND-ISO-10303-21;\n",
                1
            );
            Model::from_bytes(text.into_bytes()).unwrap()
        };
        let area = ["Q.Area".to_string()];
        let long = Query { types: vec!["IfcWall".into()], filters: vec![crate::query::Filter::parse("P.Len>=1000").unwrap()], ..Query::default() };
        // an area without a unit is in m² too when the project does not say
        for assigned in ["#3,#4", "#3"] {
            let m = build(assigned);
            let rows = group(&m, &Query { types: vec!["IfcWall".into()], ..Query::default() }, &["type".into()], &area).unwrap();
            assert_eq!(rows, [(vec!["IFCWALL".to_string()], 4, vec![25.0])], "{assigned}");
            assert_eq!(long.count(&m).unwrap(), 3, "1000 mm, 1.5 m and a long integer, not 2 ft");
            let mut lengths = vec![];
            Query { types: vec!["IfcWall".into()], ..Query::default() }.run(&m, |r| { lengths.push(r.get("P.Len").unwrap().to_text()); true }).unwrap();
            assert_eq!(lengths, ["1000", "1500", "609.6", "9007199254740993"]);
        }
        // the units are said as the values are given
        let units = crate::units::Units::of(&build("#3"));
        assert_eq!(units.resolve_shown(&build("#3"), &crate::units::UnitOf::Explicit(5)).as_deref(), Some("m²"));
        let units = crate::units::Units::of(&build("#5,#6"));
        assert_eq!(units.resolve_shown(&build("#5,#6"), &crate::units::UnitOf::Explicit(4)).as_deref(), Some("mm²"));
    }

    #[test]
    fn grouping() {
        let m = model();
        let q = Query { types: vec!["IfcWall".into(), "IfcDoor".into()], ..Query::default() };
        let rows = group(&m, &q, &["storey".into(), "type".into()], &["Qto_WallBaseQuantities.NetVolume".into()]).unwrap();
        assert_eq!(rows[0], (vec!["Level 1".into(), "IFCDOOR".into()], 1, vec![0.0]));
        assert!(rows.contains(&(vec!["Level 1".into(), "IFCWALL".into()], 1, vec![2.5])));
        assert_eq!(rows.len(), 3);
    }
}
