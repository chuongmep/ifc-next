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
