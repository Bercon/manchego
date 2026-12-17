use gpu_brotli::enc::{self, Params};
use gpu_brotli::{decode, gpu::Gpu, test_pages};

fn check(params: Params) {
    let gpu = Gpu::new().expect("a GPU adapter");
    let pages = test_pages(200, 11);
    let b = gpu.encode(&pages, params, true);
    let c = gpu.encode(&pages, params, false);
    for (k, p) in pages.iter().enumerate() {
        let r = enc::compress(p, params);
        let g = &b.streams[k];
        assert_eq!(b.bits[k].div_ceil(8) as usize, r.len(), "page {k}: size");
        assert_eq!(b.bits[k], c.bits[k], "page {k}: cost-only size");
        assert!(g == &r, "page {k}: stream differs from the CPU reference");
        assert!(&decode(g).unwrap() == p, "page {k}: decodes wrong");
    }
}

#[test]
fn gpu_greedy_matches_cpu() {
    check(Params::GREEDY);
}

#[test]
fn gpu_optimal_matches_cpu() {
    check(Params::OPTIMAL);
}

#[test]
fn gpu_split_matches_fused() {
    use gpu_brotli::gpu::Mode;
    let gpu = Gpu::new().expect("a GPU adapter");
    let pages = test_pages(100, 5);
    for params in [Params::GREEDY, Params::OPTIMAL] {
        let a = gpu.encode_with(&pages, params, true, Mode::Fused);
        let b = gpu.encode_with(&pages, params, true, Mode::Split);
        assert_eq!(a.bits, b.bits);
        assert_eq!(a.streams, b.streams);
    }
}

#[test]
fn gpu_workgroup_parse_matches_fused() {
    use gpu_brotli::gpu::Mode;
    let gpu = Gpu::new().expect("a GPU adapter");
    let pages = test_pages(100, 9);
    for params in [Params::GREEDY, Params::OPTIMAL] {
        let a = gpu.encode_with(&pages, params, true, Mode::Fused);
        let b = gpu.encode_with(&pages, params, true, Mode::Wg);
        assert_eq!(a.bits, b.bits);
        assert_eq!(a.streams, b.streams);
        for lp in [1, 2, 4, 8, 16, 32] {
            let d = gpu.encode_with(&pages, params, true, Mode::Mp(lp));
            assert_eq!(a.bits, d.bits, "lanes per page {lp}");
            assert_eq!(a.streams, d.streams, "lanes per page {lp}");
        }
        let c = gpu.encode_with(&pages, params, true, Mode::Sh);
        assert_eq!(a.bits, c.bits);
        assert_eq!(a.streams, c.streams);
    }
}
