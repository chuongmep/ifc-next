//! In-memory IFC model: a parallel index over the raw file buffer.

use crate::step::{self, parse_args, Header, RawEnt, Value};
use crate::{bail, FxMap, Result};
use memchr::memmem;
use rayon::prelude::*;

#[derive(Clone, Copy, Debug)]
struct Ent {
    id: u64,
    ty: u32,
    a0: usize,
    a1: usize,
}

enum IdMap {
    Dense(Vec<u32>),
    Sparse(FxMap<u64, u32>),
}

/// A parsed IFC/STEP file. Entities are indexed eagerly (in parallel) and
/// their arguments decoded on demand.
pub struct Model {
    buf: Vec<u8>,
    pub header: Header,
    ents: Vec<Ent>,
    type_names: Vec<String>,
    type_ids: FxMap<String, u32>,
    by_type: Vec<Vec<u32>>,
    ids: IdMap,
    /// Ids that were defined more than once (the first definition wins).
    pub duplicates: Vec<u64>,
}

/// Borrowed handle to one entity instance.
#[derive(Clone, Copy)]
pub struct Entity<'a> {
    m: &'a Model,
    e: &'a Ent,
}

impl<'a> Entity<'a> {
    pub fn id(&self) -> u64 {
        self.e.id
    }
    /// Upper-case type name, e.g. `IFCWALL`.
    pub fn type_name(&self) -> &'a str {
        &self.m.type_names[self.e.ty as usize]
    }
    pub fn is(&self, upper: &str) -> bool {
        self.type_name() == upper
    }
    /// Raw argument bytes, including the outer parentheses.
    pub fn raw_args(&self) -> &'a [u8] {
        &self.m.buf[self.e.a0..self.e.a1]
    }
    /// Decode all arguments.
    pub fn args(&self) -> Result<Vec<Value<'a>>> {
        parse_args(self.raw_args()).map_err(|e| crate::Error(format!("#{}: {}", self.e.id, e.0)))
    }
    /// The entity as a STEP statement.
    pub fn to_step(&self) -> String {
        format!("#{}={}{};", self.e.id, self.type_name(), String::from_utf8_lossy(self.raw_args()))
    }
}

impl std::fmt::Debug for Entity<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_step())
    }
}

const CHUNK: usize = 2 << 20;

/// Split the DATA section into chunks that start on statement boundaries
/// (`;` + newline + `#`) so that they can be scanned independently.
fn chunk_bounds(buf: &[u8], start: usize) -> Vec<usize> {
    let len = buf.len() - start;
    let n = (len / CHUNK).clamp(1, rayon::current_num_threads() * 16);
    let mut b = vec![start];
    let finder = memmem::Finder::new(b"\n#");
    for k in 1..n {
        let mut p = start + k * len / n;
        if p <= *b.last().unwrap() {
            continue;
        }
        while let Some(off) = finder.find(&buf[p..]) {
            let hash = p + off + 1;
            let mut q = p + off;
            while q > start && matches!(buf[q - 1], b' ' | b'\t' | b'\r' | b'\n') {
                q -= 1;
            }
            if q > start && buf[q - 1] == b';' {
                if hash > *b.last().unwrap() {
                    b.push(hash);
                }
                break;
            }
            p = hash;
        }
    }
    b.push(buf.len());
    b
}

impl Model {
    /// Read and index a file from disk.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Model> {
        let p = path.as_ref();
        let buf = std::fs::read(p).map_err(|e| crate::Error(format!("{}: {e}", p.display())))?;
        Model::from_bytes(buf)
    }

    /// Index an in-memory STEP buffer.
    pub fn from_bytes(buf: Vec<u8>) -> Result<Model> {
        let (header, data) = step::parse_header(&buf)?;
        let bounds = chunk_bounds(&buf, data);
        // Scan chunks in parallel; fall back to one sequential pass if a
        // boundary heuristic ever split inside a multi-line string.
        let parallel: Result<Vec<Vec<RawEnt>>> = bounds
            .par_windows(2)
            .map(|w| {
                let mut v = Vec::with_capacity((w[1] - w[0]) / 64);
                step::scan(&buf, w[0], w[1], &mut v)?;
                Ok(v)
            })
            .collect();
        let chunks = match parallel {
            Ok(c) => c,
            Err(_) => {
                let mut v = Vec::new();
                step::scan(&buf, data, buf.len(), &mut v)?;
                vec![v]
            }
        };

        // Intern type names per chunk in parallel, then merge.
        let local: Vec<(Vec<&[u8]>, Vec<Ent>)> = chunks
            .par_iter()
            .map(|c| {
                let mut map: FxMap<&[u8], u32> = FxMap::default();
                let mut names: Vec<&[u8]> = Vec::new();
                let ents = c
                    .iter()
                    .map(|r| {
                        let name = &buf[r.ty.0..r.ty.1];
                        let ty = *map.entry(name).or_insert_with(|| {
                            names.push(name);
                            names.len() as u32 - 1
                        });
                        Ent { id: r.id, ty, a0: r.args.0, a1: r.args.1 }
                    })
                    .collect();
                (names, ents)
            })
            .collect();
        drop(chunks);
        let mut type_ids: FxMap<String, u32> = FxMap::default();
        let mut type_names: Vec<String> = Vec::new();
        let remaps: Vec<Vec<u32>> = local
            .iter()
            .map(|(names, _)| {
                names
                    .iter()
                    .map(|n| {
                        let s = String::from_utf8_lossy(n).to_ascii_uppercase();
                        *type_ids.entry(s.clone()).or_insert_with(|| {
                            type_names.push(s);
                            type_names.len() as u32 - 1
                        })
                    })
                    .collect()
            })
            .collect();
        let total: usize = local.iter().map(|(_, e)| e.len()).sum();
        let mut ents: Vec<Ent> = Vec::with_capacity(total);
        for ((_, e), remap) in local.into_iter().zip(&remaps) {
            let s = ents.len();
            ents.extend(e);
            ents[s..].par_iter_mut().for_each(|x| x.ty = remap[x.ty as usize]);
        }

        let mut by_type = vec![Vec::new(); type_names.len()];
        for (i, e) in ents.iter().enumerate() {
            by_type[e.ty as usize].push(i as u32);
        }

        let mut duplicates = Vec::new();
        let max_id = ents.iter().map(|e| e.id).max().unwrap_or(0);
        let ids = if (max_id as usize) <= total * 4 + 1_000_000 {
            let mut d = vec![u32::MAX; max_id as usize + 1];
            for (i, e) in ents.iter().enumerate() {
                let slot = &mut d[e.id as usize];
                if *slot == u32::MAX {
                    *slot = i as u32;
                } else {
                    duplicates.push(e.id);
                }
            }
            IdMap::Dense(d)
        } else {
            let mut m = FxMap::default();
            m.reserve(total);
            for (i, e) in ents.iter().enumerate() {
                match m.entry(e.id) {
                    std::collections::hash_map::Entry::Occupied(_) => duplicates.push(e.id),
                    std::collections::hash_map::Entry::Vacant(v) => {
                        v.insert(i as u32);
                    }
                }
            }
            IdMap::Sparse(m)
        };
        if total > u32::MAX as usize {
            bail!("too many entities");
        }
        Ok(Model { buf, header, ents, type_names, type_ids, by_type, ids, duplicates })
    }

    /// Main schema identifier, upper case (e.g. `IFC4`, `IFC2X3`, `IFC4X3`).
    pub fn schema(&self) -> String {
        self.header.schemas.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default()
    }
    pub fn len(&self) -> usize {
        self.ents.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ents.is_empty()
    }
    pub fn file_size(&self) -> usize {
        self.buf.len()
    }

    fn idx(&self, id: u64) -> Option<usize> {
        let i = match &self.ids {
            IdMap::Dense(d) => *d.get(id as usize)?,
            IdMap::Sparse(m) => *m.get(&id)?,
        };
        (i != u32::MAX).then_some(i as usize)
    }

    /// Look up an instance by its `#id`.
    pub fn get(&self, id: u64) -> Option<Entity<'_>> {
        self.idx(id).map(|i| Entity { m: self, e: &self.ents[i] })
    }
    pub fn contains(&self, id: u64) -> bool {
        self.idx(id).is_some()
    }
    /// Type name of an instance without decoding it.
    pub fn type_of(&self, id: u64) -> Option<&str> {
        self.get(id).map(|e| e.type_name())
    }
    /// Decode the arguments of `#id`.
    pub fn args(&self, id: u64) -> Result<Vec<Value<'_>>> {
        match self.get(id) {
            Some(e) => e.args(),
            None => bail!("#{id} does not exist"),
        }
    }

    /// All instances in file order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = Entity<'_>> + '_ {
        self.ents.iter().map(move |e| Entity { m: self, e })
    }
    /// Parallel iterator over all instances.
    pub fn par_iter(&self) -> impl IndexedParallelIterator<Item = Entity<'_>> + '_ {
        self.ents.par_iter().map(move |e| Entity { m: self, e })
    }

    /// Instances of exactly the given type (case-insensitive, no subtypes).
    pub fn by_type<'a>(&'a self, name: &str) -> impl Iterator<Item = Entity<'a>> + 'a {
        let list: &[u32] = self
            .type_ids
            .get(&name.to_ascii_uppercase())
            .map(|&t| self.by_type[t as usize].as_slice())
            .unwrap_or(&[]);
        list.iter().map(move |&i| Entity { m: self, e: &self.ents[i as usize] })
    }

    /// `(type name, instance count)` sorted by descending count.
    pub fn type_counts(&self) -> Vec<(&str, usize)> {
        let mut v: Vec<_> =
            self.type_names.iter().zip(&self.by_type).map(|(n, l)| (n.as_str(), l.len())).filter(|x| x.1 > 0).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v
    }
    /// All type names present in the file.
    pub fn type_names(&self) -> &[String] {
        &self.type_names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(data: &str) -> Vec<u8> {
        format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n"
        )
        .into_bytes()
    }

    #[test]
    fn index_and_lookup() {
        let m = Model::from_bytes(file("#1=IFCCARTESIANPOINT((0.,0.,0.));\n#5=IfcDirection((0.,0.,1.));\n#7=IFCCARTESIANPOINT((1.,2.,3.));")).unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(m.schema(), "IFC4");
        assert_eq!(m.get(5).unwrap().type_name(), "IFCDIRECTION");
        assert_eq!(m.by_type("ifccartesianpoint").count(), 2);
        assert_eq!(m.args(7).unwrap()[0].as_f64s().unwrap(), vec![1.0, 2.0, 3.0]);
        assert!(m.get(2).is_none());
        assert_eq!(m.type_counts()[0], ("IFCCARTESIANPOINT", 2));
        assert_eq!(m.get(1).unwrap().to_step(), "#1=IFCCARTESIANPOINT((0.,0.,0.));");
    }

    #[test]
    fn duplicates_and_sparse_ids() {
        let m = Model::from_bytes(file("#1=A(1);#1=B(2);#90000000000=C(3);")).unwrap();
        assert_eq!(m.duplicates, vec![1]);
        assert_eq!(m.type_of(1), Some("A"));
        assert_eq!(m.type_of(90000000000), Some("C"));
    }

    #[test]
    fn parallel_matches_sequential() {
        // ~6 MB so the parallel chunker kicks in; strings contain ";\n#".
        let mut s = String::new();
        for i in 1..120_000u64 {
            s.push_str(&format!("#{i}=IFCLABELLED('a;\n#{i}=X(',(#{},{}.5));\n", i + 1, i));
        }
        let m = Model::from_bytes(file(&s)).unwrap();
        assert_eq!(m.len(), 119_999);
        let a = m.args(77_777).unwrap();
        assert_eq!(a[0].as_str().unwrap(), "a;\n#77777=X(");
        assert_eq!(a[1].as_list().unwrap()[0].as_ref(), Some(77_778));
        assert!(m.duplicates.is_empty());
    }

    #[test]
    fn bad_file() {
        assert!(Model::from_bytes(b"hello".to_vec()).is_err());
        assert!(Model::from_bytes(file("#1 IFCA();")).is_err());
        // indexing is lazy about arguments; decoding reports the error
        let m = Model::from_bytes(file("#1=IFCA((1,2);")).unwrap();
        assert!(m.args(1).is_err());
    }
}
