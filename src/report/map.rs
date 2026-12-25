//! Which source token each page token came from, by matching token sequences.
//!
//! The page and a readable print of the same code pair up by alignment (align.rs). The readable
//! print and the source files don't keep their order: the search reorders declarations and
//! statements, the passes inline functions into their callers and fold expressions, tokens are
//! replaced by their values. So that step is **seed and extend**:
//!
//! 1. anchors: a run of K tokens of the readable print that occurs in the sources; of the places
//!    it occurs, the one whose match runs longest, preferring the one that goes on from the
//!    previous match and the region's own files; extended forward and back while the tokens agree;
//! 2. tokens that occur only once in the sources match wherever the readable print has them;
//! 3. the tokens left between two matches in the same file get the source tokens between them,
//!    spread evenly (approximate: a folded expression, a token replaced by its value).
//!
//! Numbers compare by value (`1.0`, `1.`, `1e0`), strings by their contents (the quotes may
//! differ).

use super::Kind;
use std::collections::HashMap;

/// Tokens in a run that anchors a match.
const K: usize = 3;
/// More places than this for an anchor: too common to choose among, unless one goes on from the
/// previous match.
const MAX_PLACES: usize = 256;

/// A source token: its document, its byte range there and whether matching prefers its document.
#[derive(Clone, Copy, Debug)]
pub struct SrcTok {
    pub doc: usize,
    pub start: usize,
    pub end: usize,
    pub own: bool,
}

/// How a readable token matched: the source token's index, and whether it is exact (the same
/// token) or approximate (in a gap).
pub type Match = Option<(usize, bool)>;

/// The comparison key of a token: numbers by value, whole string literals by their contents.
pub fn key(kind: Kind, text: &str) -> String {
    match kind {
        Kind::Num => {
            let t =
                if text.starts_with("0x") || text.starts_with("0X") { text } else { text.trim_end_matches(['u', 'i', 'f', 'h', 'U', 'F']) };
            match t.parse::<f64>() {
                Ok(v) => format!("#{v}"),
                Err(_) => text.to_string(),
            }
        }
        Kind::Str => {
            let b = text.as_bytes();
            if b.len() >= 2 && matches!(b[0], b'`' | b'"' | b'\'') && b[b.len() - 1] == b[0] {
                format!("\"{}", &text[1..text.len() - 1])
            } else {
                text.to_string()
            }
        }
        _ => text.to_string(),
    }
}

/// Matches `readable` (comparison keys) with `source` (keys, and each token's place): for each
/// readable token, the source token it came from.
pub fn seed_extend(readable: &[String], source: &[(String, SrcTok)]) -> Vec<Match> {
    // keys as numbers
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut id = |s: &str| -> u32 {
        if let Some(&n) = ids.get(s) {
            return n;
        }
        let n = ids.len() as u32;
        ids.insert(s.to_string(), n);
        n
    };
    let r: Vec<u32> = readable.iter().map(|k| id(k)).collect();
    let s: Vec<u32> = source.iter().map(|(k, _)| id(k)).collect();
    let doc = |p: usize| source[p].1.doc;
    let mut runs: HashMap<[u32; K], Vec<usize>> = HashMap::new();
    for p in 0..s.len().saturating_sub(K - 1) {
        if doc(p) == doc(p + K - 1) {
            runs.entry([s[p], s[p + 1], s[p + 2]]).or_default().push(p);
        }
    }
    let mut out: Vec<Match> = vec![None; r.len()];
    // 1. anchors, extended
    let mut next: Option<usize> = None; // the source token after the previous match
    let mut j = 0;
    while j + K <= r.len() {
        let Some(places) = runs.get(&[r[j], r[j + 1], r[j + 2]]) else {
            j += 1;
            continue;
        };
        let reach = |p: usize| -> usize {
            let mut n = 0;
            while j + n < r.len() && p + n < s.len() && r[j + n] == s[p + n] && doc(p + n) == doc(p) && out[j + n].is_none() {
                n += 1;
            }
            n
        };
        let goes_on = |p: usize| next.is_some_and(|q| p >= q && p < q + 16 && doc(p) == doc(q.min(s.len() - 1)));
        let candidates: Vec<usize> =
            if places.len() > MAX_PLACES { places.iter().copied().filter(|&p| goes_on(p)).collect() } else { places.clone() };
        let best = candidates
            .into_iter()
            .map(|p| {
                (
                    reach(p) * 4
                        + if Some(p) == next {
                            8
                        } else if goes_on(p) {
                            4
                        } else {
                            0
                        }
                        + if source[p].1.own { 2 } else { 0 },
                    p,
                )
            })
            .max_by_key(|&(score, p)| (score, std::cmp::Reverse(p)));
        let Some((_, p)) = best else {
            j += 1;
            continue;
        };
        let n = reach(p);
        if n == 0 {
            j += 1;
            continue;
        }
        for k in 0..n {
            out[j + k] = Some((p + k, true));
        }
        // back, over what isn't matched yet
        let mut b = 1;
        while b <= j && b <= p && out[j - b].is_none() && r[j - b] == s[p - b] && doc(p - b) == doc(p) {
            out[j - b] = Some((p - b, true));
            b += 1;
        }
        next = Some(p + n);
        j += n;
    }
    // 2. tokens once in the sources
    let mut count: HashMap<u32, (usize, usize)> = HashMap::new();
    for (p, &x) in s.iter().enumerate() {
        count.entry(x).or_insert((0, p)).0 += 1;
    }
    for (j, m) in out.iter_mut().enumerate() {
        if m.is_none()
            && let Some(&(1, p)) = count.get(&r[j])
        {
            *m = Some((p, true));
        }
    }
    // 3. matches grow token by token into what is left, also over one token that differs (a
    //    value in place of a token, a number folded): forward, then back
    let same = |a: usize, b: usize| doc(a) == doc(b);
    for j in 1..r.len() {
        let (None, Some((p, _))) = (out[j], out[j - 1]) else { continue };
        if p + 1 < s.len() && same(p, p + 1) {
            if r[j] == s[p + 1] {
                out[j] = Some((p + 1, true));
            } else if j + 1 == r.len() || out[j + 1].is_none() && p + 2 < s.len() && same(p, p + 2) && r[j + 1] == s[p + 2] {
                out[j] = Some((p + 1, false));
            }
        }
    }
    for j in (0..r.len().saturating_sub(1)).rev() {
        let (None, Some((p, _))) = (out[j], out[j + 1]) else { continue };
        if p >= 1 && same(p, p - 1) {
            if r[j] == s[p - 1] {
                out[j] = Some((p - 1, true));
            } else if j == 0 || out[j - 1].is_none() && p >= 2 && same(p, p - 2) && r[j - 1] == s[p - 2] {
                out[j] = Some((p - 1, false));
            }
        }
    }
    // 4. the gaps between two matches in the same file, in order
    let mut j = 0;
    while j < r.len() {
        if out[j].is_some() {
            j += 1;
            continue;
        }
        let gap = j;
        while j < r.len() && out[j].is_none() {
            j += 1;
        }
        if gap == 0 || j == r.len() {
            continue;
        }
        let (Some((p0, _)), Some((p1, _))) = (out[gap - 1], out[j]) else { continue };
        if doc(p0) != doc(p1) || p1 <= p0 + 1 || p1 - p0 - 1 > 4 * (j - gap) + 8 {
            continue;
        }
        let (n_r, n_s) = (j - gap, p1 - p0 - 1);
        for k in 0..n_r {
            out[gap + k] = Some((p0 + 1 + k * n_s / n_r, false));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Lang;
    use crate::report::lex::lex_text;

    fn keys(text: &str, lang: Lang) -> Vec<(String, (usize, usize))> {
        lex_text(text, lang)
            .iter()
            .filter(|t| !matches!(t.kind, Kind::Ws | Kind::Comment))
            .map(|t| (key(t.kind, &text[t.start..t.end]), (t.start, t.end)))
            .collect()
    }

    /// The source text each readable token matched ("~" in front: approximate).
    fn matched(readable: &str, source: &str) -> Vec<String> {
        let r = keys(readable, Lang::Glsl);
        let s: Vec<(String, SrcTok)> =
            keys(source, Lang::Glsl).into_iter().map(|(k, (a, b))| (k, SrcTok { doc: 0, start: a, end: b, own: true })).collect();
        let rk: Vec<String> = r.iter().map(|x| x.0.clone()).collect();
        seed_extend(&rk, &s)
            .into_iter()
            .map(|m| match m {
                Some((p, exact)) => format!("{}{}", if exact { "" } else { "~" }, &source[s[p].1.start..s[p].1.end]),
                None => "-".into(),
            })
            .collect()
    }

    #[test]
    fn follows_reordering_and_values() {
        // the functions swapped, a token replaced by its value, a number written otherwise
        let source = "float f(float x){return x*P_W;}\nfloat g(float y){return y+1.0;}";
        let readable = "float g(float y){return y+1.;}float f(float x){return x*1920.;}";
        let m = matched(readable, source);
        assert_eq!(m.len(), 26);
        assert_eq!(&m[..11], ["float", "g", "(", "float", "y", ")", "{", "return", "y", "+", "1.0"]);
        assert_eq!(m[23], "~P_W", "{m:?}");
        assert_eq!(m[22], "*");
    }

    #[test]
    fn keys_compare_values() {
        assert_eq!(key(Kind::Num, "1.0"), key(Kind::Num, "1."));
        assert_eq!(key(Kind::Num, ".5"), key(Kind::Num, "0.5"));
        assert_eq!(key(Kind::Num, "2u"), key(Kind::Num, "2"));
        assert_eq!(key(Kind::Str, "'a'"), key(Kind::Str, "`a`"));
        assert_ne!(key(Kind::Num, "0x1F"), key(Kind::Num, "0x1"));
    }
}
