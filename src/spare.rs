//! Bytes the page can do without, put in where they save bits: a space between two tokens, the
//! zero of `.5` or `1.`. A copy that would end there may run on, and the literal after it may cost
//! less in its new context. That is rare, one place in some hundreds, but there are thousands of
//! them, and a place costs no more to try than a move of the search.
//!
//! After the search, on the page it ended with: the tree doesn't know these bytes, and nothing
//! else moves any more.

use crate::glsl::ast::Lang;
use crate::recode::{self, Coded, Coding, Effort, Follower, Meter, Page};
use crate::report::intro::PartSpan;
use crate::report::lex::lex_page;
use crate::report::{Kind, Lang as Text};
use crate::search::optimizer::par_map;
use std::cell::RefCell;

/// The most rounds of trying every place that is left.
const ROUNDS: usize = 5;
/// The improvement of the coding between them.
const BETWEEN: Effort = Effort { chains: 16, steps: 10_000 };

/// A page with its spare bytes.
pub struct More {
    pub page: String,
    /// where its shader parts are
    pub spans: Vec<PartSpan>,
    pub coding: Coding,
    /// how many bytes were put in, and the bits of the stream without them and with them, each searched as long
    pub bytes: usize,
    pub before: u32,
    pub bits: u32,
}

/// A byte that may be put in before the page's byte `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Spare {
    at: usize,
    byte: u8,
}

/// The page with the spare bytes that make it smaller, its shader parts at `spans`. None if there
/// are none, or if all of them together don't make it smaller than the page without. The same on any number of threads.
pub fn put_in(page: &str, spans: &[PartSpan], lang: Lang, coding: &Coding, threads: usize) -> Option<More> {
    std::thread_local! {
        static FOLLOWER: RefCell<Follower> = RefCell::default();
    }
    let follow = |c: &Coded, data: Vec<u8>| FOLLOWER.with_borrow_mut(|f| c.follow(data, f));
    let mut places = places(page, spans, lang);
    let mut now = FOLLOWER.with_borrow_mut(|f| Coded::new(page.as_bytes(), coding.clone(), f));
    // the page without them, its coding improved as long
    let mut plain = now.clone();
    let mut kept: Vec<Spare> = Vec::new();
    for _ in 0..ROUNDS {
        let with = |now: &Coded, kept: &[Spare], s: Spare| {
            let at = s.at + kept.iter().filter(|k| k.at < s.at).count();
            [&now.data[..at], &[s.byte], &now.data[at..]].concat()
        };
        let bits = par_map(&places, threads, |&s| follow(&now, with(&now, &kept, s)).bits);
        let mut better: Vec<(u32, Spare)> = bits.into_iter().zip(places.iter().copied()).filter(|b| b.0 < now.bits).collect();
        better.sort_unstable();
        let before = kept.len();
        for (_, s) in better {
            if kept.iter().any(|k| k.at == s.at) {
                continue;
            }
            let next = follow(&now, with(&now, &kept, s));
            if next.bits < now.bits {
                now = next;
                kept.push(s);
            }
        }
        if kept.len() == before {
            break;
        }
        places.retain(|p| kept.iter().all(|k| k.at != p.at));
        let better = par_map(&[&now, &plain], threads, |c| improved(c));
        [now, plain] = better.try_into().unwrap();
    }
    if kept.is_empty() {
        return None;
    }
    // as written: the quick codes' bits are off by more than most of these bytes save
    let written = par_map(&[&now, &plain], threads, |c| Meter::best().bits(&Page::new(&c.data), &c.coding));
    if written[0] >= written[1] {
        return None;
    }
    let moved = |at: usize| at + kept.iter().filter(|x| x.at < at).count();
    let to: Vec<PartSpan> = spans.iter().map(|&(s, e, k)| (moved(s), moved(e), k)).collect();
    let new = String::from_utf8(now.data).expect("ASCII put into text");
    // (the script's places are from the report's lexer, which only has to be good enough to look at)
    same_page((page, spans), (&new, &to), lang).then_some(More {
        page: new,
        spans: to,
        coding: now.coding,
        bytes: kept.len(),
        before: written[1],
        bits: written[0],
    })
}

/// The page with its coding improved, or as it was where that is no smaller.
fn improved(c: &Coded) -> Coded {
    let coding = recode::improve(&Page::new(&c.data), std::slice::from_ref(&c.coding), BETWEEN);
    let new = Coded::new(&c.data, coding, &mut Follower::default());
    if new.bits < c.bits { new } else { c.clone() }
}

/// Every place for a spare byte: in the shaders and the scripts, between two tokens and in the
/// numbers without a zero before or after the point.
fn places(page: &str, spans: &[PartSpan], lang: Lang) -> Vec<Spare> {
    let mut out = Vec::new();
    for &(s, e, _) in spans {
        let Some(tokens) = tokens(&page[s..e], lang) else { continue };
        for (k, (at, text, number)) in tokens.iter().enumerate() {
            let (at, end) = (s + at, s + at + text.len());
            if *number {
                zeros(at, text, &mut out);
            }
            if tokens.get(k + 1).is_some_and(|next| s + next.0 == end) {
                out.push(Spare { at: end, byte: b' ' });
            }
        }
    }
    let shaders: Vec<_> = spans.iter().map(|&(s, e, _)| (s, e, Text::Glsl, String::new())).collect();
    let (tokens, regions) = lex_page(page, &shaders);
    for (k, t) in tokens.iter().enumerate() {
        if regions[t.region as usize].lang != Text::Js || matches!(t.kind, Kind::Ws | Kind::Comment | Kind::Str) {
            continue;
        }
        if t.kind == Kind::Num {
            zeros(t.start, &page[t.start..t.end], &mut out);
        }
        if tokens.get(k + 1).is_some_and(|next| next.region == t.region && !matches!(next.kind, Kind::Ws | Kind::Comment | Kind::Str)) {
            out.push(Spare { at: t.end, byte: b' ' });
        }
    }
    out
}

/// `.5` may be `0.5`, and `1.` may be `1.0`.
fn zeros(at: usize, number: &str, out: &mut Vec<Spare>) {
    if number.starts_with('.') {
        out.push(Spare { at, byte: b'0' });
    }
    if number.ends_with('.') {
        out.push(Spare { at: at + number.len(), byte: b'0' });
    }
}

/// A shader's tokens: where, the text, whether it is a number with a point. None: not all of it is
/// made of tokens that a space may stand between (a directive).
fn tokens(code: &str, lang: Lang) -> Option<Vec<(usize, String, bool)>> {
    if code.contains('#') {
        return None;
    }
    let point = |t: &str| t.starts_with('.') && t.len() > 1 || t.ends_with('.') && t.len() > 1;
    let all: Vec<(usize, String)> = match lang {
        Lang::Glsl => crate::glsl::parse::tokenize(code).ok()?.into_iter().map(|t| (t.pos, t.text)).collect(),
        Lang::Wgsl => crate::wgsl::parse::tokenize(code).ok()?.into_iter().map(|t| (t.pos, t.text)).collect(),
    };
    Some(all.into_iter().filter(|t| !t.1.is_empty()).map(|(p, t)| (p, point(&t), t)).map(|(p, n, t)| (p, t, n)).collect())
}

/// Whether two pages are the same but for how their shaders and scripts are written.
fn same_page(a: (&str, &[PartSpan]), b: (&str, &[PartSpan]), lang: Lang) -> bool {
    // the page without the shader parts' code in pieces: what isn't script, and the scripts
    let pieces = |(page, spans): (&str, &[PartSpan])| {
        let mut rest = page.to_string();
        let mut cut: Vec<PartSpan> = spans.to_vec();
        cut.sort_unstable();
        for &(s, e, _) in cut.iter().rev().filter(|c| !cut.iter().any(|o| o != *c && o.0 <= c.0 && c.1 <= o.1)) {
            rest.replace_range(s..e, "");
        }
        let scripts: Vec<(usize, usize)> = lex_page(&rest, &[]).1.iter().filter(|r| r.lang == Text::Js).map(|r| (r.start, r.end)).collect();
        let texts: Vec<String> = scripts.iter().map(|&(s, e)| rest[s..e].to_string()).collect();
        scripts.iter().rev().for_each(|&(s, e)| rest.replace_range(s..e, ""));
        (rest, texts)
    };
    let ((x, xs), (y, ys)) = (pieces(a), pieces(b));
    x == y
        && xs.len() == ys.len()
        && xs.iter().zip(&ys).all(|(x, y)| crate::js::same_script(x, y))
        && a.1.iter().zip(b.1).all(|(p, q)| same_shader(&a.0[p.0..p.1], &b.0[q.0..q.1], lang))
}

/// Whether two texts of a shader have the same tokens but for the zeros of their numbers.
fn same_shader(a: &str, b: &str, lang: Lang) -> bool {
    let bare =
        |t: &str| t.trim_start_matches('0').strip_suffix(".0").map_or_else(|| t.trim_start_matches('0').to_string(), |t| format!("{t}."));
    let texts =
        |s: &str| tokens(s, lang).map(|t| t.into_iter().map(|(_, t, _)| if t.contains('.') { bare(&t) } else { t }).collect::<Vec<_>>());
    a == b || texts(a).is_some_and(|x| Some(x) == texts(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHADER: &str = "void main(){float a=.5*x+1.;vec2 b=vec2(a,.5)*3.;gl_FragColor=vec4(b,a,1.);}";
    const SCRIPT: &str = "a=.5;b=c=>`${c+.5}x `+1/a/.25;d=/a b/g;";

    fn page(shader: &str) -> (String, Vec<PartSpan>) {
        let page = format!("<html>\n<canvas id=c><script>{SCRIPT}f(`{shader}`)</script>");
        let at = page.find(shader).unwrap();
        (page, vec![(at, at + shader.len(), 0)])
    }

    /// Each byte that may be put in leaves the page the same page.
    #[test]
    fn every_place_is_spare() {
        let (text, spans) = page(SHADER);
        let all = places(&text, &spans, Lang::Glsl);
        assert!(all.len() > 50, "{}", all.len());
        for s in &all {
            let mut new = text.clone();
            new.insert(s.at, s.byte as char);
            let to: Vec<PartSpan> = spans.iter().map(|&(a, b, k)| (a + usize::from(s.at < a), b + usize::from(s.at < b), k)).collect();
            assert!(same_page((&text, &spans), (&new, &to), Lang::Glsl), "{s:?} {new}");
        }
        // a script's strings, templates and expressions, a shader's tokens and the markup aren't
        for (from, to) in [
            ("x `", "x  `"),
            ("a b/", "a  b/"),
            ("float a", "floata"),
            ("*x", "*y"),
            ("vec2(a", "vec2(a a"),
            ("1.;vec2", "10.;vec2"),
            ("id=c", "id =c"),
            ("c=>", "c= >"),
        ] {
            let new = text.replacen(from, to, 1);
            assert_ne!(new, text);
            let at = new.find("void").unwrap();
            assert!(!same_page((&text, &spans), (&new, &[(at, new.find("`)<").unwrap(), 0)]), Lang::Glsl), "{new}");
        }
    }

    /// The bytes put in make the page's coding smaller, the same ones on any number of threads.
    #[test]
    fn spare_bytes_save_bits() {
        let shaders: Vec<String> = (0..12)
            .map(|k| {
                SHADER.replace("a=.5", &format!("a={}.5", ["", "0", "1", "2"][k * 7 % 4])).replace("*3.", ["*3.", "*3.0", "* 3."][k % 3])
            })
            .collect();
        let (text, spans) = page(&shaders.concat());
        let whole = Page::new(text.as_bytes());
        let coding = recode::improve(&whole, &[Coding::plain()], Effort { chains: 4, steps: 2_000 });
        let one = put_in(&text, &spans, Lang::Glsl, &coding, 1).expect("some");
        let four = put_in(&text, &spans, Lang::Glsl, &coding, 4).expect("some");
        assert_eq!((&one.page, &one.spans, one.bits), (&four.page, &four.spans, four.bits));
        assert!(one.bits < one.before && one.page.len() == text.len() + one.bytes);
        let new = Page::new(one.page.as_bytes());
        assert!(one.coding.fits(&new) && Meter::best().bits(&new, &one.coding) == one.bits);
        assert_eq!(&one.page[one.spans[0].0 - 1..one.spans[0].0], "`");
    }
}
