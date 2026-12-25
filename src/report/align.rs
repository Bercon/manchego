//! Original names by alignment: the page's code and a readable print of the same code (the
//! shaders with their source names restored, the script as written or minified without renaming)
//! are the same tokens except for the names. Aligning the two token sequences pairs each short
//! name in the page with the name it had.
//!
//! Most of the time the two have the same tokens in the same order, and they are zipped. Where
//! they differ (the script's alias loop, renamed WebGL methods, shader code in template literals),
//! a weighted longest common subsequence aligns them: equal tokens score most, two names (or two
//! short strings) of the same kind score less and become a renaming. Inputs too long for that
//! give no names rather than a slow build.

use super::lex::lex_text;
use super::{Kind, Lang, Report};

/// A token to align: its kind and text.
pub type Tok<'a> = (Kind, &'a str);

/// Cells of the alignment table at most (n * m), beyond which align() gives up.
const MAX_CELLS: usize = 40_000_000;

/// Whether two tokens may pair as a renaming: names with names, short strings (uniform names in
/// template literals, `$name`s) with short strings.
fn renamable(a: Tok, b: Tok) -> bool {
    match (a.0, b.0) {
        (Kind::Ident, Kind::Ident) => true,
        (Kind::Str, Kind::Str) => a.1.len() <= 64 && b.1.len() <= 64,
        _ => false,
    }
}

/// For each token of `page` that pairs with a differently written token of `readable`: (index in
/// `page`, the readable token's text). None when the sequences are too far apart to align.
pub fn align(page: &[Tok], readable: &[Tok]) -> Option<Vec<(usize, String)>> {
    Some(
        pairs(page, readable)?
            .into_iter()
            .filter(|&(i, j)| page[i].1 != readable[j].1)
            .map(|(i, j)| (i, readable[j].1.to_string()))
            .collect(),
    )
}

/// Every pair of the alignment: (index in `page`, index in `readable`), in order. None when the
/// sequences are too far apart to align.
pub fn pairs(page: &[Tok], readable: &[Tok]) -> Option<Vec<(usize, usize)>> {
    // the same tokens but for the names: zip
    if page.len() == readable.len() && page.iter().zip(readable).all(|(&a, &b)| a == b || renamable(a, b)) {
        return Some((0..page.len()).map(|i| (i, i)).collect());
    }
    // equal ends need no table
    let lo = page.iter().zip(readable).take_while(|(a, b)| a == b).count();
    let hi = page[lo..].iter().rev().zip(readable[lo..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&page[lo..page.len() - hi], &readable[lo..readable.len() - hi]);
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > MAX_CELLS {
        return None;
    }
    // score[i][j]: the best alignment of a[..i] and b[..j]; two rows, and the moves per cell
    const EQUAL: u32 = 3;
    const RENAME: u32 = 1;
    let mut moves = vec![0u8; n * m]; // 0: skip a, 1: skip b, 2: pair
    let mut last = vec![0u32; m + 1];
    let mut row = vec![0u32; m + 1];
    for i in 1..=n {
        row[0] = 0;
        for j in 1..=m {
            let pair = if a[i - 1] == b[j - 1] {
                EQUAL
            } else if renamable(a[i - 1], b[j - 1]) {
                RENAME
            } else {
                0
            };
            let (mut best, mut mv) = (last[j], 0u8);
            if row[j - 1] > best {
                (best, mv) = (row[j - 1], 1);
            }
            if pair > 0 && last[j - 1] + pair >= best {
                (best, mv) = (last[j - 1] + pair, 2);
            }
            row[j] = best;
            moves[(i - 1) * m + (j - 1)] = mv;
        }
        std::mem::swap(&mut last, &mut row);
    }
    let mut out: Vec<(usize, usize)> = (0..hi).map(|k| (page.len() - 1 - k, readable.len() - 1 - k)).collect();
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        match moves[(i - 1) * m + (j - 1)] {
            2 => {
                out.push((lo + i - 1, lo + j - 1));
                i -= 1;
                j -= 1;
            }
            1 => j -= 1,
            _ => i -= 1,
        }
    }
    out.extend((0..lo).rev().map(|k| (k, k)));
    out.reverse();
    Some(out)
}

/// Whether a token is code: neither whitespace nor a comment.
pub(super) fn significant(k: Kind) -> bool {
    !matches!(k, Kind::Ws | Kind::Comment)
}

/// Whether a string token is a whole literal (`` `u_time` ``), not a piece of one cut around a
/// shader part.
fn whole_literal(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() >= 2 && matches!(b[0], b'`' | b'"' | b'\'') && b[b.len() - 1] == b[0]
}

/// A token to align. Only whole literals may pair as a renaming: a piece of one is plain text.
fn alignable(kind: Kind, text: &str) -> Tok<'_> {
    (if kind == Kind::Str && !whole_literal(text) { Kind::Text } else { kind }, text)
}

/// The code tokens of the page's region `r`, for aligning: their indices in the report, and each.
pub(super) fn region_tokens(report: &Report, r: usize) -> (Vec<usize>, Vec<Tok<'_>>) {
    let mine: Vec<usize> =
        (0..report.tokens.len()).filter(|&t| report.tokens[t].region as usize == r && significant(report.tokens[t].kind)).collect();
    let toks = mine.iter().map(|&t| &report.tokens[t]).map(|t| alignable(t.kind, &report.page[t.start..t.end])).collect();
    (mine, toks)
}

/// The code tokens of a readable print, for aligning.
pub(super) fn text_tokens(text: &str, lang: Lang) -> Vec<Tok<'_>> {
    lex_text(text, lang).iter().filter(|t| significant(t.kind)).map(|t| alignable(t.kind, &text[t.start..t.end])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(text: &str, lang: Lang) -> Vec<(Kind, String)> {
        lex_text(text, lang)
            .iter()
            .filter(|t| !matches!(t.kind, Kind::Ws | Kind::Comment))
            .map(|t| (t.kind, text[t.start..t.end].to_string()))
            .collect()
    }

    fn names(page: &str, readable: &str, lang: Lang) -> Vec<(String, String)> {
        let (p, r) = (toks(page, lang), toks(readable, lang));
        let pv: Vec<Tok> = p.iter().map(|(k, s)| (*k, s.as_str())).collect();
        let rv: Vec<Tok> = r.iter().map(|(k, s)| (*k, s.as_str())).collect();
        align(&pv, &rv).unwrap().into_iter().map(|(i, o)| (p[i].1.clone(), o)).collect()
    }

    #[test]
    fn zips_and_aligns() {
        let n = names("float a(float b){return b*b;}", "float square(float x){return x*x;}", Lang::Glsl);
        assert_eq!(n, [("a", "square"), ("b", "x"), ("b", "x"), ("b", "x")].map(|(a, b)| (a.to_string(), b.to_string())));
        // the page has the alias loop and renamed methods the readable script hasn't
        let n = names(
            "g=c.getContext(`webgl`);for(j in g)g[j[0]+j[6]]=g[j];g.bf(1,a);h=`b`",
            "gl=canvas.getContext(`webgl`);gl.bindFramebuffer(1,fb);h=`u_time`",
            Lang::Js,
        );
        for pair in [("g", "gl"), ("c", "canvas"), ("bf", "bindFramebuffer"), ("a", "fb"), ("`b`", "`u_time`")] {
            assert!(n.contains(&(pair.0.to_string(), pair.1.to_string())), "{pair:?}: {n:?}");
        }
    }
}
