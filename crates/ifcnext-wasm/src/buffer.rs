//! What the two geometry buffers share: the one of [`crate::meshes`] and the
//! chunks of [`crate::stream`]. Both start with a JSON header, pad it to four
//! bytes and hold two batches, opaque (0) and transparent (1).

/// Colours with a lower alpha go to the transparent batch, the others to the opaque one.
pub(crate) const OPAQUE_ALPHA: f32 = 0.999;
/// The `u32` length of the JSON at the start of a buffer.
pub(crate) const HEAD_LEN_BYTES: usize = 4;

/// `n` rounded up to a multiple of 4 (the data sections are 4-byte aligned).
pub(crate) fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// Triangles drawn together. Positions are `f32` in the whole buffer, and
/// `f64` in a chunk until it is written, so quantising loses nothing extra.
#[derive(Default)]
pub(crate) struct Batch<T> {
    /// `x, y, z` per vertex.
    pub(crate) pos: Vec<T>,
    /// `r, g, b, a` per vertex.
    pub(crate) col: Vec<u8>,
    /// Three vertices per triangle.
    pub(crate) idx: Vec<u32>,
}

impl<T> Batch<T> {
    pub(crate) fn vertices(&self) -> usize {
        self.pos.len() / 3
    }
    pub(crate) fn triangles(&self) -> usize {
        self.idx.len() / 3
    }
}

/// The start of a buffer: the length of `head`, `head` itself and spaces up to
/// the data section, with room for the `data_len` bytes that follow.
pub(crate) fn start_buffer(head: &str, data_len: usize) -> Vec<u8> {
    let data_start = align4(HEAD_LEN_BYTES + head.len());
    let mut out = Vec::with_capacity(data_start + data_len);
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(head.as_bytes());
    out.resize(data_start, b' ');
    out
}
