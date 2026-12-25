//! search.svg: the size search's best and current cost over the steps.

use crate::project::float_repr;

fn ticks(lo: f64, hi: f64, n: f64) -> Vec<f64> {
    let span = (hi - lo).max(1.0);
    let raw = span / n;
    let mag = if raw >= 1.0 { 10f64.powi((raw as i64).to_string().len() as i32) / 10.0 } else { 1.0 };
    let step = [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * mag).find(|&s| s >= raw).unwrap();
    let first = -(-lo / step).floor() * step;
    let count = ((hi - first) / step).floor() as i64 + 1;
    (0..count.max(0)).map(|k| first + k as f64 * step).collect()
}

fn g(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e16 { format!("{}", v as i64) } else { format!("{v}") }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#x27;")
}

/// Best and current cost over the steps, the polish result and the
/// written .cmd size (label: its file name).
pub fn search_plot(history: &[(usize, usize, usize)], polished: usize, fin: usize, cmd_name: &str, title: &str) -> String {
    let (w, h, left, right, top, bottom) = (860.0, 420.0, 64.0, 150.0, 40.0, 44.0);
    let xmax = (history.last().unwrap().0 as f64).max(1.0);
    let ys: Vec<f64> = history.iter().flat_map(|&(_, b, c)| [b as f64, c as f64]).chain([polished as f64, fin as f64]).collect();
    let lo = ys.iter().copied().fold(f64::MAX, f64::min) - 2.0;
    let hi = ys.iter().copied().fold(f64::MIN, f64::max) + 2.0;
    let x = |s: f64| left + (w - left - right) * s / xmax;
    let y = |v: f64| top + (h - top - bottom) * (hi - v) / (hi - lo);
    let line = |pts: &[(f64, f64)], color: &str, width: u32| {
        let p: Vec<String> = pts.iter().map(|&(a, b)| format!("{:.1},{:.1}", x(a), y(b))).collect();
        format!(r#"<polyline fill="none" stroke="{color}" stroke-width="{width}" stroke-linejoin="round" points="{}"/>"#, p.join(" "))
    };
    let mut best_steps: Vec<(f64, f64)> = Vec::new();
    for &(s, b, _) in history {
        if let Some(&(_, prev)) = best_steps.last() {
            best_steps.push((s as f64, prev));
        }
        best_steps.push((s as f64, b as f64));
    }
    let mut out = vec![
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="Segoe UI, sans-serif" font-size="12">"#
        ),
        format!(r##"<rect width="{w}" height="{h}" fill="#fff"/>"##),
        format!(r##"<text x="{left}" y="22" font-size="14" fill="#222">{}</text>"##, escape(title)),
    ];
    for v in ticks(lo, hi, 5.0) {
        out.push(format!(r##"<line x1="{left}" x2="{}" y1="{:.1}" y2="{:.1}" stroke="#eee"/>"##, w - right, y(v), y(v)));
        out.push(format!(r##"<text x="{}" y="{:.1}" text-anchor="end" fill="#666">{}</text>"##, left - 6.0, y(v) + 4.0, g(v)));
    }
    for v in ticks(0.0, xmax, 5.0) {
        let anchor = if x(v) > w - right - 30.0 { "end" } else { "middle" };
        out.push(format!(r##"<text x="{:.1}" y="{}" text-anchor="{anchor}" fill="#666">{}</text>"##, x(v), h - bottom + 16.0, g(v)));
    }
    out.push(format!(
        r##"<text x="{}" y="{}" text-anchor="middle" fill="#666">steps</text>"##,
        float_repr((left + w - right) / 2.0),
        h - 8.0
    ));
    out.push(format!(r##"<line x1="{left}" x2="{}" y1="{}" y2="{}" stroke="#999"/>"##, w - right, h - bottom, h - bottom));
    let cur: Vec<(f64, f64)> = history.iter().map(|&(a, _, c)| (a as f64, c as f64)).collect();
    out.push(line(&cur, "#bbb", 1));
    out.push(line(&best_steps, "#2563eb", 2));
    let last_best = history.last().unwrap().1;
    let mut labels = vec![(y(last_best as f64), "#2563eb", format!("best {last_best}"))];
    for (v, color, label) in [(polished, "#16a34a", format!("polish {polished}")), (fin, "#dc2626", format!("{cmd_name} {fin}"))] {
        out.push(format!(
            r#"<line x1="{left}" x2="{}" y1="{:.1}" y2="{:.1}" stroke="{color}" stroke-dasharray="4 3"/>"#,
            w - right,
            y(v as f64),
            y(v as f64)
        ));
        labels.push((y(v as f64), color, label));
    }
    labels.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(b.1)).then(a.2.cmp(&b.2)));
    let mut last: Option<f64> = None;
    for (ly, color, label) in labels {
        let ly = last.map_or(ly, |l| ly.max(l + 14.0));
        out.push(format!(r#"<text x="{}" y="{:.1}" fill="{color}">{label}</text>"#, w - right + 6.0, ly + 4.0));
        last = Some(ly);
    }
    out.push(format!(r##"<text x="{}" y="{}" fill="#999">grey: current</text>"##, w - right + 6.0, top + 4.0));
    out.push("</svg>\n".into());
    out.join("\n")
}
