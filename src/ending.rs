//! The page's end as a word of Brotli's dictionary. The bytes `</script>` alone are only in words with
//! a far transform, which cost about 28 bits. Some words near the start of the dictionary have them
//! too, with more around them that does nothing: `}\n</script>\n` and `})();\n</script>` begin with a
//! script's own last bytes, a semicolon and a line break, and the tag that `</script><script ` begins
//! never ends, so the browser drops it.
//!
//! After the search and the spare bytes (`spare`), on the page they ended with.

use crate::recode::{self, Care, Coding, Copy, Effort, Meter, Page, Word, word_bytes};
use crate::report::{Lang, lex::lex_page};
use crate::search::optimizer::par_map;
use std::sync::LazyLock;

const CLOSE: &str = "</script>";
/// How many of the ends, the smallest as put in, have their coding improved, and for how long.
const TRIED: usize = 4;
const EFFORT: Effort = Effort { chains: 16, steps: 10_000 };

/// A page with another end.
pub struct Ended {
    pub page: String,
    pub coding: Coding,
    /// the bytes it ends with instead of the script's last and its closing tag, and the bits saved
    pub end: &'static str,
    pub saved: u32,
}

/// What may be left out between a script's last bytes, or put there.
fn idle(b: char) -> bool {
    matches!(b, ';' | ' ' | '\t' | '\r' | '\n')
}

/// Whether nothing comes of these bytes after the script's closing tag at the end of a page: line
/// breaks and spaces, then at most a tag that isn't finished, whose name is.
fn dropped(after: &str) -> bool {
    let rest = after.trim_start_matches([' ', '\t', '\r', '\n']);
    rest.is_empty() || rest.strip_prefix("<script ").is_some_and(|r| !r.contains(['<', '>']))
}

/// The words that can end a page, each text with its cheapest word, and where the closing tag is in it.
static ENDS: LazyLock<Vec<(String, Word, usize)>> = LazyLock::new(|| {
    let mut out: Vec<(String, Word, usize)> = Vec::new();
    for len in 4..=24 {
        for id in 0.. {
            let word = Word { len, id };
            let Some(bytes) = word_bytes(word) else { break };
            let Ok(text) = String::from_utf8(bytes) else { continue };
            let Some(at) = text.find(CLOSE).filter(|at| dropped(&text[at + CLOSE.len()..])) else { continue };
            match out.iter_mut().find(|x| x.0 == text) {
                Some(x) if x.1.id > id => x.1 = word,
                Some(_) => {}
                None => out.push((text, word, at)),
            }
        }
    }
    out
});

/// The pages that are this one but for a word at their end: (the bytes kept, the place in `ENDS`).
/// `keep`: the bytes that may not change (the shaders').
fn ends(page: &str, keep: usize) -> Vec<(usize, usize)> {
    let Some(rest) = page.strip_suffix(CLOSE) else { return Vec::new() };
    let regions = lex_page(page, &[]).1;
    let Some(script) = regions.iter().find(|r| r.lang == Lang::Js && r.end == rest.len()) else { return Vec::new() };
    let js = &rest[script.start..];
    let all = ENDS.iter().enumerate().filter_map(|(k, (text, _, close))| {
        let own: String = text[..*close].chars().filter(|&b| !idle(b)).collect();
        let kept = js.strip_suffix(own.as_str())?;
        let at = script.start + kept.len();
        (at >= keep && crate::js::same_script(js, &format!("{kept}{}", &text[..*close]))).then_some((at, k))
    });
    all.collect()
}

/// The coding of a page as that of the page with a word from `at` on.
fn with_word(from: &Coding, at: usize, (text, word, _): &(String, Word, usize)) -> Coding {
    let mut c = from.clone();
    let at = at as u32;
    c.copies.retain(|x| x.at < at);
    if let Some(&last) = c.copies.last()
        && last.end() > at
    {
        c.copies.pop();
        if last.distance != 0 && at - last.at >= 2 {
            c.copies.push(Copy { len: at - last.at, ..last });
        }
    }
    c.copies.push(Copy { at, len: text.len() as u32, distance: 0, word: *word, name: 0 });
    // (what is left of the page may be shorter)
    let end = at + text.len() as u32;
    for blocks in [&mut c.literal_blocks, &mut c.command_blocks, &mut c.distance_blocks] {
        blocks.retain(|b| b.0 < end);
    }
    c
}

/// The page with the end that makes it smallest, if one makes it smaller. `keep`: the bytes at its
/// start that stay as they are. The same on any number of threads.
pub fn shorter(page: &str, keep: usize, coding: &Coding, threads: usize) -> Option<Ended> {
    let mut meter = Meter::with(Care::Close);
    let mut all: Vec<(u32, usize, String, Coding)> = Vec::new();
    for (at, k) in ends(page, keep) {
        let new = format!("{}{}", &page[..at], ENDS[k].0);
        let (whole, coding) = (Page::new(new.as_bytes()), with_word(coding, at, &ENDS[k]));
        if whole.data.len() <= recode::LONGEST && coding.fits(&whole) {
            all.push((meter.bits(&whole, &coding), k, new, coding));
        }
    }
    all.sort_by_key(|x| (x.0, x.1));
    all.truncate(TRIED);
    // against the page as it is, its coding improved as long
    all.push((0, usize::MAX, page.to_string(), coding.clone()));
    let better = par_map(&all, threads, |(_, k, page, coding)| {
        let page = Page::new(page.as_bytes());
        let coding = recode::improve(&page, std::slice::from_ref(coding), EFFORT);
        (Meter::with(Care::Close).bits(&page, &coding), *k, coding)
    });
    let was = better.last().unwrap().0;
    let (n, (bits, k, coding)) = better.into_iter().enumerate().min_by_key(|x| x.1.0)?;
    (bits < was).then(|| Ended { page: all.swap_remove(n).2, coding, end: &ENDS[k].0, saved: was - bits })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(page: &str, keep: usize) -> Vec<String> {
        ends(page, keep).iter().map(|&(at, k)| format!("{}{}", &page[..at], ENDS[k].0)).collect()
    }

    /// Only the script's own last bytes are made part of a word, and nothing new shows behind it.
    #[test]
    fn an_end_says_the_same() {
        let page = "<html>\n<canvas id=c><script>(()=>{f();with(c)g()})()</script>";
        let all = texts(page, 0);
        assert!(all.iter().any(|p| p.ends_with("g()})();\n</script>")), "{all:?}");
        assert!(all.iter().any(|p| p.ends_with("g()})()</script><script ")));
        for p in &all {
            let (js, after) = p["<html>\n<canvas id=c><script>".len()..].split_once(CLOSE).unwrap();
            assert!(crate::js::same_script(js, "(()=>{f();with(c)g()})()"), "{p}");
            assert!(dropped(after), "{p}");
        }
        // no `)` for a script without one at its end, and nothing taken from what is to be kept
        assert!(texts("<script>a=1</script>", 0).iter().all(|p| p.starts_with("<script>a=1")));
        assert!(texts(page, page.len() - 11).iter().all(|p| p.starts_with(&page[..page.len() - 11])));
        for other in ["<html>\n<p>x", "<script>a()</script><p>", "<p onclick=f()>", "</script>"] {
            assert!(ends(other, 0).is_empty(), "{other}");
        }
        for (after, no) in [
            ("\n", true),
            ("\n\n<script ", true),
            ("<script type=", true),
            ("<", false),
            ("<script", false),
            ("<script>", false),
            ("x", false),
        ] {
            assert_eq!(dropped(after), no || after.starts_with("<script type"), "{after}");
        }
    }

    /// The end chosen makes the page smaller, by a coding of the page it makes.
    #[test]
    fn an_end_saves_bits() {
        let page = format!(
            "<html>\n<canvas id=c><script>(()=>{{{}}})()</script>",
            (0..30).map(|k| format!("a[{}]=Math.sin({k}*b);", k * 7 % 13)).collect::<String>()
        );
        let coding = recode::improve(&Page::new(page.as_bytes()), &[Coding::plain()], Effort { chains: 4, steps: 4_000 });
        let one = shorter(&page, 0, &coding, 1).expect("smaller");
        let four = shorter(&page, 0, &coding, 4).expect("smaller");
        assert_eq!((&one.page, one.saved), (&four.page, four.saved));
        assert!(one.page.ends_with(one.end) && one.coding.fits(&Page::new(one.page.as_bytes())));
    }
}
