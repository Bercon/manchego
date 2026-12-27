//! The WebGL method aliases: TeapotTracer's loop, `for(j in g)g[j[A]+j[B]]=g[j]`, gives every
//! context name a short key, and the script's calls of the methods that keep their key in the
//! browsers' orders (orders.rs) are renamed to it.

use super::strip::is_word;
use super::webgl_calls::WEBGL_ANNOTATED;
use super::{JsNames, PageSources, build_page, has_with_context, script_text};
use crate::api::Api;
use crate::glsl::parse::Result;

/// Where the script wants the alias loop. The build replaces it with
/// `for(j in g)g[j[0]+j[A]+...]=g[j]` (letter indices of its choice) or with nothing.
pub const ALIAS_MARKER: &str = "CODE_WEBGL_ALIASES";

/// What `/*@WEBGL*/` stands for until the release script is written: a call on the context
/// inside `with (context)`, `/*@WEBGL*/.name`, goes through the build as `WEBGL_WITH.name` (like
/// `context.name`) and comes out bare, `name` or its alias.
pub const WEBGL_WITH: &str = "WEBGL_WITH_CONTEXT";

/// The JavaScript reserved words an alias of two or three letters can be: a bare call can't
/// have one.
pub const RESERVED_ALIASES: &[&str] = &["do", "if", "in", "for", "let", "new", "try", "var"];

/// The script with the `/*@WEBGL*/` calls bare, and the marks of the annotated ones gone.
pub fn drop_webgl_with(js: &str) -> String {
    let js = js.replace(&format!("{WEBGL_WITH}."), "");
    [",", ", "].iter().fold(js, |js, comma| js.replace(&format!("{comma}{WEBGL_ANNOTATED}"), ""))
}

/// Every key the alias loop with the letters at `at` gives: one per context property (methods
/// and constants). Inside `with (context)` a script name with one of them would mean the
/// context's property.
pub fn loop_keys(at: &[usize], api: Api) -> std::collections::HashSet<String> {
    let mut keys: std::collections::HashSet<String> = api.chrome_order().iter().map(|n| alias_key(n, at)).collect();
    keys.extend(crate::webgl_constants::WEBGL_CONSTANTS.iter().map(|(c, _)| alias_key(c, at)));
    keys
}

/// Which methods may get an alias. The alias loop gives each key to the last property with that
/// key in the browser's for-in order, and browsers enumerate in different orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AliasMode {
    /// no aliases: the marker is removed and every call keeps its name
    Off,
    /// no other WebGL property has the method's key: works whatever order a browser enumerates in
    Unique,
    /// the method wins in Chrome's order (TeapotTracer's rule)
    Chrome,
    /// the method wins in both Chrome's and Firefox's order
    ChromeFirefox,
    /// the method wins in Chrome's, Firefox's and Safari's order
    ChromeFirefoxSafari,
}

impl AliasMode {
    pub const NAMES: &[&str] = &["off", "unique", "chrome", "chrome_firefox", "chrome_firefox_safari"];

    pub fn parse(s: &str) -> Result<AliasMode> {
        Ok(match s {
            "off" => AliasMode::Off,
            "unique" => AliasMode::Unique,
            "chrome" => AliasMode::Chrome,
            "chrome_firefox" => AliasMode::ChromeFirefox,
            "chrome_firefox_safari" => AliasMode::ChromeFirefoxSafari,
            x => return Err(format!("WebGL aliases '{x}': one of {}", AliasMode::NAMES.join(", "))),
        })
    }

    pub fn name(self) -> &'static str {
        AliasMode::NAMES[self as usize]
    }
}

/// How many letters an alias has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AliasLetters {
    Two,
    Three,
    /// both are tried; the smaller page wins
    Auto,
}

impl AliasLetters {
    pub fn parse(s: &str) -> Result<AliasLetters> {
        Ok(match s {
            "2" => AliasLetters::Two,
            "3" => AliasLetters::Three,
            "auto" => AliasLetters::Auto,
            x => return Err(format!("WebGL alias letters '{x}': 2, 3 or auto")),
        })
    }
}

/// The project's alias settings.
#[derive(Clone, Debug)]
pub struct AliasConfig {
    pub mode: AliasMode,
    pub letters: AliasLetters,
    /// the alias loop's variable (a global: the loop leaves the last name in it)
    pub loop_var: String,
    /// letter choices kept per group (2 or 3 letters, from the first letter or not), by the
    /// estimate, for the build to size and the search to switch between
    pub candidates: usize,
}

impl Default for AliasConfig {
    fn default() -> AliasConfig {
        AliasConfig { mode: AliasMode::ChromeFirefox, letters: AliasLetters::Two, loop_var: "j".into(), candidates: 6 }
    }
}

/// WebGL aliases: the letter indices of the alias (empty: no aliases) and the methods renamed.
#[derive(Clone, Debug, Default)]
pub struct Aliases {
    pub at: Vec<usize>,
    pub methods: Vec<String>,
}

/// A method's alias: its letters at the indices `at` ("undefined" past the end, as in
/// JavaScript).
pub fn alias_key(name: &str, at: &[usize]) -> String {
    let b = name.as_bytes();
    let mut key = String::new();
    for &k in at {
        if k < b.len() {
            key.push(b[k] as char);
        } else {
            key.push_str("undefined");
        }
    }
    key
}

/// The alias loop: `for(j in g)g[j[A]+j[B]...]=g[j]`.
pub fn alias_loop(context: &str, loop_var: &str, at: &[usize]) -> String {
    let key: Vec<String> = at.iter().map(|k| format!("{loop_var}[{k}]")).collect();
    format!("for({loop_var} in {context}){context}[{}]={context}[{loop_var}]", key.join("+"))
}

/// Every `var.name` use, (start of var, end of name, name), as the regex
/// (?<![\w$.])var\.([A-Za-z_$][\w$]*) finds them.
pub(super) fn member_uses<'a>(js: &'a str, var: &str) -> Vec<(usize, usize, &'a str)> {
    let b = js.as_bytes();
    let pat = format!("{var}.");
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(k) = js[i..].find(&pat) {
        let start = i + k;
        let name_at = start + pat.len();
        let ok_before = start == 0 || !(is_word(b[start - 1]) || b[start - 1] == b'.');
        let ok_first = name_at < b.len() && (b[name_at].is_ascii_alphabetic() || b[name_at] == b'_' || b[name_at] == b'$');
        if ok_before && ok_first {
            let mut end = name_at;
            while end < b.len() && is_word(b[end]) {
                end += 1;
            }
            out.push((start, end, &js[name_at..end]));
            i = end;
        } else {
            i = start + 1;
        }
    }
    out
}

/// Names of `var.name` uses in js; each must be a property of the API's context.
pub fn used_methods(js: &str, var: &str, api: Api) -> Result<Vec<String>> {
    let mut names: Vec<String> = member_uses(js, var).into_iter().map(|(_, _, n)| n.to_string()).collect();
    names.sort();
    names.dedup();
    let unknown: Vec<&String> = names.iter().filter(|n| !api.chrome_order().contains(&n.as_str())).collect();
    if !unknown.is_empty() {
        let what = if api == Api::WebGl1 { "WebGL 1" } else { "WebGL 2" };
        let var = if var == WEBGL_WITH { "/*@WEBGL*/" } else { var };
        return Err(format!("WebGL aliases: {var}.{unknown:?} are not {what} context properties (manchego.yaml api: {})", api.name()));
    }
    Ok(names)
}

/// Whether `name` is the last name in `order` with its key: the one the alias loop leaves.
fn wins(order: &[&str], name: &str, at: &[usize]) -> bool {
    let key = alias_key(name, at);
    order.iter().rev().find(|n| alias_key(n, at) == key).is_some_and(|n| *n == name)
}

/// Whether a WebGL constant has this alias. The loop aliases the constants too, and their
/// for-in order isn't recorded, so a method whose alias a constant has is never safe. (Constants
/// start with a capital and methods don't, so this only happens when the first index isn't 0.)
fn constant_has(key: &str, at: &[usize]) -> bool {
    at.first() != Some(&0) && crate::webgl_constants::WEBGL_CONSTANTS.iter().any(|(c, _)| alias_key(c, at) == key)
}

/// The used methods that get a working alias with the letters at `at`. The browser orders are
/// the API's.
pub fn safe_methods(used: &[String], at: &[usize], mode: AliasMode, api: Api) -> Vec<String> {
    let (chrome, firefox) = (api.chrome_order(), api.firefox_order());
    used.iter()
        .filter(|u| {
            if at.iter().any(|&k| k >= u.len()) || constant_has(&alias_key(u, at), at) {
                return false;
            }
            match mode {
                AliasMode::Off => false,
                AliasMode::Unique => {
                    let key = alias_key(u, at);
                    chrome.iter().all(|n| n == u || alias_key(n, at) != key)
                }
                AliasMode::Chrome => wins(chrome, u, at),
                AliasMode::ChromeFirefox => wins(chrome, u, at) && wins(firefox, u, at),
                AliasMode::ChromeFirefoxSafari => wins(chrome, u, at) && wins(firefox, u, at) && wins(api.safari_order(), u, at),
            }
        })
        .cloned()
        .collect()
}

/// `var.name` -> `var.<alias>` for the given methods.
pub fn rename_methods(js: &str, var: &str, at: &[usize], methods: &[String]) -> String {
    let mut out = String::with_capacity(js.len());
    let mut last = 0;
    for (start, end, name) in member_uses(js, var) {
        if methods.iter().any(|m| m == name) {
            out.push_str(&js[last..start]);
            out.push_str(var);
            out.push('.');
            out.push_str(&alias_key(name, at));
            last = end;
        }
    }
    out.push_str(&js[last..]);
    out
}

/// Placeholder letter indices for the alias loop while the script is minified: the script is
/// minified with three of them and a two-letter alias drops the last, so every alias choice has
/// the same minified script (and the same variables for the name search).
pub(crate) const ALIAS_SENTINELS: [&str; 3] = ["91191191", "92292292", "93393393"];

/// The script with the alias marker replaced: by the loop with the three sentinel indices
/// (`with_loop`), or by nothing.
/// barrier: without the loop, js_sites::BARRIER takes its place (the script's sites end there, as
/// they do at the loop); with it, a barrier on each side.
pub(super) fn expand_alias_marker(js: &str, context: &str, loop_var: &str, with_loop: bool, barrier: bool) -> Result<String> {
    let n = js.matches(ALIAS_MARKER).count();
    if n > 1 {
        return Err(format!("the script has {ALIAS_MARKER} {n} times"));
    }
    if n == 0 {
        return Ok(js.to_string());
    }
    if ALIAS_SENTINELS.iter().any(|s| js.contains(s)) {
        return Err(format!("the script contains {}, which the alias loop uses itself", ALIAS_SENTINELS.join(" or ")));
    }
    if !with_loop {
        let marker_stmt = format!("{ALIAS_MARKER};");
        let b = if barrier { crate::js_sites::BARRIER } else { "" };
        return Ok(if js.contains(&marker_stmt) { js.replace(&marker_stmt, b) } else { js.replace(ALIAS_MARKER, b) });
    }
    let at: Vec<usize> = ALIAS_SENTINELS.iter().map(|s| s.parse().unwrap()).collect();
    let mut lp = alias_loop(context, loop_var, &at);
    if barrier {
        // the minifier keeps the code around the loop as it keeps it around the barrier alone
        // (it would take statements into `for(j in ...)`): the same sites either way
        let b = crate::js_sites::BARRIER;
        lp = format!("{b}{lp}{b}");
    }
    Ok(js.replace(ALIAS_MARKER, &lp))
}

/// The sentinel indices of the (minified) loop replaced by `at`: a two-letter alias drops the
/// third, `+j[93393393]`, whatever the loop variable is called now.
pub(super) fn set_alias_indices(js: &str, at: &[usize]) -> Result<String> {
    let mut js = js.to_string();
    if at.len() == 2 {
        let third = format!("[{}]", ALIAS_SENTINELS[2]);
        let i = js.find(&third).ok_or("the minified alias loop lost its third index")?;
        let b = js.as_bytes();
        let mut s = i;
        while s > 0 && is_word(b[s - 1]) {
            s -= 1;
        }
        if s == 0 || b[s - 1] != b'+' {
            return Err("the minified alias loop doesn't end in +j[...]".into());
        }
        js.replace_range(s - 1..i + third.len(), "");
    }
    for (k, s) in at.iter().zip(ALIAS_SENTINELS) {
        js = js.replace(s, &k.to_string());
    }
    Ok(js)
}

/// The aliases whose page compresses smallest with this code: none, or the letter indices (one
/// or two after the first letter, as the config allows) and the methods they rename.
pub fn best_aliases(src: &PageSources, code: &[String], uniforms: &[(String, String)]) -> Result<Aliases> {
    Ok(alias_candidates(src, code, uniforms)?.swap_remove(0))
}

/// The aliases worth trying, smallest page first: no aliases and the most promising letter
/// choices (see best_aliases).
pub fn alias_candidates(src: &PageSources, code: &[String], uniforms: &[(String, String)]) -> Result<Vec<Aliases>> {
    let cfg = &src.aliases;
    if cfg.mode == AliasMode::Off || !src.js.contains(ALIAS_MARKER) {
        return Ok(vec![Aliases::default()]);
    }
    // the calls as the page has them: DEBUG and DROP blocks resolved, minified if asked
    let mut js = script_text(src, false)?;
    js = expand_alias_marker(&js, &src.context, &cfg.loop_var, false, false)?;
    js = crate::annotations::to_alt_calls(&js)?;
    js = crate::js::rename_variables(&js, &src.js_named, &src.context)?;
    let mut context = src.context.clone();
    if src.minify {
        (js, context) = crate::js::minify(&js, &src.context, &src.mangle_keep(), src.js_variant)?;
    } else if src.api == Api::WebGpu {
        js = crate::js::fold_webgpu_constants(&js)?;
    }
    if src.drop_vars {
        js = crate::js::drop_top_level_declarations(&js)?;
    }
    // the calls on the context: `context.name`, and `/*@WEBGL*/.name` inside `with`
    let mut used = used_methods(&js, &context, src.api)?;
    used.extend(used_methods(&js, WEBGL_WITH, src.api)?);
    used.sort();
    used.dedup();
    let uses: Vec<&str> = member_uses(&js, &context).into_iter().chain(member_uses(&js, WEBGL_WITH)).map(|u| u.2).collect();
    let calls: Vec<(String, usize)> = used.iter().map(|m| (m.clone(), uses.iter().filter(|u| **u == m).count())).collect();
    let counts: std::collections::HashMap<&str, usize> = calls.iter().map(|(m, c)| (m.as_str(), *c)).collect();
    // inside `with`, a script name that is one of the loop's keys would mean the context's
    // property: such letter choices are left out
    let bare: Vec<&str> = member_uses(&js, WEBGL_WITH).into_iter().map(|u| u.2).collect();
    // (the names the search won't rename: it keeps its own off the keys, reserve_loop_keys)
    let names: std::collections::HashSet<String> = if js.contains(WEBGL_WITH) || has_with_context(&js, &context) {
        let bare = drop_webgl_with(&js);
        let sn = src.names_of(&bare, &context)?;
        let mut fixed: std::collections::HashSet<String> =
            sn.reserved.iter().filter(|n| !crate::js::JS_KEYWORDS.contains(&n.as_str())).cloned().collect();
        if sn.names.is_empty() {
            fixed.extend(crate::js::identifiers(&bare)?);
        }
        fixed
    } else {
        Default::default()
    };

    // every set of increasing indices (another order of the same indices gives the same
    // collisions)
    let mut sets: Vec<Vec<usize>> = Vec::new();
    if cfg.letters != AliasLetters::Three {
        sets.extend((0..24).flat_map(|a| (a + 1..25).map(move |b| vec![a, b])));
    }
    if cfg.letters != AliasLetters::Two {
        sets.extend((0..19).flat_map(|a| (a + 1..20).flat_map(move |b| (b + 1..21).map(move |c| vec![a, b, c]))));
    }
    // estimate: bytes the renamed calls save, minus the loop's extra letters; the best few of
    // each length are compressed
    let mut scored: Vec<(i64, Aliases)> = sets
        .into_iter()
        .filter_map(|at| {
            let mut methods = safe_methods(&used, &at, cfg.mode, src.api);
            // a bare call can't be a keyword: `if(...)` (`p.if(...)` is fine)
            methods.retain(|m| !bare.contains(&m.as_str()) || !RESERVED_ALIASES.contains(&alias_key(m, &at).as_str()));
            if methods.is_empty() || (!names.is_empty() && !loop_keys(&at, src.api).is_disjoint(&names)) {
                return None;
            }
            let saved: i64 = methods.iter().map(|m| counts[m.as_str()] as i64 * (m.len() as i64 - at.len() as i64)).sum();
            Some((saved - 5 * at.len() as i64, Aliases { at, methods }))
        })
        .collect();
    scored.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    // the best few of each length, starting with the first letter or not: the estimate doesn't
    // see how well the aliases compress, and first letters tend to compress better
    let mut candidates = vec![Aliases::default()];
    for len in [2, 3] {
        for first in [true, false] {
            let group = scored.iter().filter(|(_, a)| a.at.len() == len && (a.at[0] == 0) == first);
            candidates.extend(group.take(cfg.candidates).map(|(_, a)| a.clone()));
        }
    }
    // their pages costed at once
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let sizes = crate::search::optimizer::par_map(&candidates, threads, |a| -> Result<usize> {
        Ok(crate::compress::cost(&build_page(src, code, false, a, JsNames::AsWritten, uniforms)?.1, &crate::compress::MODES))
    });
    let mut sized: Vec<(usize, usize, Aliases)> = Vec::with_capacity(candidates.len());
    for (k, (size, a)) in sizes.into_iter().zip(candidates).enumerate() {
        sized.push((size?, k, a));
    }
    sized.sort_by_key(|s| (s.0, s.1));
    Ok(sized.into_iter().map(|s| s.2).collect())
}

#[cfg(test)]
mod tests {
    use super::super::orders::{FIREFOX, FIREFOX2, SAFARI, SAFARI2, WEBGL1, WEBGL2};
    use super::*;

    #[test]
    fn browser_orders_have_the_webgl2_names() {
        assert!(FIREFOX2.iter().all(|n| WEBGL2.contains(n)));
        assert_eq!(FIREFOX2.len(), WEBGL2.len() - 3);
        // WebGL 2 has every WebGL 1 name
        assert!(WEBGL1.iter().all(|n| WEBGL2.contains(n)));
        // and its own aliases: with WebGL 2's names, Chrome's j[0]+j[6] gives getExtension's key
        // to getInternalformatParameter (why Newton Protocol's 2019 release no longer runs)
        assert!(
            !safe_methods(&["getExtension".to_string()], &[0, 6], AliasMode::Chrome, Api::WebGl2).contains(&"getExtension".to_string())
        );
        assert!(safe_methods(&["getExtension".to_string()], &[0, 6], AliasMode::Chrome, Api::WebGl1).contains(&"getExtension".to_string()));
        assert!(SAFARI2.iter().all(|n| WEBGL2.contains(n)));
        assert_eq!(SAFARI2.len(), WEBGL2.len() - 4);
        // Safari's own order decides too: chrome_firefox_safari keeps only what wins in all three
        let used: Vec<String> = ["drawArrays", "getExtension", "uniform1i", "bindTexture"].iter().map(|s| s.to_string()).collect();
        let all = safe_methods(&used, &[0, 6], AliasMode::ChromeFirefoxSafari, Api::WebGl2);
        assert!(all.iter().all(|m| safe_methods(&used, &[0, 6], AliasMode::ChromeFirefox, Api::WebGl2).contains(m)));
    }

    #[test]
    fn browser_orders_have_the_webgl1_names() {
        assert!(FIREFOX.iter().all(|n| WEBGL1.contains(n)));
        assert!(SAFARI.iter().all(|n| WEBGL1.contains(n)));
        assert_eq!(FIREFOX.len(), WEBGL1.len() - 3);
        assert_eq!(SAFARI.len(), WEBGL1.len() - 4);
    }

    #[test]
    fn alias_rules() {
        // at index 9 bindTexture, bindBuffer and blendColor all have the alias "br": Chrome gives it
        // to bindTexture (last in its order), Firefox to blendColor
        let used: Vec<String> = ["bindTexture", "bindBuffer", "blendColor", "drawArrays"].map(String::from).to_vec();
        assert_eq!(safe_methods(&used, &[0, 9], AliasMode::Chrome, Api::WebGl1), ["bindTexture", "drawArrays"]);
        assert_eq!(safe_methods(&used, &[0, 9], AliasMode::ChromeFirefox, Api::WebGl1), ["drawArrays"]);
        assert_eq!(safe_methods(&used, &[0, 9], AliasMode::Unique, Api::WebGl1), ["drawArrays"]);
        assert!(safe_methods(&used, &[0, 9], AliasMode::Off, Api::WebGl1).is_empty());
        for at in [vec![0, 6], vec![0, 9], vec![0, 4, 9], vec![1, 6], vec![2, 5, 7]] {
            for m in safe_methods(&used, &at, AliasMode::Unique, Api::WebGl1) {
                let key = alias_key(&m, &at);
                assert_eq!(WEBGL1.iter().filter(|n| alias_key(n, &at) == key).count(), 1, "{m} at {at:?}");
            }
            // a method safe in every browser is safe in each
            for m in safe_methods(&used, &at, AliasMode::ChromeFirefoxSafari, Api::WebGl1) {
                assert!(safe_methods(&used, &at, AliasMode::ChromeFirefox, Api::WebGl1).contains(&m));
            }
        }
        // every key the loop gives, methods and constants: inside `with` no script name may be one
        let keys = loop_keys(&[0, 6], Api::WebGl1);
        assert!(keys.contains("dr") && keys.contains("bD") && keys.contains("CA") && keys.contains("ce"));
        assert!(!keys.contains("d") && !keys.contains("drawArrays"));
        assert_eq!(drop_webgl_with("with(g)WEBGL_WITH_CONTEXT.dr(4,0,3),g.dr(4,0,3)"), "with(g)dr(4,0,3),g.dr(4,0,3)");
        assert!(RESERVED_ALIASES.contains(&alias_key("bindBuffer", &[1, 6]).as_str()));
        assert_eq!(alias_key("drawArrays", &[0, 4, 9]), "dAs");
        assert_eq!(alias_key("clear", &[0, 4, 9]), "crundefined");
        assert_eq!(alias_loop("g", "j", &[0, 4, 9]), "for(j in g)g[j[0]+j[4]+j[9]]=g[j]");
        assert_eq!(alias_loop("g", "j", &[1, 6]), "for(j in g)g[j[1]+j[6]]=g[j]");
        // with a first index other than 0 a method's alias can be a constant's: never safe
        let at = [1, 4];
        for m in safe_methods(&WEBGL1.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &at, AliasMode::Unique, Api::WebGl1) {
            let key = alias_key(&m, &at);
            assert!(crate::webgl_constants::WEBGL_CONSTANTS.iter().all(|(c, _)| alias_key(c, &at) != key), "{m}");
        }
    }
}
