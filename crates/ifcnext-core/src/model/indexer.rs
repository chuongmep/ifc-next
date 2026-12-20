//! [`Indexer`]: the index built while the bytes of the file arrive.

use super::index::{chunk_bounds, IndexState, CHUNK};
use super::table::{Buf, MAX_OFFSET};
use super::Model;
use crate::step::{self, Header};
use crate::Result;
use memchr::memmem;

/// Builds the index of a STEP file while its bytes arrive (a download, a
/// gzip stream being unpacked), so that little is left to do once the last
/// byte is in: [`Indexer::finish`] then only scans the last unfinished
/// statements and sorts the tables.
///
/// Push the bytes in order, in pieces of any size (a few MB each is
/// cheapest: smaller pieces are gathered first). Whole statements are
/// scanned as they complete; only the unfinished tail is kept. Whatever the
/// indexer cannot settle on the way (a statement boundary it cannot tell, a
/// damaged file) is left to `finish`, which then indexes the whole buffer
/// as [`Model::from_bytes`] does: the model and the errors are always the
/// same as from `from_bytes`.
///
/// ```
/// # fn main() -> ifcnext_core::Result<()> {
/// let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/wall_opening.ifc")).unwrap();
/// let mut ix = ifcnext_core::Indexer::new();
/// let mut buf = Vec::new();
/// for piece in file.chunks(1000) {
///     buf.extend_from_slice(piece); // e.g. as it comes off the network
///     ix.push(piece);
/// }
/// let m = ix.finish(buf)?;
/// assert!(m.len() > 0);
/// # Ok(()) }
/// ```
pub struct Indexer {
    st: IndexState,
    /// Pieces smaller than this are gathered before they are scanned.
    small: usize,
    /// Chunk size of the parallel scan.
    chunk: usize,
    header: Option<Header>,
    /// Bytes pushed so far.
    len: usize,
    /// Bytes not scanned yet (an unfinished statement, or gathered small
    /// pieces), from offset `tail_at` of the file; before the header is
    /// read, the start of the file.
    tail: Vec<u8>,
    tail_at: usize,
    /// The last scan stopped at a guessed statement boundary that was not
    /// one (inside a string or a comment): the next scans the tail as one
    /// chunk.
    retry: bool,
    /// Indexing on the way stopped; `finish` indexes everything.
    gave_up: bool,
    /// The most bytes kept in `tail` ([`TAIL_MAX`]; smaller in tests).
    tail_max: usize,
}

const SMALL: usize = 1 << 20;
/// Smallest chunk of the parallel scan of a part.
const MIN_CHUNK: usize = 256 << 10;
/// A file whose header is not complete within this many bytes is left to `finish`.
const HEADER_MAX: usize = 16 << 20;
/// Bytes kept unscanned in the tail, at most: more is a statement longer
/// than this, a file with no line breaks between statements (one line, or
/// CR-only), or a damaged file. Indexing on the way then stops and `finish`
/// indexes the whole buffer, so the tail never grows into a second copy of
/// the file.
const TAIL_MAX: usize = 64 << 20;

impl Default for Indexer {
    fn default() -> Indexer {
        Indexer::new()
    }
}

impl Indexer {
    /// An indexer for a file whose first byte comes next.
    pub fn new() -> Indexer {
        Indexer::with_sizes(SMALL, CHUNK)
    }

    fn with_sizes(small: usize, chunk: usize) -> Indexer {
        Indexer { st: IndexState::default(), small, chunk, header: None, len: 0, tail: Vec::new(), tail_at: 0, retry: false, gave_up: false, tail_max: TAIL_MAX }
    }

    /// Bytes pushed so far.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing was pushed yet.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The next bytes of the file.
    pub fn push(&mut self, piece: &[u8]) {
        let at = self.len;
        self.len += piece.len();
        if self.gave_up || self.st.ended || piece.is_empty() {
            return;
        }
        if self.header.is_none() {
            self.push_header(piece);
            return;
        }
        if piece.len() < self.small {
            if self.tail.is_empty() {
                self.tail_at = at;
            }
            self.tail.extend_from_slice(piece);
            self.scan_tail_if_large();
            return;
        }
        let Some(used) = self.end_tail_in(piece) else { return };
        let (piece, at) = (&piece[used..], at + used);
        let cut = last_boundary(piece);
        let n = self.scan(&piece[..cut], at);
        if piece.len() - n > self.tail_max {
            self.give_up();
            return;
        }
        self.tail_at = at + n;
        self.tail.extend_from_slice(&piece[n..]);
    }

    /// The next bytes while the header is not complete: they wait in the tail.
    fn push_header(&mut self, piece: &[u8]) {
        self.tail.extend_from_slice(piece);
        match step::parse_header(&self.tail) {
            Ok((h, data)) => {
                self.header = Some(h);
                self.tail.drain(..data);
                self.tail_at = data;
                self.scan_tail_if_large();
            }
            // not all there yet (or not a STEP file: `finish` says so)
            Err(_) if self.tail.len() > HEADER_MAX => self.give_up(),
            Err(_) => {}
        }
    }

    /// End the tail at the first statement of `piece` and scan it: the bytes of
    /// `piece` this used, so that the scan goes on in the piece itself (no copy
    /// of it). `None` when the whole piece went into the tail, or indexing gave up.
    fn end_tail_in(&mut self, piece: &[u8]) -> Option<usize> {
        if self.tail.is_empty() {
            return Some(0);
        }
        let Some(b) = first_boundary(&self.tail, piece) else {
            // one statement longer than the piece
            if self.tail.len() + piece.len() > self.tail_max {
                self.give_up();
            } else {
                self.tail.extend_from_slice(piece);
            }
            return None;
        };
        self.tail.extend_from_slice(&piece[..b]);
        let tail = std::mem::take(&mut self.tail);
        let n = self.scan(&tail, self.tail_at);
        if n < tail.len() {
            // stopped at a boundary that was not one: the rest of the
            // tail and the piece go on together
            self.tail = tail;
            self.tail.drain(..n);
            self.tail_at += n;
            self.tail.extend_from_slice(&piece[b..]);
            self.scan_tail();
            return None;
        }
        Some(b)
    }

    /// Scan the tail once enough small pieces are gathered in it.
    fn scan_tail_if_large(&mut self) {
        if self.tail.len() >= self.small || self.tail.len() > self.tail_max {
            self.scan_tail();
        }
    }

    /// Scan the tail up to its last statement boundary.
    fn scan_tail(&mut self) {
        let cut = last_boundary(&self.tail);
        if cut > 0 {
            let tail = std::mem::take(&mut self.tail);
            let n = self.scan(&tail[..cut], self.tail_at);
            self.tail = tail;
            self.tail.drain(..n);
            self.tail_at += n;
        }
        if self.tail.len() > self.tail_max {
            self.give_up();
        }
    }

    /// Scan `part`, which starts at offset `at` of the file and ends at a
    /// likely statement boundary: the bytes scanned (all of them, unless a
    /// boundary was guessed wrong; the rest then starts at the top level).
    fn scan(&mut self, part: &[u8], at: usize) -> usize {
        if self.gave_up || self.st.ended || part.is_empty() {
            return part.len();
        }
        // after a wrong guess, one chunk: its only guess is the end; else
        // enough chunks for every thread (a part is smaller than a file)
        let chunk = if self.retry { usize::MAX } else { self.chunk.min((part.len() / (rayon::current_num_threads() * 2)).max(MIN_CHUNK)) };
        let bounds = chunk_bounds(part, 0, chunk);
        match self.st.add(part, &bounds, at, true) {
            Ok(()) => {
                self.retry = false;
                part.len()
            }
            Err((stop, _)) => {
                self.retry = true;
                stop
            }
        }
    }

    fn give_up(&mut self) {
        log::debug!(target: "ifcnext::model", "indexing while the bytes arrive stopped after {} bytes (an unfinished header, statement or line longer than the limit, or a damaged file): the whole buffer is indexed at the end", self.len);
        self.gave_up = true;
        self.st = IndexState::default();
        self.tail = Vec::new();
    }

    /// The model of `buf`, the whole file: every byte pushed, in order.
    pub fn finish(self, buf: Vec<u8>) -> Result<Model> {
        let t = crate::trace::Timer::start();
        let n = buf.len();
        let (r, how) = self.finish_quiet(buf);
        Model::opened_from_memory(r, n, how, &t)
    }

    fn finish_quiet(self, buf: Vec<u8>) -> (Result<Model>, &'static str) {
        let Indexer { mut st, header, len, tail, tail_at, gave_up, .. } = self;
        let header = match header {
            Some(h) if !gave_up && len == buf.len() && (buf.len() as u64) < MAX_OFFSET => h,
            _ => {
                if !gave_up && len != buf.len() {
                    log::debug!(target: "ifcnext::model", "{len} bytes were indexed on the way but the buffer has {}: indexed as given", buf.len());
                }
                return (Model::build(Buf::Owned(buf)), "scanned at the end");
            }
        };
        if !st.ended {
            drop(tail);
            let bounds = chunk_bounds(&buf, tail_at, CHUNK);
            if st.add(&buf, &bounds, 0, false).is_err() {
                // a boundary guessed wrong, or a bad file: as from_bytes
                log::debug!(target: "ifcnext::model", "the end of the index built on the way did not line up: the whole buffer is scanned again");
                return (Model::build(Buf::Owned(buf)), "scanned again at the end");
            }
        }
        (Ok(Model::assemble(Buf::Owned(buf), header, st.b, st.names)), "indexed while arriving")
    }
}

/// Whether only white space separates `b[hash]` (a `#`) from a `;` before
/// it; `before` holds the bytes before `b`, to look back into.
fn after_statement(before: &[u8], b: &[u8], hash: usize) -> bool {
    for &c in b[..hash].iter().rev().chain(before.iter().rev()) {
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => {}
            b';' => return true,
            _ => return false,
        }
    }
    false
}

/// Offset of the first likely statement start (`;` + new line + `#`) in
/// `piece`, whose bytes follow `before`.
fn first_boundary(before: &[u8], piece: &[u8]) -> Option<usize> {
    memmem::find_iter(piece, b"\n#").map(|off| off + 1).find(|&hash| after_statement(before, piece, hash))
}

/// Offset of the last likely statement start in `part` (0: none).
fn last_boundary(part: &[u8]) -> usize {
    memmem::rfind_iter(part, b"\n#").map(|off| off + 1).find(|&hash| after_statement(&[], part, hash)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{dump, file, walk};

    /// Index `src` pushed in pieces of `piece` bytes.
    fn pushed(src: &[u8], piece: usize, small: usize, chunk: usize) -> (Result<Model>, bool) {
        let mut ix = Indexer::with_sizes(small, chunk);
        for p in src.chunks(piece.max(1)) {
            ix.push(p);
        }
        assert_eq!(ix.len(), src.len());
        let streamed = !ix.gave_up && ix.header.is_some();
        (ix.finish(src.to_vec()), streamed)
    }

    fn tricky() -> Vec<u8> {
        let mut s = String::new();
        for i in 1..400u64 {
            match i % 6 {
                0 => s.push_str(&format!("#{i}=IFCA('x');\n/* ;\n#{}=PHANTOM(' */\n#{}=IFCB('');\n", i + 1000, i + 2000)),
                1 => s.push_str(&format!("#{i}=IFCC('a;\n#{}=PHANTOM();\n',#{});\n", i + 3000, i + 1)),
                2 => s.push_str(&format!("/* x;\n#{}=PHANTOM(); */\n#{i}=IFCD(/* ;\n#{}=P(); */ 1);\n", i + 4000, i + 5000)),
                3 => s.push_str(&format!("#{i}=IFCE('it''s;\n#{}=P(''');\n", i + 6000)),
                4 => s.push_str(&format!("#{}=IFCDUP(); \r\n  #{i}=IFCF((1.,2.));\n", i - 1)),
                _ => s.push_str(&format!("#{i}=IFCF((1.,2.));\n")),
            }
        }
        file(&s)
    }

    #[test]
    fn indexing_while_pushed_matches_from_bytes() {
        let mut two_data = file("#1=IFCA();\n#2=IFCB();");
        let end = memmem::find(&two_data, b"ENDSEC;\nEND-ISO").unwrap();
        two_data.splice(end..end, b"ENDSEC;\nDATA;\n#3=IFCC(#1);\n#1=IFCDUP();\n".iter().copied());
        let mut garbage = file("#1=IFCA();\n#2=IFCB();");
        garbage.extend_from_slice(b"garbage;\n#9=IFCZ();\n");
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend(file("#1=IFCA();\n#90000000000=IFCB(#1);"));
        let sources = [tricky(), two_data, garbage, bom, file("#1=IFCA();")];
        for (k, src) in sources.iter().enumerate() {
            let want = dump(&Model::from_bytes(src.clone()).unwrap());
            for piece in [1, 2, 7, 16, 50, 333, 4096, usize::MAX] {
                for (small, chunk) in [(0, 7), (0, 64), (8, 100), (64, usize::MAX), (SMALL, CHUNK)] {
                    let (m, streamed) = pushed(src, piece, small, chunk);
                    let m = m.unwrap();
                    assert_eq!(dump(&m), want, "source {k}, pieces of {piece}, small {small}, chunk {chunk}");
                    assert_eq!(m.header.schemas, vec!["IFC4".to_string()]);
                    walk(&m);
                    if k == 4 {
                        assert!(streamed, "a plain file is indexed on the way (pieces of {piece})");
                    }
                }
            }
        }
    }

    #[test]
    fn indexing_while_pushed_does_the_work_on_the_way() {
        // with whole statements pushed, finish has only the end left
        let src = tricky();
        let mut ix = Indexer::with_sizes(0, 64);
        for p in src.chunks(500) {
            ix.push(p);
        }
        assert!(!ix.gave_up);
        assert!(ix.st.b.count > 300, "{} statements indexed before finish", ix.st.b.count);
        assert!(ix.tail.len() < 2000, "{} bytes left for finish", ix.tail.len());
    }

    #[test]
    fn indexing_while_pushed_a_file_with_no_line_breaks_keeps_no_copy() {
        // all statements on one line (or ended by CR only): no "\n#" boundary,
        // so nothing can be scanned on the way; the tail must not grow into a
        // second copy of the file
        let mut one_line = String::new();
        let mut cr_only = String::new();
        for i in 1..3000u64 {
            one_line.push_str(&format!("#{i}=IFCA('x',#{});", i + 1));
            cr_only.push_str(&format!("#{i}=IFCB((1.,2.),'y');\r"));
        }
        for src in [file(&one_line).iter().map(|&c| if c == b'\n' { b' ' } else { c }).collect::<Vec<u8>>(), file(&cr_only)] {
            let want = dump(&Model::from_bytes(src.clone()).unwrap());
            for piece in [1, 100, 4096, usize::MAX] {
                for (small, chunk) in [(0, 64), (64, 1000), (SMALL, CHUNK)] {
                    let mut ix = Indexer::with_sizes(small, chunk);
                    ix.tail_max = 10_000;
                    let mut peak = 0;
                    for p in src.chunks(piece) {
                        ix.push(p);
                        peak = peak.max(ix.tail.capacity());
                    }
                    assert!(ix.gave_up, "pieces of {piece}, small {small}");
                    assert!(peak <= 2 * 10_000 + piece.min(src.len()), "tail grew to {peak} bytes (pieces of {piece})");
                    assert_eq!(dump(&ix.finish(src.clone()).unwrap()), want, "pieces of {piece}, small {small}");
                }
            }
        }
    }

    #[test]
    fn indexing_while_pushed_reports_bad_files_as_from_bytes() {
        let cut = file("#1=IFCA();\n#2=IFCB('open");
        let bad = [b"not a step file".to_vec(), Vec::new(), file("#1=IFCA();\n#2=;\n#3=IFCC();"), cut[..cut.len() - 30].to_vec()];
        for src in bad {
            let want = Model::from_bytes(src.clone()).err().map(|e| e.to_string());
            for piece in [1, 5, 64, usize::MAX] {
                let got = pushed(&src, piece, 0, 16).0.err().map(|e| e.to_string());
                assert_eq!(got, want, "{:?} in pieces of {piece}", String::from_utf8_lossy(&src));
            }
        }
        // bytes that differ in length from the ones pushed: indexed as given
        let mut ix = Indexer::new();
        ix.push(&file("#1=IFCA();"));
        assert_eq!(ix.finish(file("#1=IFCA();#2=IFCB();")).unwrap().len(), 2);
    }
}
