//! `cargo run --release -- [extra pages] [font]`: the snapshot pages and random edits of them
//! through the GPU and the CPU; checks every GPU stream decodes to its page and compares sizes.
use gpu_brotli_q11::*;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let extra: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mode = if args.iter().any(|a| a == "font") { Mode::Font } else { Mode::Generic };
    let arena: usize = std::env::var("G2_ARENA_MB").ok().and_then(|s| s.parse().ok()).unwrap_or(48) << 20;
    let pages = test_pages(extra, 1);
    let gpu = Gpu::new(arena).expect("CUDA");
    let p = JobParams::default();
    let jobs: Vec<(&[u8], Mode)> = pages.iter().map(|d| (&d[..], mode)).collect();
    let max_page = pages.iter().map(|d| d.len()).max().unwrap();
    let batch = gpu.max_batch(max_page, 0.6);
    let t = Instant::now();
    let outs = gpu.compress(&jobs, p, batch).expect("launch");
    let dt = t.elapsed().as_secs_f64();
    println!("{} pages ({:?}), batch {batch}: GPU {:.3} s, {:.1} pages/s", pages.len(), mode, dt, pages.len() as f64 / dt);
    let (mut sum_g, mut sum_c, mut same, mut bad, mut fallback) = (0usize, 0usize, 0, 0, 0);
    for (i, (d, o)) in pages.iter().zip(&outs).enumerate() {
        let c = cpu(d, mode, p);
        let g = match &o.stream {
            Some(g) => g.clone(),
            None => {
                fallback += 1;
                println!("page {i}: err {:#x}, CPU fallback", o.err);
                c.clone()
            }
        };
        match decode(&g) {
            Ok(x) if x == *d => {}
            Ok(_) => { bad += 1; println!("page {i}: decodes to other bytes"); }
            Err(e) => { bad += 1; println!("page {i}: does not decode: {e}"); }
        }
        if g == c { same += 1; }
        if i < 11 || g.len() != c.len() && i < 40 {
            println!("page {i:4}: {:6} bytes, GPU {:6}, CPU {:6}{}", d.len(), g.len(), c.len(), if g == c { "  same" } else { "" });
        }
        sum_g += g.len();
        sum_c += c.len();
    }
    println!("GPU {sum_g} bytes, CPU {sum_c} ({:+.3}%), byte-identical {same}/{}, bad {bad}, CPU fallback {fallback}",
        100.0 * (sum_g as f64 / sum_c as f64 - 1.0), pages.len());
}
