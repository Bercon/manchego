//! How well the prototype's sizes rank candidates against q11's: Spearman's rank correlation over
//! random edits of one page (the search keeps a candidate when it is smaller).
//! `cargo run --release --example rank -- [edits] [page]`
use gpu_brotli::enc::{self, Params};
use gpu_brotli::{Rng, edit, q11, snapshot_pages};

fn ranks(v: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|&a, &b| v[a].partial_cmp(&v[b]).unwrap());
    let mut r = vec![0.0; v.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && v[idx[j + 1]] == v[idx[i]] {
            j += 1;
        }
        for k in i..=j {
            r[idx[k]] = (i + j) as f64 / 2.0;
        }
        i = j + 1;
    }
    r
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut c, mut va, mut vb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        c += (x - ma) * (y - mb);
        va += (x - ma) * (x - ma);
        vb += (y - mb) * (y - mb);
    }
    c / (va * vb).sqrt()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = a.first().and_then(|x| x.parse().ok()).unwrap_or(200);
    for (name, page) in snapshot_pages() {
        if a.get(1).is_some_and(|w| *w != name) || page.len() < 5000 {
            continue;
        }
        let mut r = Rng(4242);
        let edits: Vec<Vec<u8>> = (0..n).map(|_| edit(&page, &mut r)).collect();
        let q: Vec<f64> = edits.iter().map(|e| q11(e).len() as f64).collect();
        let mut s = enc::Scratch::new();
        let mut line = format!("{name:18}");
        for (label, p) in [("greedy", Params::GREEDY), ("optimal", Params::OPTIMAL)] {
            let g: Vec<f64> = edits.iter().map(|e| enc::cost_bits(e, p, &mut s) as f64).collect();
            line += &format!("  {label} rho {:.3}", pearson(&ranks(&g), &ranks(&q)));
        }
        println!("{line}");
    }
}
