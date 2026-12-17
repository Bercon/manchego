use gpu_brotli::enc::{self, Params};
use gpu_brotli::{decode, snapshot_pages, test_pages};

#[test]
fn roundtrip_snapshots() {
    for (name, p) in snapshot_pages() {
        for params in [Params::GREEDY, Params::OPTIMAL] {
            let s = enc::compress(&p, params);
            let d = decode(&s).unwrap_or_else(|e| panic!("{name} {params:?}: {e}"));
            assert!(d == p, "{name} {params:?}: wrong bytes");
            let mut sc = enc::Scratch::new();
            assert_eq!(enc::cost_bits(&p, params, &mut sc).div_ceil(8) as usize, s.len());
        }
    }
}

#[test]
fn roundtrip_edits() {
    for (k, p) in test_pages(300, 7).iter().enumerate() {
        for params in [Params::GREEDY, Params::OPTIMAL] {
            let s = enc::compress(p, params);
            let d = decode(&s).unwrap_or_else(|e| panic!("page {k} {params:?}: {e}"));
            assert!(&d == p, "page {k} {params:?}: wrong bytes");
        }
    }
}

#[test]
fn small_inputs() {
    for p in [&b"a"[..], b"ab", b"aaaa", b"abcabcabcabc", b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0x"] {
        for params in [Params::GREEDY, Params::OPTIMAL] {
            let s = enc::compress(p, params);
            assert_eq!(decode(&s).unwrap(), p);
        }
    }
}
