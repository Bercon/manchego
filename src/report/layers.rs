//! The report's layers of how the page is packed: Brotli's heat, copies and dictionary words, PPMd's
//! predictions.

use super::{Layer, LayerData, Report, Span};

/// The heat layers: bits per byte, the copies and the dictionary words.
pub(super) fn heat_layers(report: &mut Report, heat: &crate::heat::Heat) {
    use crate::heat::Kind as H;
    let total = heat.total_bits();
    let literal_bits: f64 = heat.bits.iter().zip(&heat.kind).filter(|(_, k)| **k == H::Literal).map(|(&b, _)| b as f64).sum();
    let literals = heat.kind.iter().filter(|&&k| k == H::Literal).count();
    report.add_layer(Layer {
        id: "heat".into(),
        title: "Brotli heat".into(),
        description: format!(
            "The bits the stream spends on each byte: {:.0} B in all; the rest of the {} B stream describes its codes. Literals: {literals} bytes, {:.0} B; copies and dictionary words: the rest.",
            total / 8.0,
            heat.stream_bytes,
            literal_bits / 8.0
        ),
        visible: false,
        data: LayerData::Bytes { unit: "bits".into(), values: heat.bits.clone(), diverging: false },
    });
    let spans = |kind: H| -> Vec<Span> {
        heat.refs
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| {
                let (c, d, x) = r.parts;
                let cost = format!("{} bits = {c} command + {d} distance + {x} extra", r.bits());
                let label = match (kind, r.word) {
                    (H::Copy, _) => format!(
                        "copy of {} B from {} B back (bytes {}–{}): {cost}",
                        r.len,
                        r.distance,
                        r.at.saturating_sub(r.distance),
                        r.at.saturating_sub(r.distance) + r.len,
                    ),
                    (_, Some((len, id, t))) => format!("dictionary {}: {cost}", super::dict_word_label(len, id, t)),
                    _ => format!("dictionary word of {} B: {cost}", r.len),
                };
                Span { start: r.at, end: r.at + r.len, label }
            })
            .collect()
    };
    let copies = spans(H::Copy);
    let words = spans(H::Dict);
    report.add_layer(Layer {
        id: "copies".into(),
        title: "Brotli copies".into(),
        description: format!("{} copies of earlier bytes.", copies.len()),
        visible: false,
        data: LayerData::Spans { color: "#4fb3ff".into(), spans: copies },
    });
    report.add_layer(Layer {
        id: "dict".into(),
        title: "Brotli dictionary".into(),
        description: format!("{} words from Brotli's built-in dictionary.", words.len()),
        visible: false,
        data: LayerData::Spans { color: "#c792ea".into(), spans: words },
    });
}

/// PPMd's layers: bits per byte, the bytes it guessed, those it hadn't seen after their context, and
/// each byte's prediction.
pub(super) fn trace_layers(report: &mut Report, t: &crate::heat::Trace) {
    let page = report.page.clone().into_bytes();
    let bits =
        |f: &dyn Fn(usize) -> bool| -> f64 { t.steps.iter().enumerate().filter(|(i, _)| f(*i)).map(|(_, s)| f64::from(s.bits())).sum() };
    let guessed = |i: usize| t.steps[i].guesses[0].0 == page[i];
    let total = bits(&|_| true);
    report.add_layer(Layer {
        id: "heat".into(),
        title: "PPMd heat".into(),
        description: format!(
            "The bits PPMd spends on each byte: {:.0} B in all; the rest of the {} B is its two parameters and its end.",
            total / 8.0,
            t.data_bytes
        ),
        visible: false,
        data: LayerData::Bytes { unit: "bits".into(), values: t.steps.iter().map(|s| s.bits()).collect(), diverging: false },
    });
    // runs of bytes guessed right (no labels: the contexts' table in the tooltip says it)
    let mut runs: Vec<Span> = Vec::new();
    let mut at = 0;
    while at < page.len() {
        let end = (at..page.len()).find(|&i| !guessed(i)).unwrap_or(page.len());
        if end > at {
            runs.push(Span { start: at, end, label: String::new() });
        }
        at = end + 1;
    }
    let n = (0..page.len()).filter(|&i| guessed(i)).count();
    report.add_layer(Layer {
        id: "guessed".into(),
        title: "Guessed right".into(),
        description: format!(
            "{n} of {} bytes ({:.0}%) were what the model found likeliest: {:.0} B in all.",
            page.len(),
            100.0 * n as f64 / page.len().max(1) as f64,
            bits(&guessed) / 8.0
        ),
        visible: false,
        data: LayerData::Spans { color: "#4fb3ff".into(), spans: runs },
    });
    let new = |i: usize| t.steps[i].escapes > 0;
    let spans: Vec<Span> = (0..page.len()).filter(|&i| new(i)).map(|i| Span { start: i, end: i + 1, label: String::new() }).collect();
    let escape_bits: f64 = t.steps.iter().map(|s| f64::from(s.escape_bits)).sum();
    report.add_layer(Layer {
        id: "new".into(),
        title: "New after its context".into(),
        description: format!(
            "{} bytes the model hadn't seen after the bytes before them: {:.0} B in all, {:.0} B of it to say so.",
            spans.len(),
            bits(&new) / 8.0,
            escape_bits / 8.0
        ),
        visible: false,
        data: LayerData::Spans { color: "#c792ea".into(), spans },
    });
    report.add_layer(Layer {
        id: "contexts".into(),
        title: "Context length".into(),
        description: format!("How many of the bytes before it gave each byte away, up to {} (the order). Longer is cheaper.", t.order),
        visible: false,
        data: LayerData::Contexts(t.steps.clone()),
    });
}
