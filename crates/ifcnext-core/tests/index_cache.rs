//! A saved `.ifcx` index is untrusted: corrupt, truncated or tampered
//! files must be discarded (the model is re-parsed), never panic.

use ifcnext_core::{index_path_for, Model, OpenOptions};
use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/wall_opening.ifc")
}

fn dump(m: &Model) -> Vec<String> {
    m.iter().map(|e| e.to_step()).collect()
}

/// Touch everything that indexes into the loaded tables.
fn walk(m: &Model) {
    for e in m.iter() {
        let _ = (e.to_step(), e.span(), e.args());
    }
    assert_eq!(m.iter().count(), m.len());
    for t in m.type_names().to_vec() {
        assert!(m.by_type(&t).all(|e| e.type_name() == t));
    }
    let _ = (m.type_counts(), m.max_id(), m.duplicate_ids());
}

#[test]
fn corrupt_index_files_are_ignored() {
    let dir = std::env::temp_dir().join(format!("ifcnext_index_cache_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("wall_opening.ifc");
    std::fs::copy(fixture(), &p).unwrap();
    let idx = index_path_for(&p);

    let o = OpenOptions { use_index: false, write_index: true, index_path: Some(index_path_for(&p)) };
    let expected = dump(&Model::open_with(&p, &o).unwrap());
    let good = std::fs::read(&idx).unwrap();
    assert!(good.len() > 64);

    let open_with_index = |bytes: &[u8], what: &str| -> Vec<String> {
        std::fs::write(&idx, bytes).unwrap();
        let m = Model::open(&p).unwrap_or_else(|e| panic!("{what}: {e}"));
        walk(&m);
        dump(&m)
    };

    assert_eq!(open_with_index(&good, "intact"), expected);
    assert_eq!(open_with_index(b"not an index at all", "garbage"), expected);
    let mut garbage = good[..32].to_vec(); // valid magic, version and stamp
    garbage.extend((0..good.len() as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    assert_eq!(open_with_index(&garbage, "garbage body"), expected);
    for n in [0, 7, 8, 40, 95, 96, good.len() / 2, good.len() - 8, good.len() - 1].into_iter().filter(|&n| n < good.len()) {
        assert_eq!(open_with_index(&good[..n], &format!("truncated to {n}")), expected);
    }
    // Flipped bits: most are detected; the rest (padding, a type name byte,
    // the duplicate list) still leave a consistent, usable model.
    for i in (0..good.len()).step_by(11) {
        let mut b = good.clone();
        b[i] ^= 0x41;
        open_with_index(&b, &format!("flipped byte {i}"));
    }
    // a huge word in the header and the first array entries
    for i in (8..good.len().min(8 + 512)).step_by(8) {
        let mut b = good.clone();
        b[i..i + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        open_with_index(&b, &format!("max word at {i}"));
    }

    let _ = std::fs::remove_dir_all(&dir);
}
