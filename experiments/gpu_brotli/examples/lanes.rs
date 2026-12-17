//! The pages-per-workgroup sweep: parse_mp's lanes per page against pages/s.
use gpu_brotli::enc::Params;
use gpu_brotli::gpu::{Gpu, Mode};
fn main() {
    let n: usize = std::env::args().nth(1).and_then(|x| x.parse().ok()).unwrap_or(16384);
    let pages = gpu_brotli::test_pages(n - 11, 12345);
    let gpu = Gpu::new().unwrap();
    let base = gpu.encode_with(&pages, Params::OPTIMAL, false, Mode::Wg);
    for lp in [1, 2, 4, 8, 16, 32] {
        let a = gpu.encode_with(&pages, Params::OPTIMAL, false, Mode::Mp(lp));
        assert_eq!(a.bits, base.bits);
        let t = gpu.encode_with(&pages, Params::OPTIMAL, false, Mode::MpTimed(lp));
        println!("lanes per page {lp:2}: {:8.0} pages/s, parse {:.3} s", pages.len() as f64 / a.seconds, t.stage_seconds[2]);
    }
}
