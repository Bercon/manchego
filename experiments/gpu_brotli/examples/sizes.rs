use gpu_brotli::enc::{self, Params};
fn main() {
    let (mut tg, mut to, mut tq) = (0, 0, 0);
    for (name, p) in gpu_brotli::snapshot_pages() {
        let g = enc::compress(&p, Params::GREEDY).len();
        let o = enc::compress(&p, Params::OPTIMAL).len();
        let q = gpu_brotli::q11(&p).len();
        println!("{name:20} raw {:6} greedy {g:6} optimal {o:6} q11 {q:6}  opt/q11 {:.3}", p.len(), o as f64 / q as f64);
        tg += g; to += o; tq += q;
    }
    println!("total greedy {tg} optimal {to} q11 {tq}  opt/q11 {:.3}", to as f64 / tq as f64);
}
