//! The benchmark: GPU pages/s (cost-only and with streams), the CPU reference and rust-brotli q11
//! on one thread, and the sizes against q11.
//! `cargo run --release --bin bench -- [pages] [cpu_pages]` (defaults 4096, 200).

use gpu_brotli::enc::{self, Params};
use gpu_brotli::gpu::{Gpu, Mode};
use gpu_brotli::{q11, test_pages};
use std::time::Instant;

fn main() {
    let a: Vec<usize> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    let n = a.first().copied().unwrap_or(4096);
    let ncpu = a.get(1).copied().unwrap_or(200);
    let pages = test_pages(n.saturating_sub(11), 12345);
    let pages = &pages[..n.min(pages.len())];
    let raw: usize = pages.iter().map(|p| p.len()).sum();
    println!("{} pages, {:.1} KB on average", pages.len(), raw as f64 / pages.len() as f64 / 1024.0);
    let gpu = Gpu::new().expect("GPU");
    println!("GPU: {}", gpu.name);
    let sub = &pages[..ncpu.min(pages.len())];
    for (label, p) in [("greedy", Params::GREEDY), ("optimal", Params::OPTIMAL)] {
        gpu.encode(&pages[..64.min(pages.len())], p, false); // warm up
        let c = gpu.encode(pages, p, false);
        let w = gpu.encode(pages, p, true);
        assert_eq!(c.bits, w.bits);
        println!(
            "{label:8} GPU cost-only {:9.0} pages/s ({:.3} s, {} dispatches)   with streams {:9.0} pages/s ({:.3} s)",
            pages.len() as f64 / c.seconds,
            c.seconds,
            c.chunks,
            pages.len() as f64 / w.seconds,
            w.seconds
        );
        let sp = gpu.encode_with(pages, p, false, Mode::Split);
        assert_eq!(sp.bits, c.bits);
        let st = gpu.encode_with(pages, p, false, Mode::SplitTimed);
        let ss = st.stage_seconds;
        println!(
            "{label:8} GPU split (match search per position), cost-only {:9.0} pages/s ({:.3} s); stages timed: chain {:.3} s, match {:.3} s, parse {:.3} s, emit {:.3} s",
            pages.len() as f64 / sp.seconds,
            sp.seconds,
            ss[0], ss[1], ss[2], ss[3]
        );
        let wg = gpu.encode_with(pages, p, false, Mode::Wg);
        println!("{label:8} (workgroup, cost-only: packing and upload {:.3} s, submit to read back {:.3} s)", wg.upload_seconds, wg.wait_seconds);
        assert_eq!(wg.bits, c.bits);
        let ww = gpu.encode_with(pages, p, true, Mode::Wg);
        assert_eq!(ww.bits, c.bits);
        let wt = gpu.encode_with(pages, p, false, Mode::WgTimed);
        let ss = wt.stage_seconds;
        println!(
            "{label:8} GPU workgroup parse, cost-only {:9.0} pages/s ({:.3} s), with streams {:9.0} pages/s; stages timed: chain {:.3} s, match {:.3} s, parse {:.3} s, emit {:.3} s",
            pages.len() as f64 / wg.seconds,
            wg.seconds,
            pages.len() as f64 / ww.seconds,
            ss[0], ss[1], ss[2], ss[3]
        );
        let sh = gpu.encode_with(pages, p, false, Mode::Sh);
        assert_eq!(sh.bits, c.bits);
        let sw = gpu.encode_with(pages, p, true, Mode::Sh);
        assert_eq!(sw.bits, c.bits);
        let st = gpu.encode_with(pages, p, false, Mode::ShTimed);
        let ss = st.stage_seconds;
        println!(
            "{label:8} GPU workgroup parse, nodes in workgroup memory, cost-only {:9.0} pages/s ({:.3} s), with streams {:9.0} pages/s; stages timed: chain {:.3} s, match {:.3} s, parse {:.3} s, emit {:.3} s",
            pages.len() as f64 / sh.seconds,
            sh.seconds,
            pages.len() as f64 / sw.seconds,
            ss[0], ss[1], ss[2], ss[3]
        );
        let mut s = enc::Scratch::new();
        let t = Instant::now();
        let mut bits = Vec::new();
        for pg in sub {
            bits.push(enc::cost_bits(pg, p, &mut s));
        }
        let el = t.elapsed().as_secs_f64();
        assert_eq!(bits[..], c.bits[..sub.len()], "CPU and GPU sizes differ");
        println!("{label:8} CPU reference, 1 thread {:9.0} pages/s ({:.3} ms a page, {} pages)", sub.len() as f64 / el, el * 1e3 / sub.len() as f64, sub.len());
    }
    let t = Instant::now();
    let q: Vec<usize> = sub.iter().map(|pg| q11(pg).len()).collect();
    let el = t.elapsed().as_secs_f64();
    println!("rust-brotli q11, 1 thread {:9.0} pages/s ({:.3} ms a page)", sub.len() as f64 / el, el * 1e3 / sub.len() as f64);
    let qt: usize = q.iter().sum();
    for (label, p) in [("greedy", Params::GREEDY), ("optimal", Params::OPTIMAL)] {
        let b = gpu.encode(sub, p, false);
        let t: usize = b.bits.iter().map(|&x| x.div_ceil(8) as usize).sum();
        println!("{label:8} size {t} bytes vs q11 {qt}: {:.3}x", t as f64 / qt as f64);
    }
    println!("(CPU timings indicative only: other benchmarks were running on this machine)");
}
