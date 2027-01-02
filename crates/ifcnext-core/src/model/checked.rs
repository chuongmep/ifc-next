//! Which objects have a line that cannot be read: looked for once, and kept in
//! the [cache](crate::cache) next to the index for the next open.
//!
//! To find them every line of an object is read, which takes seconds in a file
//! of some GB, and every full list and export warns of them. The
//! [table](crate::query) of a file knows it too, but the largest files have none.

use super::saved::{unique_tmp_path, write_words, Sum};
use super::stamp::Stamp;
use super::{Model, Origin};
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

const MAGIC: &[u8; 8] = b"IFCNLINE";
/// Raise it when the layout changes, or what counts as a line that can be read.
const VERSION: u64 = 1;
/// Words after [`MAGIC`] and before the ids: the version, the four of the
/// [`Stamp`], and the sum of all the others.
const HEAD: usize = 6;

impl Model {
    /// The ids, in order, of the objects whose line has a syntax error.
    /// `is_object` says of a type whether it has a GlobalId (the schema knows):
    /// it has to be the same each time, for the answer is kept.
    ///
    /// Not part of the stable API (other workspace crates use it).
    #[doc(hidden)]
    pub fn unreadable_objects(&self, is_object: impl Fn(&str) -> bool) -> &[u64] {
        if let Some(known) = self.unreadable.get() {
            return known;
        }
        // (not within `get_or_init`: a thread that waits for the others may be given a task that asks the same)
        let found = if self.is_known_readable() { vec![] } else { self.saved_unreadable().unwrap_or_else(|| self.look_for_unreadable(is_object)) };
        self.unreadable.get_or_init(|| found)
    }

    fn look_for_unreadable(&self, is_object: impl Fn(&str) -> bool) -> Vec<u64> {
        use rayon::prelude::*;
        // a file written just now could change again and look the same
        let origin = self.origin().filter(|o| !o.stamp.is_fresh(SystemTime::now()));
        let types: Vec<&String> = self.type_names().iter().filter(|t| is_object(t)).collect();
        let mut bad: Vec<u64> = types.into_par_iter().flat_map(|t| self.par_by_type(t).filter(|e| e.args().is_err()).map(|e| e.id())).collect();
        bad.sort_unstable();
        if let Some(origin) = origin {
            if let Err(e) = save(&bad, origin) {
                log::debug!(target: "ifcnext::model", "cannot save which lines of {} can be read: {e}", origin.path.display());
            }
        }
        bad
    }

    /// What was found the last time this version of the file was open.
    fn saved_unreadable(&self) -> Option<Vec<u64>> {
        let origin = self.origin()?;
        let path = origin.cache.lines_path(&origin.path);
        read(&path, &origin.stamp).filter(|ids| ids.iter().all(|&id| self.contains(id)))
    }
}

fn sum_of(head: &[u64], ids: &[u64]) -> u64 {
    let mut sum = Sum::default();
    // (a sum takes all that is written to it)
    let _ = write_words(&mut sum, head).and_then(|_| write_words(&mut sum, ids));
    sum.total()
}

/// Save `ids` next to the index of the file of `origin`; not when there is no
/// index, or the file changed meanwhile.
fn save(ids: &[u64], origin: &Origin) -> std::io::Result<()> {
    let index = origin.cache.entry_path(&origin.path);
    let Ok(beside) = std::fs::metadata(&index) else { return Ok(()) };
    if !cfg!(target_endian = "little") || Stamp::of(&std::fs::File::open(&origin.path)?)? != origin.stamp {
        return Ok(());
    }
    let s = &origin.stamp;
    let mut head = [VERSION, s.len, s.mtime, s.changed, s.file, 0];
    head[HEAD - 1] = sum_of(&head[..HEAD - 1], ids);
    let mut all = MAGIC.to_vec();
    write_words(&mut all, &head)?;
    write_words(&mut all, ids)?;
    if !origin.cache.make_room(beside.len() + all.len() as u64, &index) {
        return Ok(());
    }
    // renamed, so that nobody sees a part of it
    let path = origin.cache.lines_path(&origin.path);
    let tmp = unique_tmp_path(&path);
    let done = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).and_then(|mut f| f.write_all(&all)).and_then(|()| std::fs::rename(&tmp, &path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The ids saved at `path`, when they are what was written and of the version
/// `stamp` of their file.
fn read(path: &Path, stamp: &Stamp) -> Option<Vec<u64>> {
    let file = std::fs::read(path).ok()?;
    let words = file.strip_prefix(MAGIC)?.chunks_exact(8);
    if !words.remainder().is_empty() {
        return None;
    }
    let words: Vec<u64> = words.filter_map(|b| Some(u64::from_le_bytes(b.try_into().ok()?))).collect();
    let (head, ids) = words.split_at_checked(HEAD)?;
    let whole = sum_of(&head[..HEAD - 1], ids) == head[HEAD - 1];
    let of = Stamp { len: head[1], mtime: head[2], changed: head[3], file: head[4] };
    (whole && head[0] == VERSION && of == *stamp).then(|| ids.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{Cache, Clean, Kind, State};
    use crate::OpenOptions;
    use std::cell::Cell;
    use std::path::PathBuf;

    const WALLS: &str = "#1=IFCWALL('a',$,'W',$,$,$,$,$,$);\n#2=IFCWALL('b',$,,'W',$,$,$,$,$);\n#3=IFCDOOR('c',$,$,$,$,$,$,(,),$,$,$,$,$);\n#4=IFCCARTESIANPOINT((0.,,0.));\n";

    struct Place {
        file: PathBuf,
        cache: Cache,
    }

    impl Place {
        fn new(tag: &str, data: &str) -> Place {
            let dir = std::env::temp_dir().join(format!("ifcnext_lines_{tag}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let place = Place { file: dir.join("m.ifc"), cache: Cache::at(dir.join("cache"), None) };
            place.write(data);
            place
        }
        /// Write the file, and wait until it is no longer fresh.
        fn write(&self, data: &str) {
            std::fs::write(&self.file, super::super::tests::file(data)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        /// As a file worth a cache is opened.
        fn open(&self) -> Model {
            let mut m = Model::open_with(&self.file, &OpenOptions::default()).unwrap();
            let stamp = self.stamp();
            self.cache.create().unwrap();
            m.save_index(&self.cache.entry_path(&self.file), stamp, &self.file).unwrap();
            m.set_origin(Origin { path: self.file.clone(), stamp, cache: self.cache.clone() });
            m
        }
        fn stamp(&self) -> Stamp {
            Stamp::of(&std::fs::File::open(&self.file).unwrap()).unwrap()
        }
        fn saved(&self) -> PathBuf {
            self.cache.lines_path(&self.file)
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.file.parent().unwrap());
        }
    }

    /// The objects that cannot be read, and whether the lines were read for it.
    fn ask(m: &Model) -> (Vec<u64>, bool) {
        let read = Cell::new(false);
        let ids = m.unreadable_objects(|t| {
            read.set(true);
            t == "IFCWALL" || t == "IFCDOOR"
        });
        (ids.to_vec(), read.get())
    }

    #[test]
    fn the_lines_are_read_once_for_each_version_of_a_file() {
        let p = Place::new("once", WALLS);
        let first = p.open();
        assert_eq!(ask(&first), (vec![2, 3], true));
        assert_eq!(ask(&first), (vec![2, 3], false), "the same model");
        assert_eq!(ask(&p.open()), (vec![2, 3], false), "opened again");
        drop(first); // (Windows does not write to a file that is mapped)
        // a file of the same size and date, with other lines
        let time = std::fs::metadata(&p.file).unwrap().modified().unwrap();
        p.write(&WALLS.replace("$,,'W'", "$,$'W'").replace("(,)", "$  ").replace("#1=IFCWALL('a',$,", "#1=IFCWALL('a',,,"));
        std::fs::File::options().write(true).open(&p.file).unwrap().set_modified(time).unwrap();
        if cfg!(any(unix, windows)) {
            assert_eq!(ask(&p.open()), (vec![1, 2], true), "changed");
        }
        // all good: that is kept too
        p.write("#1=IFCWALL('a',$,'W',$,$,$,$,$,$);\n");
        assert_eq!((ask(&p.open()), ask(&p.open())), ((vec![], true), (vec![], false)));
    }

    #[test]
    fn without_a_cache_the_model_remembers() {
        let m = Model::from_bytes(super::super::tests::file(WALLS)).unwrap();
        assert_eq!((ask(&m), ask(&m)), ((vec![2, 3], true), (vec![2, 3], false)));
    }

    #[test]
    fn what_changed_while_it_was_read_is_not_saved() {
        let p = Place::new("changed", WALLS);
        let m = p.open();
        // (replaced, not overwritten: the model has it mapped)
        let other = p.file.with_extension("new");
        std::fs::write(&other, super::super::tests::file("#1=IFCWALL('a',$,'W',$,$,$,$,$,$);\n")).unwrap();
        drop(std::fs::rename(&other, &p.file));
        ask(&m);
        let replaced = p.stamp() != m.origin().unwrap().stamp;
        assert!(!replaced || !p.saved().exists());
    }

    #[test]
    fn a_damaged_answer_is_not_believed() {
        let p = Place::new("damaged", WALLS);
        ask(&p.open());
        let whole = std::fs::read(p.saved()).unwrap();
        for at in 0..whole.len() {
            let mut bytes = whole.clone();
            bytes[at] ^= 1;
            std::fs::write(p.saved(), &bytes).unwrap();
            assert!(read(&p.saved(), &p.stamp()).is_none(), "byte {at}");
        }
        for len in 0..whole.len() {
            std::fs::write(p.saved(), &whole[..len]).unwrap();
            assert!(read(&p.saved(), &p.stamp()).is_none(), "{len} bytes");
        }
        assert_eq!(ask(&p.open()), (vec![2, 3], true));
        assert_eq!(std::fs::read(p.saved()).unwrap(), whole, "written again");
    }

    #[test]
    fn it_is_a_part_of_the_index_in_the_cache() {
        let p = Place::new("part", WALLS);
        ask(&p.open());
        let (index, lines) = (p.cache.entry_path(&p.file), p.saved());
        let size = |p: &Path| std::fs::metadata(p).unwrap().len();
        let entries = p.cache.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].kind, entries[0].state, &entries[0].path, entries[0].size), (Kind::Index, State::Good, &index, size(&index) + size(&lines)));
        assert!(p.cache.clean(Clean::Smart, false).removed.is_empty() && lines.exists());
        // its file changes: both go
        p.write("#1=IFCWALL('a',$,'W',$,$,$,$,$,$);\n");
        assert_eq!(p.cache.clean(Clean::Smart, true).removed.len(), 1);
        assert!(index.exists() && lines.exists(), "a dry run removes nothing");
        assert_eq!(p.cache.clean(Clean::Smart, false).removed.len(), 1);
        assert!(!index.exists() && !lines.exists());
        // no index, nothing kept
        let m = p.open();
        std::fs::remove_file(&index).unwrap();
        ask(&m);
        assert!(!lines.exists());
        // left alone by a program that only knows the index: cleaned after a while
        std::fs::write(&lines, "x").unwrap();
        assert!(p.cache.clean(Clean::All, false).removed.is_empty());
        std::fs::File::options().write(true).open(&lines).unwrap().set_modified(SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
        assert_eq!(p.cache.clean(Clean::Smart, false).removed[0].state, State::Leftover);
    }
}
