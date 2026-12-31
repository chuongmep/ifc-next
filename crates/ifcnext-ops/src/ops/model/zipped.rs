//! The model in a zip archive (`.ifczip`), read from front to back: from a
//! file, a pipe or a bucket alike, without the table at the archive's end.

use flate2::bufread::DeflateDecoder;
use std::io::{BufRead, Error, Read, Result};

/// The first bytes of a zip archive.
pub(super) const ZIP_MAGIC: [u8; 4] = *b"PK\x03\x04";
/// What a size reads as when the real one is in the extra field (zip64).
const IN_EXTRA: u64 = 0xFFFF_FFFF;

/// The head of a file in the archive.
struct Entry {
    name: String,
    encrypted: bool,
    /// The size is written after the data, not here.
    size_follows: bool,
    method: u16,
    /// Bytes in the archive.
    packed: u64,
}

impl Entry {
    /// Read one, its signature read already.
    fn read(r: &mut impl Read) -> Result<Entry> {
        let mut h = [0u8; 26];
        r.read_exact(&mut h)?;
        let u16_at = |i: usize| u16::from_le_bytes([h[i], h[i + 1]]);
        let u32_at = |i: usize| u64::from(u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]));
        let mut name = vec![0u8; usize::from(u16_at(22))];
        r.read_exact(&mut name)?;
        let mut extra = vec![0u8; usize::from(u16_at(24))];
        r.read_exact(&mut extra)?;
        let mut packed = u32_at(14);
        if packed == IN_EXTRA {
            packed = zip64_packed(&extra, u32_at(18) == IN_EXTRA).unwrap_or(packed);
        }
        let flags = u16_at(2);
        Ok(Entry { name: String::from_utf8_lossy(&name).into_owned(), encrypted: flags & 1 != 0, size_follows: flags & 8 != 0, method: u16_at(4), packed })
    }

    /// Its unpacked data; `r` stands behind the data once that is read.
    fn data<'a, R: BufRead + 'a>(&self, r: R) -> Result<Box<dyn Read + 'a>> {
        match self.method {
            _ if self.encrypted => Err(self.fail("is encrypted: unpack the archive with its password first")),
            0 if self.size_follows => Err(self.fail("has no size: pack the archive again")),
            0 => Ok(Box::new(r.take(self.packed))),
            8 => Ok(Box::new(DeflateDecoder::new(r))),
            m => Err(self.fail(&format!("is packed with method {m}, only deflate is read: pack the archive again"))),
        }
    }

    fn skip(&self, r: &mut impl BufRead) -> Result<()> {
        let sink = &mut std::io::sink();
        // where the size is not known yet, the data itself tells its end
        let _ = if self.size_follows { std::io::copy(&mut self.data(r)?, sink)? } else { std::io::copy(&mut r.take(self.packed), sink)? };
        Ok(())
    }

    fn fail(&self, what: &str) -> Error {
        Error::other(format!("{} in the zip archive {what}", self.name))
    }
}

/// Whether a file of the archive is a model: not what macOS keeps beside one (`__MACOSX/._house.ifc`).
fn is_model(name: &str) -> bool {
    let file = name.rsplit(['/', '\\']).next().unwrap_or_default();
    !file.starts_with("._") && std::path::Path::new(file).extension().is_some_and(|x| x.eq_ignore_ascii_case("ifc"))
}

/// The packed size in the zip64 field of `extra`; behind the unpacked one, when that is there too.
fn zip64_packed(mut extra: &[u8], after_size: bool) -> Option<u64> {
    loop {
        let (head, rest) = extra.split_at_checked(4)?;
        let (field, next) = rest.split_at_checked(usize::from(u16::from_le_bytes([head[2], head[3]])))?;
        if head[..2] == [1, 0] {
            let at = if after_size { 8 } else { 0 };
            return field.get(at..at + 8)?.try_into().ok().map(u64::from_le_bytes);
        }
        extra = next;
    }
}

/// Go behind the next `PK` signature: whether a file follows. False: the
/// table at the end, or the end of the data. (Sizes may stand in between.)
fn next_file(r: &mut impl BufRead) -> Result<bool> {
    let mut last = [0u8; 4];
    let mut byte = [0u8];
    while r.read(&mut byte)? == 1 {
        last = [last[1], last[2], last[3], byte[0]];
        if last == ZIP_MAGIC {
            return Ok(true);
        }
        if last == *b"PK\x01\x02" {
            break;
        }
    }
    Ok(false)
}

/// The data of the first `.ifc` file in the zip archive `r`, unpacked as it is read.
pub fn model_in_zip<'a>(mut r: impl BufRead + 'a) -> Result<Box<dyn Read + 'a>> {
    let mut others = vec![];
    while next_file(&mut r)? {
        let e = Entry::read(&mut r)?;
        if is_model(&e.name) {
            return e.data(r);
        }
        e.skip(&mut r)?;
        others.push(e.name);
    }
    others.truncate(5);
    Err(Error::other(match others[..] {
        [] => "the zip archive is empty or damaged".to_string(),
        _ => format!("there is no .ifc file in the zip archive, only {}", others.join(", ")),
    }))
}

/// The warning for the models of the whole archive `zip` behind the first one, which [`model_in_zip`] does not read.
/// From the table at the archive's end; an archive without one has no warning.
pub(super) fn not_read(zip: &[u8]) -> Option<String> {
    const NAMED: usize = 5;
    let mut models = models(zip).unwrap_or_default();
    models.sort_unstable();
    let read = models.first()?.1.clone();
    let others: Vec<&str> = models.iter().skip(1).map(|m| m.1.as_str()).collect();
    let named = others[..others.len().min(NAMED)].join(", ");
    let more = if others.len() > NAMED { ", ..." } else { "" };
    (!others.is_empty()).then(|| format!("the zip archive holds {} models and only {read} was read, not {named}{more}: unpack the archive to read them", models.len()))
}

/// Where each model of the archive starts, and its name.
fn models(zip: &[u8]) -> Option<Vec<(u32, String)>> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(zip.get(i..i.checked_add(4)?)?.try_into().ok()?));
    let u16_at = |i: usize| Some(usize::from(u16::from_le_bytes(zip.get(i..i.checked_add(2)?)?.try_into().ok()?)));
    // the end record is the last thing in the archive, behind it only a comment
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let mut at = usize::try_from(u32_at(end + 16)?).ok()?;
    let mut found = vec![];
    while zip.get(at..at + 4) == Some(b"PK\x01\x02") {
        let name_ends = at + 46 + u16_at(at + 28)?;
        let name = String::from_utf8_lossy(zip.get(at + 46..name_ends)?).into_owned();
        if is_model(&name) {
            found.push((u32_at(at + 42)?, name));
        }
        at = name_ends + u16_at(at + 30)? + u16_at(at + 32)?;
    }
    Some(found)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::stream_open::tests::sample;
    use super::super::{open_model, read_model, read_model_max};
    use crate::ErrorCode;
    use std::io::Write;

    /// An archive of `files`: name, bytes, whether packed, whether its size follows the data.
    pub fn zip(files: &[(&str, &[u8], bool, bool)]) -> Vec<u8> {
        let (mut z, mut table) = (vec![], vec![]);
        for &(name, body, packed, size_follows) in files {
            let data = if packed {
                let mut e = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default());
                e.write_all(body).unwrap();
                e.finish().unwrap()
            } else {
                body.to_vec()
            };
            let mut crc = flate2::Crc::new();
            crc.update(body);
            let sizes = [crc.sum(), data.len() as u32, body.len() as u32].map(u32::to_le_bytes).concat();
            let head = |sizes: &[u8]| [&[20, 0, if size_follows { 8 } else { 0 }, 0, if packed { 8 } else { 0 }, 0, 0, 0, 0, 0], sizes, &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
            let at = z.len() as u32;
            z.extend([b"PK\x03\x04", &head(if size_follows { &[0; 12] } else { &sizes })[..], name.as_bytes(), &data].concat());
            if size_follows {
                z.extend([b"PK\x07\x08", &sizes[..]].concat());
            }
            table.extend([b"PK\x01\x02\x14\x00", &head(&sizes)[..], &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
        }
        let (n, at, size) = ((files.len() as u16).to_le_bytes(), (z.len() as u32).to_le_bytes(), (table.len() as u32).to_le_bytes());
        z.extend(table);
        z.extend([&b"PK\x05\x06\x00\x00\x00\x00"[..], &n, &n, &size, &at, &[0, 0]].concat());
        z
    }

    #[test]
    fn the_model_is_found_among_other_files() {
        let m = sample();
        let n = read_model(&m[..]).unwrap().len();
        let picture = vec![7u8; 5000];
        for (packed, follows) in [(true, false), (true, true), (false, false)] {
            let z = zip(&[("house/", b"", false, false), ("a.png", &picture, true, follows), ("__MACOSX/._house.ifc", b"x", true, false), ("house/House.IFC", &m, packed, follows), ("b.png", &picture, false, false)]);
            assert_eq!(read_model(&z[..]).unwrap().len(), n, "packed: {packed}, size after the data: {follows}");
        }
    }

    #[test]
    fn models_that_are_not_read_are_named() {
        let m = sample();
        let warning = |files: &[(&str, &[u8], bool, bool)]| crate::ops::model::incomplete_warning(&read_model(&zip(files)[..]).unwrap());
        let two = warning(&[("read me.txt", b"x", true, false), ("a.ifc", &m, true, true), ("__MACOSX/._a.ifc", b"x", true, false), ("mep/b.IFC", &m, false, false)]).unwrap();
        assert_eq!(two, "the zip archive holds 2 models and only a.ifc was read, not mep/b.IFC: unpack the archive to read them");
        assert_eq!(warning(&[("a.ifc", &m, true, false), ("a.png", b"x", true, false)]), None);
        let cut = zip(&[("a.ifc", &m, true, false), ("b.ifc", &m, true, false)]);
        assert_eq!(super::not_read(&cut[..cut.len() - 30]), None, "no table, no guess");
    }

    #[test]
    fn what_cannot_be_read_says_why() {
        let m = sample();
        let error = |z: &[u8]| read_model(z).err().unwrap();
        assert!(error(&zip(&[("house.ifcxml", b"<ifc/>", true, false)])).message.contains("no .ifc file in the zip archive, only house.ifcxml"));
        assert!(error(&zip(&[])).message.contains("not a STEP file"), "an empty archive has no file in front");
        let good = zip(&[("a.ifc", &m, true, false)]);
        let mut locked = good.clone();
        locked[6] = 1;
        assert!(error(&locked).message.contains("a.ifc in the zip archive is encrypted"));
        let mut other = good.clone();
        other[8] = 14;
        assert!(error(&other).message.contains("method 14"));
        assert_eq!(error(&good[..good.len() / 2]).code, ErrorCode::Ifc);
        assert_eq!(error(&good[..20]).code, ErrorCode::Ifc);
    }

    #[test]
    fn a_large_model_in_a_small_archive_is_refused() {
        let m = sample();
        let z = zip(&[("a.ifc", &m, true, false)]);
        assert!(read_model_max(&z[..], Some(m.len() as u64)).is_ok());
        assert_eq!(read_model_max(&z[..], Some(m.len() as u64 - 1)).err().unwrap().code, ErrorCode::TooLarge);
        let f = std::env::temp_dir().join(format!("ifcnext_ops_zip_{}.ifczip", std::process::id()));
        std::fs::write(&f, &z).unwrap();
        let path = f.to_string_lossy();
        assert!(open_model(&path, None).is_ok());
        assert_eq!(open_model(&path, Some(100)).err().unwrap().code, ErrorCode::TooLarge);
        let _ = std::fs::remove_file(&f);
    }
}
