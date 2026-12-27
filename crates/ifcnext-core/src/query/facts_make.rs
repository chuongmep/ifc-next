//! Makes the table of [`super::facts`] from a model.

use super::coverage::{self, StoreyMismatch};
use super::facts::{head_sum, Code, CELLS, MAGIC, STRETCH, VERSION, WORDS};
use super::index::{NeededFields, RecordBuilder};
use super::object_types;
use super::record::FieldValue;
use crate::model::{pad8, unique_tmp_path, write_words, Origin, Stamp, Sum};
use crate::{FxMap, Model};
use rayon::prelude::*;
use std::io::{Error, Result, Write};
use std::path::Path;

/// Make the table of `m` and save it at `path`: whether it is there. Not when
/// there is no room, the folder cannot be written, or the file is changing.
pub(super) fn make(m: &Model, origin: &Origin, path: &Path) -> bool {
    let fresh = origin.stamp.is_fresh(std::time::SystemTime::now());
    // the size is not known yet: a guess, so that nothing is made in vain
    if fresh || origin.cache.create().is_err() || !origin.cache.make_room(m.file_size() as u64 / 50, path) {
        return false;
    }
    let tmp = unique_tmp_path(path);
    let made = std::fs::File::create_new(&tmp).and_then(|f| {
        write(m, origin, f)?;
        // of neither version when the file changed meanwhile
        if Stamp::of(&std::fs::File::open(&origin.path)?)? != origin.stamp {
            return Err(Error::other("the file changed while it was read"));
        }
        if !origin.cache.make_room(std::fs::metadata(&tmp)?.len(), path) {
            return Err(Error::other("no room in the cache"));
        }
        std::fs::rename(&tmp, path)
    });
    if let Err(e) = &made {
        log::debug!(target: "ifcnext::query", "no table of {}: {e}", origin.path.display());
        let _ = std::fs::remove_file(&tmp);
    }
    made.is_ok()
}

fn encode(v: &FieldValue) -> (u32, Vec<u8>) {
    match v {
        FieldValue::Null => (0, vec![]),
        FieldValue::Bool(b) => (1 + *b as u32, vec![]),
        FieldValue::Num(n) => (3, n.to_bits().to_le_bytes().to_vec()),
        FieldValue::Int(i) => (6, i.to_le_bytes().to_vec()),
        FieldValue::Str(s) => (4, s.as_bytes().to_vec()),
        FieldValue::Json(s) => (5, s.as_bytes().to_vec()),
    }
}

/// Values and property names, given numbers as they turn up.
struct Codes {
    values: FxMap<(u32, Vec<u8>), Code>,
    /// In the order of their codes.
    order: Vec<(u32, Vec<u8>)>,
    /// (property set, property), as values.
    keys: FxMap<(Code, Code), u32>,
    key_order: Vec<(Code, Code)>,
}

impl Codes {
    /// With "none" as 0.
    fn new() -> Codes {
        let mut c = Codes { values: FxMap::default(), order: vec![], keys: FxMap::default(), key_order: vec![] };
        c.value((0, vec![]));
        c
    }
    fn value(&mut self, value: (u32, Vec<u8>)) -> Code {
        if let Some(&code) = self.values.get(&value) {
            return code;
        }
        let code = self.order.len() as Code;
        self.order.push(value.clone());
        self.values.insert(value, code);
        code
    }
    fn key(&mut self, pair: (Code, Code)) -> u32 {
        *self.keys.entry(pair).or_insert_with(|| {
            self.key_order.push(pair);
            self.key_order.len() as u32 - 1
        })
    }
}

/// Some rows of the table, with codes of their own.
struct Part {
    codes: Codes,
    /// `CELLS` for each row.
    cells: Vec<Code>,
    /// Number of properties of each row.
    counts: Vec<u32>,
    entries: Vec<(u32, Code)>,
}

fn part(m: &Model, ix: &RecordBuilder, ids: &[u64]) -> Part {
    let mut p = Part { codes: Codes::new(), cells: Vec::with_capacity(ids.len() * CELLS), counts: Vec::with_capacity(ids.len()), entries: vec![] };
    for e in ids.iter().filter_map(|&id| m.get(id)) {
        let r = ix.record(&e);
        // every field is asked for: all are there, in the order of FIELDS
        for (_, v) in &r.fields[1..] {
            let code = p.codes.value(encode(v));
            p.cells.push(code);
        }
        p.counts.push(r.props.len() as u32);
        for (set, prop, v) in r.props {
            let pair = (p.codes.value((4, set.into_bytes())), p.codes.value((4, prop.into_bytes())));
            let entry = (p.codes.key(pair), p.codes.value(encode(&v)));
            p.entries.push(entry);
        }
    }
    p
}

/// The entries of all rows by key, in row order: where each key ends, and the
/// rows and values.
fn by_key(entries: &[(u32, Code)], row_ends: &[u64], keys: usize) -> (Vec<u64>, Vec<u32>, Vec<Code>) {
    let mut ends = vec![0u64; keys];
    entries.iter().for_each(|e| ends[e.0 as usize] += 1);
    let mut next = Vec::with_capacity(keys);
    let mut at = 0;
    for e in &mut ends {
        next.push(at);
        at += *e as usize;
        *e = at as u64;
    }
    let (mut rows, mut values) = (vec![0u32; entries.len()], vec![0 as Code; entries.len()]);
    let mut from = 0;
    for (row, &end) in row_ends.iter().enumerate() {
        for &(key, value) in &entries[from..end as usize] {
            let to = &mut next[key as usize];
            (rows[*to], values[*to]) = (row as u32, value);
            *to += 1;
        }
        from = end as usize;
    }
    (ends, rows, values)
}

fn write(m: &Model, origin: &Origin, f: std::fs::File) -> Result<()> {
    let mut ids: Vec<u64> = object_types(m).iter().flat_map(|t| m.by_type(t).map(|e| e.id())).collect();
    ids.par_sort_unstable();
    let parts: Vec<Part> = {
        let ix = RecordBuilder::new(m, NeededFields::all()).comparable();
        ids.par_chunks(STRETCH).map(|ids| part(m, &ix, ids)).collect()
    };
    if parts.iter().map(|p| p.counts.len()).sum::<usize>() != ids.len() || ids.len() > u32::MAX as usize {
        return Err(Error::other("the objects do not match the index"));
    }
    // one numbering for all of them
    let mut all = Codes::new();
    let mut maps: Vec<(Vec<Code>, Vec<u32>)> = Vec::with_capacity(parts.len());
    for p in &parts {
        let values: Vec<Code> = p.codes.order.iter().map(|v| all.value(v.clone())).collect();
        let keys = p.codes.key_order.iter().map(|&(s, n)| all.key((values[s as usize], values[n as usize]))).collect();
        maps.push((values, keys));
    }
    let mut cells = vec![0 as Code; ids.len() * CELLS];
    cells.par_chunks_mut(ids.len().max(1)).enumerate().for_each(|(c, column)| {
        let codes = parts.iter().zip(&maps).flat_map(|(p, (values, _))| p.cells.iter().skip(c).step_by(CELLS).map(|&v| values[v as usize]));
        column.iter_mut().zip(codes).for_each(|(to, code)| *to = code);
    });
    let entries: Vec<(u32, Code)> = parts.iter().zip(&maps).flat_map(|(p, (values, keys))| p.entries.iter().map(|&(k, v)| (keys[k as usize], values[v as usize]))).collect();
    let mut row_ends = Vec::with_capacity(ids.len());
    let mut at = 0u64;
    for &n in parts.iter().flat_map(|p| &p.counts) {
        at += n as u64;
        row_ends.push(at);
    }
    drop(parts);
    let (key_ends, key_rows, key_values) = by_key(&entries, &row_ends, all.key_order.len());
    let mut text = vec![];
    let mut ends = Vec::with_capacity(all.order.len());
    for (_, bytes) in &all.order {
        text.extend_from_slice(bytes);
        ends.push(text.len() as u64);
    }
    let kinds: Vec<u32> = all.order.iter().map(|v| v.0).collect();
    let keys: Vec<Code> = all.key_order.iter().flat_map(|&(s, n)| [s, n]).collect();
    let (entry_keys, entry_values): (Vec<u32>, Vec<Code>) = entries.into_iter().unzip();
    let mismatches = pack(&coverage::storey_mismatches(m, &ids));
    let source = origin.path.to_str().unwrap_or_default().as_bytes();
    let sections = |mut w: &mut dyn Write| -> Result<()> {
        write_words(&mut w, &ids)?;
        write_words(&mut w, &cells)?;
        write_words(&mut w, &kinds)?;
        write_words(&mut w, &ends)?;
        write_words(&mut w, &keys)?;
        write_words(&mut w, &row_ends)?;
        write_words(&mut w, &entry_keys)?;
        write_words(&mut w, &entry_values)?;
        write_words(&mut w, &key_ends)?;
        write_words(&mut w, &key_rows)?;
        write_words(&mut w, &key_values)?;
        for bytes in [&text[..], &mismatches, source] {
            w.write_all(bytes)?;
            pad8(&mut w, bytes.len())?;
        }
        Ok(())
    };
    let mut sum = Sum::default();
    sections(&mut sum)?;
    let s = &origin.stamp;
    let sizes = [ids.len(), kinds.len(), key_ends.len(), entry_keys.len(), text.len(), mismatches.len(), source.len()].map(|n| n as u64);
    let mut words = [0u64; WORDS];
    words[..5].copy_from_slice(&[VERSION, s.len, s.mtime, s.changed, s.file]);
    words[5..12].copy_from_slice(&sizes);
    words[12] = sum.total();
    words[13] = m.par_iter().all(|e| e.args().is_ok()) as u64;
    words[WORDS - 1] = head_sum(&words);
    let mut w = std::io::BufWriter::with_capacity(4 << 20, f);
    w.write_all(MAGIC)?;
    write_words(&mut w, &words)?;
    sections(&mut w)?;
    w.into_inner().map_err(|e| e.into_error())?.sync_all()
}

fn pack(list: &[StoreyMismatch]) -> Vec<u8> {
    let mut out = vec![];
    for x in list {
        out.extend_from_slice(&x.id.to_le_bytes());
        out.extend_from_slice(&x.host.to_le_bytes());
        for text in [x.name.as_deref(), x.storey.as_deref(), x.host_name.as_deref(), Some(&x.host_storey)] {
            out.extend_from_slice(&text.map_or(u32::MAX, |t| t.len() as u32).to_le_bytes());
            out.extend_from_slice(text.unwrap_or_default().as_bytes());
        }
    }
    out
}

pub(super) fn unpack(bytes: &[u8]) -> Vec<StoreyMismatch> {
    fn number(b: &mut &[u8]) -> Option<u64> {
        let (head, rest) = b.split_first_chunk::<8>()?;
        *b = rest;
        Some(u64::from_le_bytes(*head))
    }
    fn text(b: &mut &[u8]) -> Option<Option<String>> {
        let (head, rest) = b.split_first_chunk::<4>()?;
        *b = rest;
        let n = u32::from_le_bytes(*head);
        if n == u32::MAX {
            return Some(None);
        }
        let (t, rest) = b.split_at_checked(n as usize)?;
        *b = rest;
        Some(Some(String::from_utf8_lossy(t).into_owned()))
    }
    fn one(b: &mut &[u8]) -> Option<StoreyMismatch> {
        let (id, host) = (number(b)?, number(b)?);
        Some(StoreyMismatch { id, host, name: text(b)?, storey: text(b)?, host_name: text(b)?, host_storey: text(b)?.unwrap_or_default() })
    }
    let mut b = bytes;
    std::iter::from_fn(|| one(&mut b)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::{group, Filter, Query, Record};
    use super::*;
    use crate::cache::Cache;
    use crate::OpenOptions;
    use std::path::PathBuf;

    /// Objects with everything a record can hold: sets on types and shared,
    /// names that differ in case or hold dots, empty and absent values.
    fn source(rows: usize) -> String {
        let mut d = String::from(
            "#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);\n#2=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'Level 1',$,$,$,$,$,.ELEMENT.,0.);\n#3=IFCBUILDINGSTOREY('2aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,.ELEMENT.,3.);\n\
#4=IFCWALLTYPE('3aS3BCk291UvhgP2a6eflL',$,'Basic',$,$,(#6),$,$,$,.STANDARD.);\n#5=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('of the type'),$);\n#6=IFCPROPERTYSET('4aS3BCk291UvhgP2a6eflL',$,'Set',$,(#5));\n\
#7=IFCMATERIAL('Brick',$,$);\n#8=IFCMATERIAL('Paint',$,$);\n#9=IFCMATERIALLIST((#7,#8));\n#10=IFCCLASSIFICATIONREFERENCE($,'C1',$,$,$,$);\n#11=IFCCLASSIFICATIONREFERENCE($,'C2',$,$,$,$);\n#12=IFCRELASSOCIATESCLASSIFICATION('5aS3BCk291UvhgP2a6eflL',$,$,$,(#4,#100),#10);\n#13=IFCRELASSOCIATESCLASSIFICATION('6aS3BCk291UvhgP2a6eflL',$,$,$,(#100,#120),#11);\n",
        );
        for k in 0..rows {
            let i = 100 + 20 * k;
            let guid = |j: usize| format!("{:022}", i + j);
            let name = match k % 5 {
                0 => "$".to_string(),
                1 => "''".into(),
                _ => format!("'W {}'", k % 7),
            };
            d += &format!("#{i}=IFCWALL('{}',$,{name},$,$,$,$,'T{k}',.STANDARD.);\n", guid(0));
            d += &format!("#{}=IFCPROPERTYSINGLEVALUE('{}',$,{},$);\n", i + 1, ["A", "a", "B.c", "A"][k % 4], ["IFCREAL(0.1)", "IFCBOOLEAN(.T.)", "$", "IFCLABEL('0.1')", "IFCINTEGER(9007199254740993)"][k % 5]);
            d += &format!("#{}=IFCPROPERTYSET('{}',$,'{}',$,(#{}));\n", i + 2, guid(2), ["Set", "set", "Set.B"][k % 3], i + 1);
            d += &format!("#{}=IFCRELDEFINESBYPROPERTIES('{}',$,$,$,(#{i}),#{});\n", i + 3, guid(3), i + 2);
            d += &format!("#{}=IFCRELCONTAINEDINSPATIALSTRUCTURE('{}',$,$,$,(#{i}),#{});\n", i + 4, guid(4), 2 + k % 2);
            if k % 3 == 0 {
                d += &format!("#{}=IFCRELDEFINESBYTYPE('{}',$,$,$,(#{i}),#4);\n#{}=IFCRELASSOCIATESMATERIAL('{}',$,$,$,(#{i}),#9);\n", i + 5, guid(5), i + 6, guid(6));
            }
            if k % 4 == 0 {
                // a door in the wall, on the storey of the next one
                d += &format!("#{}=IFCOPENINGELEMENT('{}',$,$,$,$,$,$,$,$);\n#{}=IFCDOOR('{}',$,'D{k}',$,$,$,$,$,2.,1.,$,$,$);\n", i + 7, guid(7), i + 8, guid(8));
                d += &format!("#{}=IFCRELVOIDSELEMENT('{}',$,$,$,#{i},#{});\n#{}=IFCRELFILLSELEMENT('{}',$,$,$,#{},#{});\n", i + 9, guid(9), i + 7, i + 10, guid(10), i + 7, i + 8);
                d += &format!("#{}=IFCRELCONTAINEDINSPATIALSTRUCTURE('{}',$,$,$,(#{}),#{});\n", i + 11, guid(11), i + 8, 2 + (k / 4) % 2);
            }
        }
        format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{d}ENDSEC;\nEND-ISO-10303-21;\n")
    }

    /// The model of `text` as opened from a file worth a cache, and without one.
    fn both(tag: &str, text: &str) -> (Model, Model, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ifcnext_facts_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.ifc");
        std::fs::write(&p, text).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let plain = Model::open_with(&p, &OpenOptions::default()).unwrap();
        let mut kept = Model::open_with(&p, &OpenOptions::default()).unwrap();
        kept.set_origin(Origin { stamp: Stamp::of(&std::fs::File::open(&p).unwrap()).unwrap(), path: p, cache: Cache::at(dir.join("cache"), None) });
        (kept, plain, dir)
    }

    fn records(m: &Model, q: &Query) -> Vec<String> {
        let mut out = vec![];
        let n = q.run(m, |r: &Record| {
            out.push(format!("{r:?} {:?}", r.get("set.a")));
            true
        });
        assert_eq!(n.unwrap(), out.len());
        out
    }

    /// Ask `m` something and wait for the table that is made of it: whether it is.
    fn has_table(m: &Model) -> bool {
        Query { filters: vec![Filter::parse("name?").unwrap()], ..Query::default() }.count(m).unwrap();
        m.facts_cell().wait(m)
    }

    #[test]
    fn a_table_knows_whether_all_lines_can_be_read() {
        let good = source(200);
        // a line that is no list of values, of an object no query asks for
        let bad = good.replace("ENDSEC;\nEND-ISO", "#99999=IFCRELAGGREGATES('x',$,$,$,#1,(#2,,#3));\nENDSEC;\nEND-ISO");
        for (tag, text, readable) in [("good", good, true), ("bad", bad, false)] {
            let (kept, plain, dir) = both(tag, &text);
            assert!(!kept.is_known_readable(), "no table yet");
            assert!(has_table(&kept));
            assert_eq!(kept.is_known_readable(), readable, "{tag}");
            assert!(!plain.is_known_readable(), "a model without a cache");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_first_query_does_not_wait_for_the_table() {
        let (kept, plain, dir) = both("first", &source(1500));
        let q = Query { filters: vec![Filter::parse("Set.A?").unwrap()], ..Query::default() };
        let want = records(&plain, &q);
        // many at once, while it is made and after
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| (0..20).for_each(|_| assert_eq!(records(&kept, &q), want)));
            }
        });
        assert!(kept.facts_cell().wait(&kept));
        assert_eq!(records(&kept, &q), want);
        // a cache that cannot be written: answers all the same
        let mut m = Model::open_with(dir.join("m.ifc"), &OpenOptions::default()).unwrap();
        std::fs::write(dir.join("file"), "").unwrap();
        m.set_origin(Origin { cache: Cache::at(dir.join("file"), None), ..kept.origin().unwrap().clone() });
        assert_eq!(records(&m, &q), want);
        assert!(!m.facts_cell().wait(&m));
        assert_eq!(records(&m, &q), want);
        drop((kept, plain, m));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_table_answers_as_the_model_does() {
        let (kept, plain, dir) = both("same", &source(1500));
        assert!(has_table(&kept));
        let filters = [
            "Set.A=0.1", "Set.A!=0.1", "set.a?", "!Set.a?", "SET.A=true", "Set.B.c?", "Set.B.C?", "Set.B.A>0", "Set.A>=3", "name=", "name?", "!name?", "name~w 3", "Name=W*", "storey=level 1", "storey?", "!storey?", "container!=x",
            "type=ifcwall", "id>5000", "id=100", "type_name=basic", "material~paint", "classification=C1", "tag=T7", "guid=*7", "nothing=1", "Nothing.at.all?", "!Nothing.at.all?", "props?", "description?", "object_type!=a",
        ];
        let types: [&[&str]; 5] = [&[], &["IfcWall"], &["IfcDoor", "ifcwall*"], &["IfcMaterial"], &["IfcNoSuch"]];
        let selects: [Option<&[&str]>; 5] = [None, Some(&["id"]), Some(&["name", "Set.A"]), Some(&["storey", "material", "classification", "type_name"]), Some(&["props"])];
        for t in types {
            for (k, f) in filters.iter().enumerate() {
                let two = [*f, filters[(k * 7 + 3) % filters.len()]];
                for which in [&two[..0], &two[..1], &two[..]] {
                    let select = selects[k % selects.len()].map(|s| s.iter().map(|x| x.to_string()).collect());
                    let q = Query { types: t.iter().map(|x| x.to_string()).collect(), filters: which.iter().map(|f| Filter::parse(f).unwrap()).collect(), select, limit: [None, Some(5), Some(0)][k % 3] };
                    let what = format!("{t:?} {which:?} {:?} {:?}", q.select, q.limit);
                    assert_eq!(records(&kept, &q), records(&plain, &q), "{what}");
                    assert_eq!(q.count(&kept).unwrap(), q.count(&plain).unwrap(), "{what}");
                    assert_eq!(q.spatial_coverage(&kept).unwrap(), q.spatial_coverage(&plain).unwrap(), "{what}");
                    let q = Query { limit: None, ..q };
                    assert_eq!(q.coverage(&kept, vec!["storey".into()]).unwrap(), q.coverage(&plain, vec!["storey".into()]).unwrap(), "{what}");
                    for (keys, sums) in [(&["storey"][..], &[][..]), (&["name", "Set.A"], &["Set.A"]), (&["type", "set.a", "material"], &["Set.A", "id"]), (&["id"], &[]), (&["x.y"], &["name"])] {
                        let list = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
                        assert_eq!(group(&kept, &q, &list(keys), &list(sums)).unwrap(), group(&plain, &q, &list(keys), &list(sums)).unwrap(), "{what} by {keys:?}");
                    }
                }
            }
        }
        let tables = std::fs::read_dir(dir.join("cache/index")).unwrap().count();
        assert_eq!(tables, 1, "it was made, once");
        assert!(!coverage::storey_mismatches(&plain, &plain.by_type("IFCDOOR").map(|e| e.id()).collect::<Vec<_>>()).is_empty());
        drop((kept, plain));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// IFC2X3 ducts and pipes are flow segments typed as such: a query for the
    /// IFC4 class finds them in the table as well.
    #[test]
    fn a_table_knows_the_stand_ins_of_ifc2x3() {
        let mut d = String::from("#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);\n#2=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'Level 1',$,$,$,$,$,.ELEMENT.,0.);\n");
        d += "#3=IFCDUCTSEGMENTTYPE('2aS3BCk291UvhgP2a6eflL',$,'Duct',$,$,$,$,$,$,.RIGIDSEGMENT.);\n#4=IFCPIPESEGMENTTYPE('3aS3BCk291UvhgP2a6eflL',$,'Pipe',$,$,$,$,$,$,.RIGIDSEGMENT.);\n";
        for i in (100..100 + 4 * 600).step_by(4) {
            d += &format!("#{i}=IFCFLOWSEGMENT('{i:022}',$,'S {}',$,$,$,$,$);\n", i % 7);
            d += &format!("#{}=IFCRELCONTAINEDINSPATIALSTRUCTURE('{:022}',$,$,$,(#{i}),#2);\n", i + 1, i + 1);
            if i % 12 != 0 {
                d += &format!("#{}=IFCRELDEFINESBYTYPE('{:022}',$,$,$,(#{i}),#{});\n", i + 2, i + 2, 2 + i % 12 / 4);
            }
        }
        let text = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC2X3'));ENDSEC;\nDATA;\n{d}ENDSEC;\nEND-ISO-10303-21;\n");
        let (kept, plain, dir) = both("stand_ins", &text);
        // (made for such a query too)
        let ducts = Query { types: vec!["IfcDuctSegment".into()], filters: vec![Filter::parse("storey=Level 1").unwrap()], ..Query::default() };
        assert_eq!(ducts.count(&kept).unwrap(), 200);
        assert!(kept.facts_cell().wait(&kept));
        assert_eq!(ducts.count(&kept).unwrap(), 200);
        for types in [&["IfcDuctSegment"][..], &["IfcPipeSegment", "IfcDuct*"], &["IfcFlowSegment", "IfcDuctSegment"], &["IfcAirTerminal"], &[]] {
            for filters in [&[][..], &["storey=Level 1"], &["name=S 3", "type_name=duct"]] {
                let q = Query { types: types.iter().map(|t| t.to_string()).collect(), filters: filters.iter().map(|f| Filter::parse(f).unwrap()).collect(), ..Query::default() };
                assert_eq!(records(&kept, &q), records(&plain, &q), "{types:?} {filters:?}");
                assert_eq!(q.count(&kept).unwrap(), q.count(&plain).unwrap());
                assert_eq!(q.spatial_coverage(&kept).unwrap(), q.spatial_coverage(&plain).unwrap());
                for keys in [["type".to_string()], ["type_name".to_string()]] {
                    assert_eq!(group(&kept, &q, &keys, &[]).unwrap(), group(&plain, &q, &keys, &[]).unwrap());
                }
            }
        }
        drop((kept, plain));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_table_is_for_its_version_of_the_file_only() {
        let (kept, _plain, dir) = both("version", &source(1200));
        let q = Query { filters: vec![Filter::parse("name=W 3").unwrap()], ..Query::default() };
        let old = q.count(&kept).unwrap();
        assert!(old > 0 && has_table(&kept));
        let (p, table) = (dir.join("m.ifc"), Cache::at(dir.join("cache"), None).table_path(&dir.join("m.ifc")));
        assert!(table.exists());
        drop((kept, _plain));
        // the same size and time, other names
        let time = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::fs::write(&p, source(1200).replace("'W 3'", "'V 3'")).unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(time).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let mut m = Model::open_with(&p, &OpenOptions::default()).unwrap();
        let origin = || Origin { stamp: Stamp::of(&std::fs::File::open(&p).unwrap()).unwrap(), path: p.clone(), cache: Cache::at(dir.join("cache"), None) };
        m.set_origin(origin());
        assert_eq!(q.count(&m).unwrap(), 0, "not from the table of the version before");
        assert!(has_table(&m));
        assert_eq!(q.count(&m).unwrap(), 0);
        // a model opened before a change makes no table that would pass for the new version
        let mut before = Model::from_bytes(source(1200).into_bytes()).unwrap();
        let _ = std::fs::remove_file(&table);
        before.set_origin(Origin { stamp: Stamp { changed: 1, ..origin().stamp }, ..origin() });
        assert_eq!(q.count(&before).unwrap(), old);
        assert!(!has_table(&before));
        assert!(!table.exists());
        drop((m, before));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_table_harms_nothing() {
        let (kept, plain, dir) = both("damaged", &source(1100));
        let q = Query { filters: vec![Filter::parse("Set.A?").unwrap()], ..Query::default() };
        let want = records(&plain, &q);
        assert!(has_table(&kept));
        assert_eq!(records(&kept, &q), want);
        let origin = kept.origin().map(|o| (o.path.clone(), o.stamp)).unwrap();
        drop(kept);
        let table = Cache::at(dir.join("cache"), None).table_path(&origin.0);
        let good = std::fs::read(&table).unwrap();
        for k in 0..150usize {
            let mut b = good.clone();
            let at = ((k * 7919 * 8) % (b.len() - 8)) & !7;
            match k % 3 {
                0 => b[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes()),
                1 => b[at + k % 8] ^= 1 << (k % 8),
                _ => b.truncate(at),
            }
            std::fs::write(&table, &b).unwrap();
            let state = super::super::facts::read_source(&table, true).1;
            assert!(b == good || state == crate::model::SourceState::Damaged, "change {k} at {at}: {state:?}");
            let mut m = Model::open_with(&origin.0, &OpenOptions::default()).unwrap();
            m.set_origin(Origin { path: origin.0.clone(), stamp: origin.1, cache: Cache::at(dir.join("cache"), None) });
            let _ = (q.count(&m).unwrap(), group(&m, &q, &["storey".into(), "Set.A".into()], &[]).unwrap());
            let found = records(&m, &Query { limit: Some(50), ..q.clone() });
            if at < 8 + WORDS * 8 || k % 3 == 2 {
                assert_eq!(found, want[..50], "the header tells: made again");
                assert!(m.facts_cell().wait(&m));
                assert_eq!(std::fs::read(&table).unwrap().len(), good.len());
            }
            m.facts_cell().wait(&m);
        }
        drop(plain);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
