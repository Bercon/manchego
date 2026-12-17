//! `cargo run --release -- [extra pages] [font]`: the snapshot pages and random edits of them
//! through the GPU and the CPU; checks every GPU stream decodes to its page and compares sizes.
use gpu_brotli_q11::*;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let extra: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let nocpu = args.iter().any(|a| a == "nocpu");
    let mode = if args.iter().any(|a| a == "font") { Mode::Font } else { Mode::Generic };
    let pages = test_pages(extra, 1);
    let gpu = Gpu::new().expect("CUDA");
    let p = JobParams::default();
    let jobs: Vec<(&[u8], Mode)> = pages.iter().map(|d| (&d[..], mode)).collect();
    let t = Instant::now();
    let outs = gpu.compress(&jobs, p).expect("launch");
    let dt = t.elapsed().as_secs_f64();
    println!("{} pages ({:?}): GPU {:.3} s, {:.1} pages/s", pages.len(), mode, dt, pages.len() as f64 / dt);
    let (mut sum_g, mut sum_c, mut same, mut bad, mut fallback) = (0usize, 0usize, 0, 0, 0);
    for (i, (d, o)) in pages.iter().zip(&outs).enumerate() {
        let c = if nocpu { o.stream.clone().unwrap_or_default() } else { cpu(d, mode, p) };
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
    let mut st = [0f64; 6];
    let mut peak_per_byte: f64 = 0.0;
    let mut peak_max = 0u64;
    for (d, o) in pages.iter().zip(&outs) {
        let c = o.stats;
        if c[5] == 0 || o.err != 0 { continue; }
        let parts = [c[7] - c[1], c[2] - c[7], c[3] - c[2], c[4] - c[3], c[5] - c[4]];
        for (k, v) in parts.iter().enumerate() { st[k] += *v as f64; }
        st[5] += (c[5] - c[1]) as f64;
        peak_per_byte = peak_per_byte.max((c[0] as f64 - 655360.0) / d.len() as f64);
        peak_max = peak_max.max(c[0]);
    }
    let names = ["setup+hasher", "match finding", "zopfli passes", "metablock build", "store"];
    for (k, nme) in names.iter().enumerate() {
        println!("  {nme:16} {:5.1}%  {:8.2} Mcycles/page", 100.0 * st[k] / st[5], st[k] / pages.len() as f64 / 1e6);
    }
    println!("  arena peak: max {:.2} MB, max {:.0} bytes per input byte past 640 KB", peak_max as f64 / 1048576.0, peak_per_byte);
    println!("GPU {sum_g} bytes, CPU {sum_c} ({:+.3}%), byte-identical {same}/{}, bad {bad}, CPU fallback {fallback}",
        100.0 * (sum_g as f64 / sum_c as f64 - 1.0), pages.len());
}
