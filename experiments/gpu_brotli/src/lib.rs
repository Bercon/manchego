//! Experiment G1: a subset Brotli encoder on the CPU (`enc`, the reference) and on the GPU (`gpu`).

pub mod enc;
pub mod gpu;

use std::path::Path;

/// The snapshot pages in the repository's tests/snapshots (the first line, a size, dropped).
pub fn snapshot_pages() -> Vec<(String, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/snapshots");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .expect("tests/snapshots")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "html"))
        .collect();
    v.sort();
    v.into_iter()
        .map(|p| {
            let b = std::fs::read(&p).unwrap();
            let nl = b.iter().position(|&c| c == b'\n').map_or(0, |i| i + 1);
            (p.file_stem().unwrap().to_string_lossy().into_owned(), b[nl..].to_vec())
        })
        .collect()
}

/// A small deterministic generator (xorshift64*).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A random small edit, like the search's candidates: a byte changed, a few bytes deleted, a few
/// copied from elsewhere in the page inserted, or a short range swapped with its neighbour.
pub fn edit(page: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut p = page.to_vec();
    let n = p.len();
    match r.below(4) {
        0 => {
            let i = r.below(n);
            p[i] = page[r.below(n)];
        }
        1 => {
            let i = r.below(n - 8);
            let k = 1 + r.below(6);
            p.drain(i..i + k);
        }
        2 => {
            let i = r.below(n);
            let j = r.below(n - 8);
            let k = 1 + r.below(8);
            let ins: Vec<u8> = page[j..j + k].to_vec();
            p.splice(i..i, ins);
        }
        _ => {
            let a = r.below(n - 40);
            let k = 2 + r.below(18);
            let (x, y) = (page[a..a + k].to_vec(), page[a + k..a + 2 * k].to_vec());
            p[a..a + k].copy_from_slice(&y);
            p[a + k..a + 2 * k].copy_from_slice(&x);
        }
    }
    p
}

/// The pages and `extra` random edits of them.
pub fn test_pages(extra: usize, seed: u64) -> Vec<Vec<u8>> {
    let base: Vec<Vec<u8>> = snapshot_pages().into_iter().map(|(_, p)| p).collect();
    let mut r = Rng(seed | 1);
    let mut v = base.clone();
    for k in 0..extra {
        let b = &base[k % base.len()];
        let mut p = edit(b, &mut r);
        if r.below(2) == 0 {
            p = edit(&p, &mut r);
        }
        v.push(p);
    }
    v
}

/// Decodes a Brotli stream.
pub fn decode(s: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    brotli_decompressor::BrotliDecompress(&mut std::io::Cursor::new(s), &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// rust-brotli quality 11 as manchego runs it (generic mode, window 16, Zopfli passes 3,
/// candidates 5, refine 1000).
pub fn q11(d: &[u8]) -> Vec<u8> {
    let mut p = brotli::enc::BrotliEncoderParams::default();
    p.quality = 11;
    p.lgwin = 16;
    p.zopfli_passes = 3;
    p.zopfli_candidates = 5;
    p.refine_iterations = 1000;
    p.mode = brotli::enc::backward_references::BrotliEncoderMode::BROTLI_MODE_GENERIC;
    let mut out = Vec::new();
    brotli::BrotliCompress(&mut std::io::Cursor::new(d), &mut out, &p).unwrap();
    out
}
