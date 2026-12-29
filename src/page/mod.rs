//! The page: DEBUG and DROP blocks, the script and the shaders put in the page, the WebGL method
//! aliases (aliases.rs) and the JavaScript stripper (strip.rs). PageTemplate (template.rs) strips the page once
//! with the shader code as markers, so the size search's cost only substitutes strings: the
//! stripper keeps template literals (where the shader code and uniform names go) verbatim.

mod aliases;
mod orders;
mod strip;
mod template;
mod webgl_calls;

pub use aliases::*;
pub use orders::*;
pub use strip::*;
pub use template::PageTemplate;
pub use webgl_calls::*;

use crate::api::Api;
use crate::glsl::ast::Lang;
use crate::glsl::parse::Result;
use crate::search::choices::is_swizzle_name;

// ---------------------------------------------------------------- DEBUG and DROP blocks

/// The block annotations resolved before anything reads the code: their opening and closing
/// markers.
const BLOCKS: [(&str, &str); 2] = [("DEBUG", "END_DEBUG"), ("DROP", "END_DROP")];

/// Whether the text has a DEBUG or DROP marker.
pub fn has_blocks(text: &str) -> bool {
    BLOCKS.iter().any(|b| text.contains(&format!("/*@{}*/", b.0)) || text.contains(&format!("/*@{}*/", b.1)))
}

/// `/*@DEBUG*/ ... /*@END_DEBUG*/` blocks are kept with `debug` (data/debug.html) and dropped
/// otherwise; `/*@DROP*/ ... /*@END_DROP*/` blocks are always dropped. They nest and may cut
/// across anything, since nothing has parsed the text yet. A marker alone on its line takes the
/// line with it; elsewhere only the marker goes.
pub fn resolve_blocks(source: &str, debug: bool, name: &str) -> Result<String> {
    if !source.contains("/*@") {
        return Ok(source.to_string());
    }
    let mut out = String::with_capacity(source.len());
    // per open block: whether it is kept
    let mut stack: Vec<(&str, bool)> = Vec::new();
    let mut pos = 0;
    let mut search = 0;
    while let Some(k) = source[search..].find("/*@") {
        let at = search + k;
        let Some(e) = source[at..].find("*/") else { break };
        let end = at + e + 2;
        let word = source[at + 3..end - 2].trim();
        let open = BLOCKS.iter().find(|b| b.0 == word);
        let close = BLOCKS.iter().find(|b| b.1 == word);
        if open.is_none() && close.is_none() {
            search = end;
            continue;
        }
        // alone on its line: the whole line, its line break included
        let ls = source[..at].rfind('\n').map_or(0, |i| i + 1);
        let le = source[end..].find('\n').map_or(source.len(), |i| end + i + 1);
        let alone = source[ls..at].trim().is_empty() && source[end..le].trim().is_empty();
        let (cut_s, cut_e) = if alone { (ls, le) } else { (at, end) };
        if stack.iter().all(|b| b.1) {
            out.push_str(&source[pos..cut_s]);
        }
        let line = source[..at].matches('\n').count() + 1;
        if let Some(b) = open {
            stack.push((b.1, b.0 == "DEBUG" && debug));
        } else {
            match stack.pop() {
                Some((want, _)) if want == word => {}
                Some((want, _)) => return Err(format!("{name}:{line}: /*@{word}*/ where /*@{want}*/ closes the open block")),
                None => return Err(format!("{name}:{line}: /*@{word}*/ without its opening marker")),
            }
        }
        pos = cut_e;
        search = cut_e;
    }
    if let Some((want, _)) = stack.last() {
        return Err(format!("{name}: a block not closed: /*@{want}*/ missing"));
    }
    out.push_str(&source[pos..]);
    Ok(out)
}

/// What the script's variables are called in the page.
#[derive(Clone, Copy, Debug)]
pub enum JsNames<'a> {
    /// as the (minified) script has them
    AsWritten,
    /// a hole per variable (js::name_hole), for the size search's page template
    Holes,
    /// these names (js::ScriptNames::fill)
    Given(&'a [String]),
}

/// The tags a browser recognizes as HTML at the start of a response that has no Content-Type
/// (WHATWG MIME Sniffing, "identifying a resource with an unknown MIME type").
const SNIFF_TAGS: [&str; 17] = [
    "!doctype html", "html", "head", "script", "iframe", "h1", "div", "font", "table", "a", "style", "title", "b", "body", "br", "p", "!--",
];

/// Whether a browser shows the page as HTML when it comes without a Content-Type, as the .cmd
/// serves it: after leading whitespace, one of SNIFF_TAGS (any case) followed by a space or '>'.
pub fn sniffs_as_html(page: &str) -> bool {
    let rest = page.trim_start_matches(['\t', '\n', '\x0c', '\r', ' ']).as_bytes();
    SNIFF_TAGS.iter().any(|tag| {
        let n = tag.len() + 1;
        rest.len() > n && rest[0] == b'<' && rest[1..n].eq_ignore_ascii_case(tag.as_bytes()) && (rest[n] == b' ' || rest[n] == b'>')
    })
}

// ---------------------------------------------------------------- the page

/// A number as JavaScript source: integers without a point, else the shortest form without "0.".
pub fn js_number(x: f64) -> String {
    if x == x.trunc() {
        return format!("{}", x as i64);
    }
    let text = format!("{x:?}");
    text.strip_prefix("0.").map_or(text.clone(), |t| format!(".{t}"))
}

/// Between two script parts: they go through the minifier and the searches as one script, with a marker
/// there that nothing moves or joins across (annotations::to_debugger, js_sites, js_live).
pub const PART: &str = "/*@P@*/";

/// The script parts' texts as one script.
pub fn join_parts(parts: &[String]) -> String {
    // (a part may end without a semicolon)
    parts.join(&format!("\n;{PART}\n"))
}

/// The script's parts, each without the empty statements around the marker.
fn split_parts(js: &str) -> Vec<String> {
    let parts: Vec<&str> = js.split(PART).collect();
    let last = parts.len() - 1;
    let trimmed = parts.iter().enumerate().map(|(k, part)| {
        let mut text = *part;
        if k > 0 {
            text = text.trim_start();
            text = text.strip_prefix(';').unwrap_or(text);
        }
        // the `;` before the marker, unless it is a loop's empty body
        match text.trim_end().strip_suffix(';') {
            Some(short) if k < last && crate::js::check_parses(short).is_ok() => short,
            _ => text,
        }
    });
    trimmed.map(str::to_string).collect()
}

/// Where the page takes each of several script parts: `<script>CODE_<PART></script>`, in the parts' order.
fn part_places(html: &str, markers: &[String]) -> Result<Vec<std::ops::Range<usize>>> {
    let mut places: Vec<std::ops::Range<usize>> = Vec::new();
    for marker in markers {
        let mut found = html.match_indices("<script>").filter_map(|(at, tag)| {
            let start = at + tag.len();
            let end = html[start..].find("</script>").map_or(html.len(), |n| start + n);
            (html[start..end].trim() == marker).then_some(start..end)
        });
        let place = match (found.next(), found.next()) {
            (Some(place), None) => place,
            (None, _) => {
                return Err(format!(
                    "js: no <script>{marker}</script> in the page (each of several script parts has an element of its own)"
                ));
            }
            _ => return Err(format!("js: <script>{marker}</script> twice in the page")),
        };
        if places.last().is_some_and(|before| before.start > place.start) {
            return Err(format!("js: {marker} comes earlier in the page than the part before it: list the parts in the page's order"));
        }
        places.push(place);
    }
    Ok(places)
}

/// What several script parts need to be one script to the minifier and the searches, and elements of their own
/// in the page.
pub fn check_parts(src: &PageSources) -> Result<()> {
    if src.js_markers.len() < 2 {
        return Ok(());
    }
    part_places(&src.html, &src.js_markers)?;
    let js = expand_alias_marker(&script_text(src, false)?, &src.context, &src.aliases.loop_var, false, false)?;
    let js = crate::annotations::to_alt_calls(&js)?;
    let parts: Vec<&str> = js.split(PART).collect();
    if parts.len() != src.js_markers.len() {
        return Err("js: a /*@DEBUG*/ or /*@DROP*/ block goes from one script part into another".into());
    }
    let mut names: Vec<(String, &String)> = Vec::new();
    for (part, marker) in parts.iter().zip(&src.js_markers) {
        for name in crate::js::declared_functions(part).map_err(|e| format!("{marker}: {e}"))? {
            // (in one script the last one would be there from the start)
            if let Some((_, other)) = names.iter().find(|(n, m)| *n == name && *m != marker) {
                return Err(format!("js: function {name} is declared in {other} and in {marker}: give one of them another name"));
            }
            names.push((name, marker));
        }
    }
    Ok(())
}

/// The text with its one `token` replaced.
fn replace_token(text: &str, token: &str, value: &str) -> Result<String> {
    let n = text.matches(token).count();
    if n != 1 {
        return Err(format!("Expected exactly one '{token}', found {n}"));
    }
    Ok(text.replacen(token, value, 1))
}

/// The page's sources: the script, the page, the script's tokens (name, value; longest first),
/// the WebGL context variable whose methods get aliases and each shader part's marker in the
/// script.
#[derive(Clone, Debug)]
pub struct PageSources {
    pub js: String,
    pub html: String,
    pub tokens: Vec<(String, String)>,
    pub context: String,
    pub markers: Vec<String>,
    /// `CODE_<NAME>` of each script part: where the page takes it. js has the parts joined (join_parts)
    pub js_markers: Vec<String>,
    /// minify the script with Oxc (js.rs) after its DEBUG and DROP blocks are resolved
    pub minify: bool,
    /// which WebGL methods get aliases, and how (the script's CODE_WEBGL_ALIASES)
    pub aliases: AliasConfig,
    /// WebGL 1 or 2: which context names the aliases are checked against
    pub api: Api,
    /// the annotation groups of the page and the script (html and js hold their markers)
    pub annotations: crate::annotations::Annotations,
    /// squeeze_html the markup
    pub html_minify: bool,
    /// the script's variables written `name /*@KEEP*/`, and the names `/*@NAME*/` gives: never
    /// renamed
    pub js_kept: Vec<String>,
    /// the script's variables written `from /*@NAME to*/`: (from, to), renamed before anything
    /// else (js::rename_variables)
    pub js_named: Vec<(String, String)>,
    /// the globals the markup's event handlers name (`onclick="go()"`): kept
    pub html_names: Vec<String>,
    /// opt.js.rename_globals: the search renames the undeclared globals the script assigns
    pub rename_globals: bool,
    /// opt.js.drop_top_level_vars: top-level var, let and const declarations lose their keyword
    /// (js::drop_top_level_declarations)
    pub drop_vars: bool,
    /// keep_short_names: the script's one-letter variable names as written (short_script_names),
    /// which the minifier keeps and the search leaves unless released
    pub js_short: Vec<String>,
    /// what the script's own sites are (js_sites; no kinds: none marked)
    pub site_opts: crate::js_sites::SiteOptions,
    /// The compressor's option set (js::VARIANTS), pick_js_variant's choice.
    pub js_variant: usize,
    /// the first of the annotation groups js_sites found (they follow the author's)
    pub auto_base: usize,
}

impl PageSources {
    /// The names the search never renames: the kept ones and those the markup names.
    fn script_keep(&self) -> Vec<String> {
        let mut v: Vec<String> = self.js_kept.iter().chain(&self.html_names).cloned().collect();
        v.sort();
        v.dedup();
        v
    }

    /// js: the release script; context: the WebGL context's variable in it (the minifier may
    /// have renamed it)
    fn names_of(&self, js: &str, context: &str) -> Result<std::sync::Arc<crate::js::ScriptNames>> {
        let groups = &self.annotations.groups;
        let trades = |&g: &usize| groups[g].kind == crate::annotations::GroupKind::Reorder;
        let found = self.auto_base.min(groups.len())..groups.len();
        let theirs = (0..found.start).filter(trades).collect();
        let sites = crate::js::Sites { reorder: found.clone().filter(trades).collect(), theirs, found };
        crate::js::script_names(js, self.minify, &self.script_keep(), &self.js_short, self.rename_globals, context, &sites)
    }

    /// The names the minifier's mangler leaves alone: the kept ones and the short ones.
    fn mangle_keep(&self) -> Vec<String> {
        let mut v: Vec<String> = self.js_kept.iter().chain(&self.js_short).cloned().collect();
        v.sort();
        v.dedup();
        v
    }
}

/// The names in the markup's event handler attributes (`onclick="go(1)"`: go): globals the
/// script must keep.
pub fn handler_names(html: &str) -> Vec<String> {
    let b = html.as_bytes();
    let lower = html.to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while let Some(k) = lower[i..].find("on") {
        let s = i + k;
        i = s + 2;
        if s > 0 && (b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'-' || b[s - 1] == b'_') {
            continue;
        }
        let mut e = s + 2;
        while e < b.len() && b[e].is_ascii_alphabetic() {
            e += 1;
        }
        let mut v = e;
        while v < b.len() && b[v] == b' ' {
            v += 1;
        }
        if e == s + 2 || v >= b.len() || b[v] != b'=' {
            continue;
        }
        v += 1;
        while v < b.len() && b[v] == b' ' {
            v += 1;
        }
        let (start, end) = match b.get(v) {
            Some(&q) if q == b'"' || q == b'\'' => (v + 1, html[v + 1..].find(q as char).map_or(b.len(), |n| v + 1 + n)),
            _ => (v, html[v..].find(|c: char| c.is_whitespace() || c == '>').map_or(b.len(), |n| v + n)),
        };
        let value = &html[start..end];
        let mut word = String::new();
        let mut property = false;
        for c in value.chars().chain(std::iter::once(' ')) {
            if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
                word.push(c);
            } else {
                if word.chars().next().is_some_and(|c| !c.is_ascii_digit()) && !property {
                    out.push(word.clone());
                }
                word.clear();
                property = c == '.';
            }
        }
        i = end;
    }
    out.sort();
    out.dedup();
    out
}

/// The script, DEBUG and DROP blocks resolved and the calls of the WebGL annotations on the context.
fn script_text(src: &PageSources, debug: bool) -> Result<String> {
    let js = resolve_blocks(&src.js, debug, "the script")?;
    place_webgl_calls(&js, if src.api == Api::WebGpu { "" } else { &src.context }, debug)
}

/// The script's variables and the undeclared globals it assigns, as written (js::script_variables):
/// DEBUG and DROP blocks resolved.
pub fn script_variables(src: &PageSources) -> Result<std::collections::HashSet<String>> {
    let js = script_text(src, false)?;
    let js = expand_alias_marker(&js, &src.context, &src.aliases.loop_var, false, false)?;
    let (marked, _) = crate::annotations::to_debugger(&js)?;
    crate::js::script_variables(&marked)
}

/// The script's one-letter variable names as written (for keep_short_names): DEBUG and DROP blocks
/// resolved, before it is minified.
pub fn short_script_names(src: &PageSources) -> Result<Vec<String>> {
    let js = script_text(src, false)?;
    let js = expand_alias_marker(&js, &src.context, &src.aliases.loop_var, false, false)?;
    let js = crate::js::rename_variables(&js, &src.js_named, &src.context)?;
    let (marked, _) = crate::annotations::to_debugger(&js)?;
    crate::js::short_bindings(&marked)
}

fn find_word_token(js: &str) -> Option<String> {
    // \bP_[A-Z0-9_]+\b
    let b = js.as_bytes();
    let mut i = 0;
    while let Some(k) = js[i..].find("P_") {
        let s = i + k;
        let before_ok = s == 0 || !(b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_');
        let mut e = s + 2;
        while e < b.len() && (b[e].is_ascii_uppercase() || b[e].is_ascii_digit() || b[e] == b'_') {
            e += 1;
        }
        let after_ok = e == b.len() || !(b[e].is_ascii_alphanumeric() || b[e] == b'_');
        if before_ok && e > s + 2 && after_ok {
            return Some(js[s..e].to_string());
        }
        i = s + 1;
    }
    None
}

impl PageSources {
    /// The compressor option set (js::VARIANTS) whose page compresses smallest with this shader
    /// code (each with its best aliases), set in js_variant; the .cmd sizes, VARIANTS' order.
    pub fn pick_js_variant(
        &mut self,
        code: &[String],
        uniforms: &[(String, String)],
        modes: &[crate::compress::Mode],
    ) -> Result<Vec<usize>> {
        // the variants at once, each on its own copy of the sources
        let variants: Vec<usize> = (0..crate::js::VARIANTS.len()).collect();
        let sizes = crate::search::optimizer::par_map(&variants, variants.len(), |&v| -> Result<usize> {
            let mut src = self.clone();
            src.js_variant = v;
            let aliases = best_aliases(&src, code, uniforms)?;
            let (_, page) = build_page(&src, code, false, &aliases, JsNames::AsWritten, uniforms)?;
            Ok(crate::compress::cost(&page, modes))
        });
        let sizes = sizes.into_iter().collect::<Result<Vec<usize>>>()?;
        // the first smallest: Oxc's own choice on a tie. The search can take a sequence apart, not put
        // statements together: those without sequences have to be more than that much smaller
        const SEQUENCES_WORTH: usize = 3;
        let size = |v: usize| sizes[v] + if crate::js::VARIANTS[v].2 { 0 } else { SEQUENCES_WORTH };
        self.js_variant = (0..sizes.len()).min_by_key(|&v| (size(v), v)).unwrap();
        Ok(sizes)
    }

    /// Finds the script's own sites of these kinds (js_sites) and adds their groups to the
    /// annotations, after the author's. Every release script then has their markers.
    pub fn find_script_sites(&mut self, opts: crate::js_sites::SiteOptions) -> Result<()> {
        self.annotations.groups.retain(|g| !g.found);
        self.auto_base = self.annotations.groups.len();
        self.site_opts = opts;
        if self.site_opts.kinds.is_empty() {
            return Ok(());
        }
        let (js, _) = release_script_raw(self, false, &Aliases::default())?;
        let found = crate::js_sites::mark(&js, self.auto_base, &self.site_opts)?;
        self.annotations.groups.extend(found.groups);
        Ok(())
    }

    /// The found sites' groups.
    fn auto_groups(&self) -> &[crate::annotations::Group] {
        &self.annotations.groups[self.auto_base.min(self.annotations.groups.len())..]
    }
}

/// The script before its variables are named, uniforms renamed and tokens and shader code filled
/// in: DEBUG and DROP blocks resolved (`debug`), the alias loop written, minified, methods renamed, its own
/// sites marked (js_sites). Also the context's variable in it (the minifier may rename it).
fn release_script_context(src: &PageSources, debug: bool, aliases: &Aliases) -> Result<(String, String)> {
    let (mut js, context) = release_script_raw(src, debug, aliases)?;
    if !src.site_opts.kinds.is_empty() {
        let found = crate::js_sites::mark(&js, src.auto_base, &src.site_opts)?;
        let same =
            |a: &crate::annotations::Group, b: &crate::annotations::Group| a.kind == b.kind && a.members == b.members && a.auto == b.auto;
        let matches = found.groups.len() == src.auto_groups().len() && found.groups.iter().zip(src.auto_groups()).all(|(a, b)| same(a, b));
        js = if matches {
            found.text
        } else if debug {
            // the debug page's own code may have other sites: it prints them as written
            crate::js_sites::drop_barriers(&js)
        } else {
            let at = found
                .groups
                .iter()
                .zip(src.auto_groups())
                .position(|(a, b)| !same(a, b))
                .unwrap_or(found.groups.len().min(src.auto_groups().len()));
            return Err(format!(
                "the script's sites (js_sites) differ from one build of the script to the next: {} and {} groups, from group {at}: {:?} / {:?}",
                found.groups.len(),
                src.auto_groups().len(),
                found.groups.get(at).map(|g| (g.kind, g.members, &g.auto)),
                src.auto_groups().get(at).map(|g| (g.kind, g.members, &g.auto)),
            ));
        };
    }
    if !aliases.at.is_empty() {
        js = set_alias_indices(&js, &aliases.at)?;
        js = rename_methods(&js, &context, &aliases.at, &aliases.methods);
        js = rename_methods(&js, WEBGL_WITH, &aliases.at, &aliases.methods);
    }
    Ok((drop_webgl_with(&js), context))
}

/// release_script_context up to its sites: the barrier still in where the alias loop isn't, the
/// methods not renamed yet.
fn release_script_raw(src: &PageSources, debug: bool, aliases: &Aliases) -> Result<(String, String)> {
    let mut js = script_text(src, debug)?;
    js = expand_alias_marker(&js, &src.context, &src.aliases.loop_var, !aliases.at.is_empty(), !src.site_opts.kinds.is_empty())?;
    code_script(src, js, true)
}

/// The script with its variables named as `/*@NAME*/` says, minified (if it is; `mangle`: renamed too)
/// and its top-level keywords dropped; and the context's variable in it.
fn code_script(src: &PageSources, mut js: String, mangle: bool) -> Result<(String, String)> {
    // groups inside expressions are calls until the names are in (build_page_with)
    js = crate::annotations::to_alt_calls(&js)?;
    js = crate::js::rename_variables(&js, &src.js_named, &src.context)?;
    let mut context = src.context.clone();
    if src.minify {
        // annotation markers go through Oxc as `debugger;` statements (annotations/script.rs)
        let (marked, ids) = crate::annotations::to_debugger(&js)?;
        if mangle {
            (js, context) = crate::js::minify(&marked, &src.context, &src.mangle_keep(), src.js_variant)?;
        } else {
            js = crate::js::minify_readable(&marked, &src.context, src.js_variant)?;
        }
        js = crate::annotations::from_debugger(&js, &ids)?;
    } else if src.api == Api::WebGpu {
        js = crate::js::fold_webgpu_constants(&js)?;
    }
    if src.drop_vars {
        js = crate::js::drop_top_level_declarations(&js)?;
    }
    Ok((js, context))
}

/// The release script as the report reads it, for pairing its names with the page's: no alias
/// loop and no renamed methods, minified (if it is) without renaming, tokens filled in, stripped,
/// with the annotation groups as chosen. The shader markers stay. One text per script part.
pub fn readable_scripts(src: &PageSources, choices: &[Vec<usize>]) -> Result<Vec<String>> {
    let mut js = script_text(src, false)?;
    js = expand_alias_marker(&js, &src.context, &src.aliases.loop_var, false, false)?;
    js = code_script(src, js, false)?.0;
    js = crate::annotations::from_alt_calls(&js)?;
    js = drop_webgl_with(&js);
    for (key, value) in &src.tokens {
        js = js.replace(key.as_str(), value);
    }
    let resolved = |js: &String| {
        let js = strip(js)?;
        src.annotations.resolve(&js, choices).or_else(|_| src.annotations.resolve(&js, &src.annotations.identity()))
    };
    split_parts(&js).iter().map(resolved).collect()
}

/// The release script's variables with these aliases (the name search's).
pub fn script_names(src: &PageSources, aliases: &Aliases) -> Result<std::sync::Arc<crate::js::ScriptNames>> {
    let (js, context) = release_script_context(src, false, aliases)?;
    src.names_of(&js, &context)
}

/// Whether the script has `with (context)` (spaces allowed).
fn has_with_context(js: &str, context: &str) -> bool {
    let compact: String = js.chars().filter(|c| !c.is_whitespace()).collect();
    let pat = format!("with({context})");
    compact.match_indices(&pat).any(|(i, _)| i == 0 || !is_word(compact.as_bytes()[i - 1]))
}

/// Inside `with (context)` a script name that is one of the context's properties, or a key the
/// alias loop gives one, would mean that property: the search's names are kept off every key of
/// every letter choice it switches between, and off the properties' own names.
pub fn reserve_loop_keys(
    src: &PageSources,
    names: std::sync::Arc<crate::js::ScriptNames>,
    choices: &[Aliases],
) -> std::sync::Arc<crate::js::ScriptNames> {
    if !has_with_context(&src.js, &src.context) {
        return names;
    }
    let mut n = (*names).clone();
    for a in choices.iter().filter(|a| !a.at.is_empty()) {
        n.reserved.extend(loop_keys(&a.at, src.api));
    }
    n.reserved.extend(src.api.chrome_order().iter().map(|s| s.to_string()));
    n.reserved.extend(crate::webgl_constants::WEBGL_CONSTANTS.iter().map(|(c, _)| c.to_string()));
    std::sync::Arc::new(n)
}

/// build_page: (the script parts before stripping, the finished one-line page). code: the shader code
/// per part (common, then the programs); uniforms: (original, new) names.
pub fn build_page(
    src: &PageSources,
    code: &[String],
    debug: bool,
    aliases: &Aliases,
    names: JsNames,
    uniforms: &[(String, String)],
) -> Result<(Vec<String>, String)> {
    build_page_with(src, code, debug, aliases, names, uniforms, Some(&src.annotations.identity()))
}

/// build_page with the annotation groups printed as chosen; None: the markers stay (for
/// PageTemplate).
pub fn build_page_with(
    src: &PageSources,
    code: &[String],
    debug: bool,
    aliases: &Aliases,
    names: JsNames,
    uniforms: &[(String, String)],
    choices: Option<&[Vec<usize>]>,
) -> Result<(Vec<String>, String)> {
    let (mut js, context) = release_script_context(src, debug, aliases)?;
    match names {
        JsNames::AsWritten => {}
        JsNames::Holes => js = src.names_of(&js, &context)?.template.clone(),
        JsNames::Given(n) => js = src.names_of(&js, &context)?.fill(n),
    }
    let mut scripts = split_parts(&js);
    for js in &mut scripts {
        *js = crate::annotations::from_alt_calls(js)?;
        // A uniform the script never names (a sampler left on texture unit 0) can't depend on its
        // name, so it is renamed like any other
        *js = rename_uniforms(js, uniforms);
        for (key, value) in &src.tokens {
            *js = js.replace(key.as_str(), value);
        }
        if let Some(t) = find_word_token(js) {
            return Err(format!("Unreplaced tokens in the script: {t}"));
        }
    }
    // GLSL ES 3.00 wants `#version 300 es` first: in front of common when the script has it
    // (it goes in front of every shader), else in front of each shader
    let version = src.api.version_line();
    let holds = |scripts: &[String], marker: &str| scripts.iter().position(|js| js.contains(marker));
    let common = src.markers.first().is_some_and(|m| holds(&scripts, m).is_some());
    for (k, (marker, part)) in src.markers.iter().zip(code).enumerate() {
        // a part may be left out of the script when it is empty (no music shader)
        let at = holds(&scripts, marker);
        if at.is_some() || !part.is_empty() {
            let first = !version.is_empty() && at.is_some() && (k == 0 || !common);
            let text = if first { format!("{version}{part}") } else { part.clone() };
            let at = at.unwrap_or(0);
            if holds(&scripts[at + 1..], marker).is_some() {
                return Err(format!("'{marker}' is in two script parts"));
            }
            scripts[at] = replace_token(&scripts[at], marker, &text)?;
        }
    }
    let page = match &src.js_markers[..] {
        [marker] => replace_token(&src.html, marker, &scripts[0])?,
        markers => {
            let mut page = src.html.clone();
            for (place, js) in part_places(&src.html, markers)?.into_iter().zip(&scripts).rev() {
                page.replace_range(place, js);
            }
            page
        }
    };
    let mut page = strip_page(page.trim(), src.html_minify)?;
    if let Some(c) = choices {
        page = src.annotations.resolve(&page, c)?;
        for js in &mut scripts {
            *js = src.annotations.resolve(js, c)?;
        }
    }
    Ok((scripts, page))
}

/// A template literal's text that names a uniform or a uniform block, with the new names: `u`, or the
/// longer names of the members of blocks, structs and arrays (`Block.member`, `lights[1].color`).
fn renamed_literal(text: &str, uniforms: &[(String, String)]) -> Option<String> {
    let new = |old: &str| uniforms.iter().find(|(o, _)| o == old).map(|(_, new)| new.as_str());
    if text.starts_with(['$', '.']) {
        return None;
    }
    if let Some(n) = new(text) {
        return Some(n.to_string());
    }
    let (name, mut rest) = text.split_at(text.find(['.', '['])?);
    let mut out = new(name)?.to_string();
    while !rest.is_empty() {
        let word = |s: &str, ok: fn(char) -> bool| s.find(|c| !ok(c)).unwrap_or(s.len());
        let (step, after) = if let Some(index) = rest.strip_prefix('[') {
            let n = word(index, |c| c.is_ascii_digit());
            if n == 0 || !index[n..].starts_with(']') {
                return None;
            }
            rest.split_at(n + 2)
        } else {
            let n = word(rest.strip_prefix('.')?, |c| c.is_ascii_alphanumeric() || c == '_');
            if n == 0 {
                return None;
            }
            rest.split_at(n + 1)
        };
        match new(step) {
            Some(field) => {
                out.push('.');
                out.push_str(field.strip_prefix('.').unwrap_or(field));
            }
            // an index, or a field that keeps its name
            None if step.starts_with('[') || is_swizzle_name(&step[1..], Lang::Glsl) => out.push_str(step),
            // (another text that starts like one, `t.width`)
            None => return None,
        }
        rest = after;
    }
    Some(out)
}

/// The shader names renamed in the script (`uniforms`: (as the script writes it, its new name)): a
/// GLSL uniform or uniform block as a whole template literal (`` `u` ``), with the fields after it
/// (`.field` in the list), a `$name` (old starts with `$`) wherever the name is whole (all in one pass:
/// `$a$b` renamed one by one would run the first new name into the second old one).
pub fn rename_uniforms(js: &str, uniforms: &[(String, String)]) -> String {
    let dollar: Vec<(&str, &str)> = uniforms.iter().filter_map(|(old, new)| Some((old.strip_prefix('$')?, new.as_str()))).collect();
    // all in one pass: one after another, a new name that is a later one's old name was renamed again, and
    // two uniforms had one name
    let mut out = String::with_capacity(js.len());
    let mut rest = js;
    while let Some(at) = rest.find('`') {
        let name = &rest[at + 1..];
        let new = name.find('`').and_then(|n| renamed_literal(&name[..n], uniforms).map(|new| (n, new)));
        out.push_str(&rest[..=at]);
        rest = name;
        if let Some((n, new)) = new {
            out.push_str(&new);
            out.push('`');
            rest = &name[n + 1..];
        }
    }
    out.push_str(rest);
    if dollar.is_empty() {
        return out;
    }
    let b = out.as_bytes();
    let mut res = String::with_capacity(out.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            let mut e = i + 1;
            while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
                e += 1;
            }
            if let Some((_, new)) = dollar.iter().find(|(o, _)| *o == &out[i + 1..e]) {
                res.push_str(&out[last..i]);
                res.push_str(new);
                last = e;
            }
            i = e.max(i + 1);
        } else {
            i += 1;
        }
    }
    res.push_str(&out[last..]);
    res
}

/// A constant's value in a shader file (manchego.yaml constants' `{file, define}`), either
/// language: `#define NAME value` (GLSL), or else a `const` declaration with a number literal,
/// `const float NAME = value;` (GLSL) or `const NAME = value;` / `const NAME: f32 = value;` (WGSL;
/// a literal's `i` / `u` / `f` / `h` suffix dropped).
pub fn shader_define(text: &str, name: &str) -> Result<String> {
    let prefix = format!("#define {name} ");
    if let Some(v) = text.lines().find_map(|l| l.strip_prefix(&prefix).filter(|v| !v.is_empty() && !v.contains(char::is_whitespace))) {
        return Ok(v.to_string());
    }
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let b = text.as_bytes();
    let mut from = 0;
    while let Some(k) = text[from..].find("const").map(|k| k + from) {
        from = k + 5;
        if (k > 0 && word(b[k - 1])) || b.get(k + 5).is_some_and(|&c| word(c)) {
            continue;
        }
        let Some(end) = text[k..].find(';').map(|e| e + k) else { break };
        let Some((left, value)) = text[k + 5..end].split_once('=') else { continue };
        // the name: the last word before `=`, or before a WGSL `: type`
        let left = left.split(':').next().unwrap();
        if left.split_whitespace().last() != Some(name) {
            continue;
        }
        let value = value.trim();
        let number = value.strip_suffix(['i', 'u', 'f', 'h']).filter(|v| !v.starts_with("0x")).unwrap_or(value);
        return match number.parse::<f64>() {
            Ok(_) => Ok(number.to_string()),
            Err(_) => Err(format!("const {name} = {value}: not a number")),
        };
    }
    Err(format!("neither #define {name} nor const {name} found"))
}

#[cfg(test)]
mod tests {
    use super::{resolve_blocks, shader_define, sniffs_as_html};

    /// A uniform's new name may be another one's old name: each is renamed once.
    #[test]
    fn handlers_name_variables() {
        assert_eq!(super::handler_names("<a onclick=\"c.a=a;go(b.d)\">"), ["a", "b", "c", "go"]);
        assert_eq!(super::handler_names("<a onclick=c.a=1><b title='onclick'>"), ["c"]);
    }

    #[test]
    fn uniforms_are_renamed_at_once() {
        let to = |names: &[(&str, &str)]| names.iter().map(|&(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(super::rename_uniforms("f(`e`,g(`r`),`x`,`e`)", &to(&[("e", "r"), ("r", "a")])), "f(`r`,g(`a`),`x`,`r`)");
        // members of blocks, structs and arrays
        let names = to(&[("B", "a"), ("l", "B"), (".pos", "l"), (".b", "c")]);
        assert_eq!(
            super::rename_uniforms("`B``B[0]``B.pos``l[1].pos[2].b.x``pos``B.``B[i]``B[]``B b``B.width`", &names),
            "`a``a[0]``a.l``B[1].l[2].c.x``pos``B.``B[i]``B[]``B b``B.width`"
        );
        assert_eq!(super::rename_uniforms("`B.pos`", &to(&[("B", "B"), (".pos", ".pos")])), "`B.pos`");
        assert_eq!(super::rename_uniforms("`r``e``$e$r`[i]", &to(&[("e", "r"), ("r", "e"), ("$e", "r"), ("$r", "e")])), "`e``r``re`[i]");
    }

    /// The minifier keeps the parts apart with every option set, and gives a variable one name in all of them.
    #[test]
    fn parts_through_the_minifier() {
        let parts = [
            "var count = f(); const N = 2; let next = f(count)",
            "for (;next--;);",
            "g(next, N); let last = 1, other = f()",
            "h(last, other); function t() { return count }; x.y = t",
        ];
        let js = super::join_parts(&parts.map(String::from));
        for variant in 0..crate::js::VARIANTS.len() {
            let (marked, ids) = crate::annotations::to_debugger(&js).unwrap();
            let min = crate::js::minify(&marked, "", &[], variant).unwrap().0;
            let min = super::split_parts(&crate::annotations::from_debugger(&min, &ids).unwrap());
            assert_eq!(min.len(), 4, "{min:?}");
            min.iter().for_each(|p| crate::js::check_parses(p).unwrap());
            // the loop's empty body stays
            assert!(min[1].starts_with("for(;") && min[1].ends_with(");"), "{min:?}");
            let next = min[1].trim_start_matches("for(;").trim_end_matches("--;);");
            assert!(min[2].contains(&format!("({next},2)")) && min[0].contains(&format!("{next}=f(")), "{min:?}");
            assert!(!min[0].ends_with(';') && !min[2].ends_with(';'), "{min:?}");
        }
    }

    #[test]
    fn debug_and_drop_blocks() {
        let src = "a();\n  /*@DEBUG*/\n  b();\n  /*@DROP*/\n  c();\n  /*@END_DROP*/\n  /*@END_DEBUG*/\nd(/*@DROP*/e/*@END_DROP*/);";
        assert_eq!(resolve_blocks(src, false, "t").unwrap(), "a();\nd();");
        assert_eq!(resolve_blocks(src, true, "t").unwrap(), "a();\n  b();\nd();");
        // other annotations and comments stay
        assert_eq!(resolve_blocks("x/*@KEEP*/;/*@__PURE__*/f()", false, "t").unwrap(), "x/*@KEEP*/;/*@__PURE__*/f()");
        for (bad, err) in [
            ("/*@DEBUG*/a();", "not closed"),
            ("a();/*@END_DROP*/", "without its opening"),
            ("/*@DEBUG*/a();/*@END_DROP*/", "closes the open block"),
        ] {
            assert!(resolve_blocks(bad, false, "t").unwrap_err().contains(err), "{bad}");
        }
    }

    #[test]
    fn shader_defines() {
        let glsl = "#define N 7\nconst float L = 349.5;\nconst int K=3;float CONSTANT_X = 1.;\n";
        let wgsl = "const W = 1920;\nconst H: f32 = 1e3f;\noverride Q = 2.;const U = 2u;\nconst NAMED = vec2f(1, 2);";
        for (text, name, want) in
            [(glsl, "N", "7"), (glsl, "L", "349.5"), (glsl, "K", "3"), (wgsl, "W", "1920"), (wgsl, "H", "1e3"), (wgsl, "U", "2")]
        {
            assert_eq!(shader_define(text, name).as_deref(), Ok(want), "{name}");
        }
        assert_eq!(shader_define(glsl, "X").unwrap_err(), "neither #define X nor const X found");
        assert_eq!(shader_define(wgsl, "Q").unwrap_err(), "neither #define Q nor const Q found");
        assert_eq!(shader_define(wgsl, "NAMED").unwrap_err(), "const NAMED = vec2f(1, 2): not a number");
    }

    #[test]
    fn sniffing() {
        for ok in ["<html><canvas>", "<HTML>", "\n <p><canvas id=s>", "<b>x", "<script>a</script>", "<!DOCTYPE html>", "<body onload=f()>"]
        {
            assert!(sniffs_as_html(ok), "{ok}");
        }
        for bad in ["<canvas id=F>", "Click<canvas>", "<html", "<htmlx>", "<bx>", "<html\n>", ""] {
            assert!(!sniffs_as_html(bad), "{bad}");
        }
    }
}
