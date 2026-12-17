//! The benchmark: GPU pages/s (cost-only and with streams) in each dispatch shape, the CPU
//! reference and rust-brotli q11 on one thread, and the sizes against q11, on two batches: a mix
//! of the snapshot pages and their edits, and edits of one page (what a search sends).
//! `cargo run --release --bin bench -- [pages] [cpu_pages]` (defaults 16384, 20).

use gpu_brotli::enc::{self, Params};
use gpu_brotli::gpu::{Gpu, Mode};
use gpu_brotli::{Rng, edit, q11, snapshot_pages, test_pages};
use std::time::Instant;

fn run(gpu: &Gpu, title: &str, pages: &[Vec<u8>], ncpu: usize) {
    let raw: usize = pages.iter().map(|p| p.len()).sum();
    println!("\n== {title}: {} pages, {:.1} KB on average", pages.len(), raw as f64 / pages.len() as f64 / 1024.0);
    let sub = &pages[..ncpu.min(pages.len())];
    for (label, p) in [("greedy", Params::GREEDY), ("optimal", Params::OPTIMAL)] {
        gpu.encode_with(&pages[..64.min(pages.len())], p, false, Mode::Fused); // warm up
        let mut reference: Option<Vec<u32>> = None;
        for (name, mode, timed) in [
            ("one page per invocation", Mode::Fused, None),
            ("split: match search per position", Mode::Split, Some(Mode::SplitTimed)),
            ("parse one workgroup (32 lanes) per page", Mode::Wg, Some(Mode::WgTimed)),
            ("parse 4 pages per workgroup, 8 lanes each", Mode::Mp(8), Some(Mode::MpTimed(8))),
        ] {
            let c = gpu.encode_with(pages, p, false, mode);
            let w = gpu.encode_with(pages, p, true, mode);
            assert_eq!(c.bits, w.bits);
            match &reference {
                Some(r) => assert_eq!(r, &c.bits, "{name}: sizes differ"),
                None => reference = Some(c.bits.clone()),
            }
            let stages = timed.map_or(String::new(), |t| {
                let s = gpu.encode_with(pages, p, false, t).stage_seconds;
                format!("  [stages: chain {:.3}, match {:.3}, parse {:.3}, emit {:.3} s]", s[0], s[1], s[2], s[3])
            });
            println!(
                "{label:8} GPU {name:42} cost-only {:7.0} pages/s, with streams {:7.0} pages/s{stages}",
                pages.len() as f64 / c.seconds,
                pages.len() as f64 / w.seconds
            );
        }
        let reference = reference.unwrap();
        if !sub.is_empty() {
            let mut s = enc::Scratch::new();
            let t = Instant::now();
            let bits: Vec<u32> = sub.iter().map(|pg| enc::cost_bits(pg, p, &mut s)).collect();
            let el = t.elapsed().as_secs_f64();
            assert_eq!(bits[..], reference[..sub.len()], "CPU and GPU sizes differ");
            println!("{label:8} CPU reference, 1 thread {:7.0} pages/s ({:.2} ms a page)", sub.len() as f64 / el, el * 1e3 / sub.len() as f64);
        }
        let t: usize = reference.iter().map(|&x| x.div_ceil(8) as usize).sum();
        println!("{label:8} total {t} bytes, {:.0} a page", t as f64 / pages.len() as f64);
    }
    if !sub.is_empty() {
        let t = Instant::now();
        let q: usize = sub.iter().map(|pg| q11(pg).len()).sum();
        let el = t.elapsed().as_secs_f64();
        println!("rust-brotli q11, 1 thread {:7.0} pages/s ({:.2} ms a page)", sub.len() as f64 / el, el * 1e3 / sub.len() as f64);
        for (label, p) in [("greedy", Params::GREEDY), ("optimal", Params::OPTIMAL)] {
            let mut s = enc::Scratch::new();
            let b: usize = sub.iter().map(|pg| enc::cost_bits(pg, p, &mut s).div_ceil(8) as usize).sum();
            println!("{label:8} size against q11 on the first {} pages: {b} / {q} bytes = {:.3}x", sub.len(), b as f64 / q as f64);
        }
    }
}

fn main() {
    let a: Vec<usize> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    let n = a.first().copied().unwrap_or(16384);
    let ncpu = a.get(1).copied().unwrap_or(20);
    let gpu = Gpu::new().expect("GPU");
    println!("GPU: {}", gpu.name);
    let mixed = test_pages(n.saturating_sub(11), 12345);
    run(&gpu, "the snapshot pages and their edits", &mixed[..n.min(mixed.len())], ncpu);
    let (name, big) = snapshot_pages().into_iter().max_by_key(|p| p.1.len()).unwrap();
    let mut r = Rng(99);
    let edits: Vec<Vec<u8>> = (0..n).map(|_| edit(&big, &mut r)).collect();
    run(&gpu, &format!("edits of {name}"), &edits, ncpu);
    println!("\n(CPU timings indicative only: other benchmarks were running on this machine)");
}
