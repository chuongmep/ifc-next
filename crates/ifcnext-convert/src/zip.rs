//! A small ZIP writer (deflate, no ZIP64): enough for an Office Open XML package.
//!
//! Each entry is compressed into memory as it is written (so a large sheet
//! is held compressed, not as XML), then copied to the output with its sizes
//! and CRC known, so the output needs no seeking.

use crate::{Error, Result};
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use std::io::{self, Write};

/// What the central directory needs of an entry.
struct Entry {
    name: String,
    crc: u32,
    compressed: u32,
    size: u32,
    offset: u32,
}

/// MS-DOS date of every entry: 1980-01-01 (a fixed date keeps the output reproducible).
const DOS_DATE: u16 = (1 << 5) | 1;
const DOS_TIME: u16 = 0;

pub(crate) struct ZipWriter<W: Write> {
    out: W,
    pos: u64,
    entries: Vec<Entry>,
}

/// An entry being written: deflated into memory.
pub(crate) struct EntryWriter {
    name: String,
    /// Compressed so far; `enc` goes on after it.
    data: Vec<u8>,
    enc: DeflateEncoder<Vec<u8>>,
    crc: Crc,
    /// Uncompressed bytes (the CRC's own count is a u32 and wraps at 4 GiB).
    size: u64,
}

/// A stretch of an entry, compressed on its own (on any thread).
pub(crate) struct Part {
    /// Whole deflate blocks, ending at a byte.
    data: Vec<u8>,
    crc: Crc,
    size: u64,
}

fn encoder() -> DeflateEncoder<Vec<u8>> {
    DeflateEncoder::new(Vec::new(), Compression::new(6))
}

impl Part {
    pub fn new(b: &[u8]) -> io::Result<Part> {
        let mut enc = encoder();
        enc.write_all(b)?;
        enc.flush()?;
        let mut crc = Crc::new();
        crc.update(b);
        Ok(Part { data: std::mem::take(enc.get_mut()), crc, size: b.len() as u64 })
    }
}

impl EntryWriter {
    /// Add `p` after what was written.
    pub fn append(&mut self, p: Part) -> io::Result<()> {
        if self.enc.total_in() > 0 {
            self.enc.flush()?;
            self.data.append(self.enc.get_mut());
            // a new one: what comes later must not refer back past `p`
            self.enc = encoder();
        }
        self.data.extend_from_slice(&p.data);
        self.crc.combine(&p.crc);
        self.size += p.size;
        Ok(())
    }
}

impl Write for EntryWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.enc.write(b)?;
        self.crc.update(&b[..n]);
        self.size += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.enc.flush()
    }
}

fn limit() -> Error {
    Error::limit("the workbook is too large for a ZIP file without ZIP64 (4 GiB): write fewer rows or use csv, parquet or sqlite")
}

impl<W: Write> ZipWriter<W> {
    pub fn new(out: W) -> ZipWriter<W> {
        ZipWriter { out, pos: 0, entries: Vec::new() }
    }

    /// Start an entry named `name` (ASCII, `/` separated).
    pub fn entry(&self, name: &str) -> EntryWriter {
        EntryWriter { name: name.to_string(), data: Vec::new(), enc: encoder(), crc: Crc::new(), size: 0 }
    }

    /// Add a whole entry.
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let mut e = self.entry(name);
        e.write_all(data)?;
        self.finish(e)
    }

    /// Write a finished entry: local header, then the compressed data.
    pub fn finish(&mut self, e: EntryWriter) -> Result<()> {
        let size = u32::try_from(e.size).map_err(|_| limit())?;
        let crc = e.crc.sum();
        let mut data = e.data;
        data.append(&mut e.enc.finish()?);
        let compressed = u32::try_from(data.len()).map_err(|_| limit())?;
        let offset = u32::try_from(self.pos).map_err(|_| limit())?;
        if self.entries.len() >= 0xFFFF {
            return Err(limit());
        }
        let mut h = Vec::with_capacity(30 + e.name.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes()); // version needed: 2.0 (deflate)
        h.extend_from_slice(&0u16.to_le_bytes()); // flags
        h.extend_from_slice(&8u16.to_le_bytes()); // deflate
        h.extend_from_slice(&DOS_TIME.to_le_bytes());
        h.extend_from_slice(&DOS_DATE.to_le_bytes());
        h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&compressed.to_le_bytes());
        h.extend_from_slice(&size.to_le_bytes());
        h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes()); // extra
        h.extend_from_slice(e.name.as_bytes());
        self.out.write_all(&h)?;
        self.out.write_all(&data)?;
        self.pos += (h.len() + data.len()) as u64;
        self.entries.push(Entry { name: e.name, crc, compressed, size, offset });
        Ok(())
    }

    /// Write the central directory; the output is a complete ZIP file.
    pub fn close(mut self) -> Result<W> {
        let start = u32::try_from(self.pos).map_err(|_| limit())?;
        let mut cd = Vec::new();
        for e in &self.entries {
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes()); // made by
            cd.extend_from_slice(&20u16.to_le_bytes()); // needed
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&DOS_TIME.to_le_bytes());
            cd.extend_from_slice(&DOS_DATE.to_le_bytes());
            cd.extend_from_slice(&e.crc.to_le_bytes());
            cd.extend_from_slice(&e.compressed.to_le_bytes());
            cd.extend_from_slice(&e.size.to_le_bytes());
            cd.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 2]); // extra
            cd.extend_from_slice(&[0; 2]); // comment
            cd.extend_from_slice(&[0; 2]); // disk
            cd.extend_from_slice(&[0; 2]); // internal attributes
            cd.extend_from_slice(&[0; 4]); // external attributes
            cd.extend_from_slice(&e.offset.to_le_bytes());
            cd.extend_from_slice(e.name.as_bytes());
        }
        let size = u32::try_from(cd.len()).map_err(|_| limit())?;
        u32::try_from(self.pos + cd.len() as u64).map_err(|_| limit())?;
        let n = self.entries.len() as u16;
        cd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        cd.extend_from_slice(&[0; 4]); // disk numbers
        cd.extend_from_slice(&n.to_le_bytes());
        cd.extend_from_slice(&n.to_le_bytes());
        cd.extend_from_slice(&size.to_le_bytes());
        cd.extend_from_slice(&start.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.out.write_all(&cd)?;
        Ok(self.out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Read back the entries of a ZIP written by [`ZipWriter`] (stored names, deflate).
    pub(crate) fn read(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        use std::io::Read;
        let eocd = zip.len() - 22;
        assert_eq!(&zip[eocd..eocd + 4], &0x0605_4b50u32.to_le_bytes());
        let n = u16::from_le_bytes([zip[eocd + 10], zip[eocd + 11]]) as usize;
        let mut at = u32::from_le_bytes(zip[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
        let mut out = Vec::new();
        for _ in 0..n {
            let u16_at = |o: usize| u16::from_le_bytes([zip[at + o], zip[at + o + 1]]) as usize;
            let u32_at = |o: usize| u32::from_le_bytes(zip[at + o..at + o + 4].try_into().unwrap()) as usize;
            let (crc, csize, nlen, off) = (u32_at(16) as u32, u32_at(20), u16_at(28), u32_at(42));
            let name = String::from_utf8(zip[at + 46..at + 46 + nlen].to_vec()).unwrap();
            let lnlen = u16::from_le_bytes([zip[off + 26], zip[off + 27]]) as usize;
            let data = &zip[off + 30 + lnlen..off + 30 + lnlen + csize];
            let mut plain = Vec::new();
            flate2::read::DeflateDecoder::new(data).read_to_end(&mut plain).unwrap();
            let mut c = Crc::new();
            c.update(&plain);
            assert_eq!(c.sum(), crc, "{name}");
            out.push((name, plain));
            at += 46 + nlen;
        }
        out
    }

    /// Parts compressed apart, between text written as it comes, read back as one.
    #[test]
    fn parts_and_text_are_one_entry() {
        let text = |k: usize| (0..k * 700).map(|i| format!("<c r=\"A{}\">same text again {}</c>", i % 90, i % 7)).collect::<String>();
        let mut z = ZipWriter::new(Vec::new());
        let mut e = z.entry("sheet.xml");
        let mut want = String::new();
        for k in 0..12 {
            if k % 3 != 1 {
                e.write_all(text(k % 4).as_bytes()).unwrap();
                want += &text(k % 4);
            }
            e.append(Part::new(text(k % 5).as_bytes()).unwrap()).unwrap();
            want += &text(k % 5);
        }
        e.write_all(b"</end>").unwrap();
        want += "</end>";
        z.finish(e).unwrap();
        let mut e = z.entry("parts.xml");
        e.append(Part::new(b"a").unwrap()).unwrap();
        e.append(Part::new(b"").unwrap()).unwrap();
        z.finish(e).unwrap();
        // the reader checks the CRC of each entry
        let got = read(&z.close().unwrap());
        assert!(got[0].1 == want.as_bytes(), "{} {}", got[0].1.len(), want.len());
        assert_eq!(got[1].1, b"a");
    }

    #[test]
    fn entries_round_trip() {
        let mut z = ZipWriter::new(Vec::new());
        z.add("a.txt", b"hello").unwrap();
        let mut e = z.entry("dir/b.xml");
        for _ in 0..1000 {
            e.write_all(b"<row/>").unwrap();
        }
        z.finish(e).unwrap();
        z.add("empty", b"").unwrap();
        let bytes = z.close().unwrap();
        let got = read(&bytes);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], ("a.txt".to_string(), b"hello".to_vec()));
        assert_eq!(got[1].1.len(), 6000);
        assert_eq!(got[2].1, b"");
    }
}

