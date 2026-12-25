//! Lexers for the report: the exact page bytes cut into tokens that cover every byte, each tagged
//! with its kind (for the syntax colours) and its region (which language it is in).
//!
//! These are display lexers, not parsers: they never fail, and an odd input only colours oddly.
//! The page is cut into regions first: the markup, the script and style elements in it, and the
//! shader code the build puts inside the script's template literals (given by the caller, since
//! only the build knows where it went). A region nested in another is lexed by its own lexer and
//! cuts the enclosing token (a template literal) in pieces around it.

use super::{Kind, Lang, Region, Token};

/// The tokens of `page` (contiguous, covering it whole) and its regions: region 0 is the markup,
/// then the script and style elements in page order, then `embedded` (start, end, lang, label),
/// each inside the region that holds its start.
pub fn lex_page(page: &str, embedded: &[(usize, usize, Lang, String)]) -> (Vec<Token>, Vec<Region>) {
    let mut regions = vec![Region { lang: Lang::Html, label: "page".into(), start: 0, end: page.len(), parent: None }];
    let mut tokens = Vec::new();
    // the markup, and the script and style elements' contents as regions
    let mut kids = Vec::new();
    lex_html(page, 0, page.len(), &mut tokens, &mut kids);
    for (s, e, lang) in kids {
        let label = if lang == Lang::Js { "script" } else { "style" };
        regions.push(Region { lang, label: label.into(), start: s, end: e, parent: Some(0) });
    }
    // each element's contents with its lexer; embedded regions in it lexed by theirs
    let elements = regions.len();
    for (s, e, lang, label) in embedded {
        let parent = (1..elements).find(|&r| regions[r].start <= *s && *e <= regions[r].end).unwrap_or(0);
        regions.push(Region { lang: *lang, label: label.clone(), start: *s, end: *e, parent: Some(parent) });
    }
    for r in 1..regions.len() {
        let Region { lang, start, end, .. } = regions[r];
        let holes: Vec<(usize, usize)> =
            (1..regions.len()).filter(|&k| regions[k].parent == Some(r)).map(|k| (regions[k].start, regions[k].end)).collect();
        let mut inner = Vec::new();
        match lang {
            Lang::Js => lex_js(page, start, end, &holes, &mut inner),
            Lang::Css => lex_c(page, start, end, CLang::Css, &mut inner),
            Lang::Glsl => lex_c(page, start, end, CLang::Glsl, &mut inner),
            Lang::Wgsl => lex_c(page, start, end, CLang::Wgsl, &mut inner),
            Lang::Html | Lang::Yaml => {}
        }
        for t in &mut inner {
            t.region = r as u16;
        }
        splice(&mut tokens, start, end, inner);
    }
    debug_assert!(covers(&tokens, page.len()));
    (tokens, regions)
}

/// Whether tokens cover 0..len in order with no gap or overlap.
pub fn covers(tokens: &[Token], len: usize) -> bool {
    let mut at = 0;
    for t in tokens {
        if t.start != at || t.end <= t.start {
            return false;
        }
        at = t.end;
    }
    at == len
}

/// Replace what `tokens` hold of start..end with `inner` (which covers start..end, except where a
/// nested region's tokens will go: those are spliced in after it). A token reaching across an
/// edge keeps its part outside.
fn splice(tokens: &mut Vec<Token>, start: usize, end: usize, inner: Vec<Token>) {
    if start == end {
        return;
    }
    let mut out = Vec::with_capacity(tokens.len() + inner.len());
    for t in tokens.drain(..) {
        if t.end <= start || t.start >= end {
            out.push(t);
            continue;
        }
        if t.start < start {
            out.push(Token { end: start, ..t });
        }
        if t.end > end {
            out.push(Token { start: end, ..t });
        }
    }
    out.extend(inner);
    out.sort_by_key(|t| t.start);
    *tokens = out;
}

fn tok(start: usize, end: usize, kind: Kind) -> Token {
    Token { start, end, kind, soft: super::SOFT_NONE, region: 0 }
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// Index after the UTF-8 character at i.
fn next_char(b: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    while j < b.len() && (b[j] & 0xc0) == 0x80 {
        j += 1;
    }
    j
}

// ---------------------------------------------------------------- HTML

/// Elements whose contents are raw text in another language.
fn raw_lang(tag: &str) -> Option<Lang> {
    match tag {
        "script" => Some(Lang::Js),
        "style" => Some(Lang::Css),
        _ => None,
    }
}

fn lex_html(page: &str, from: usize, to: usize, out: &mut Vec<Token>, kids: &mut Vec<(usize, usize, Lang)>) {
    let b = page.as_bytes();
    let mut i = from;
    while i < to {
        let c = b[i];
        if c.is_ascii_whitespace() {
            let s = i;
            while i < to && b[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(tok(s, i, Kind::Ws));
        } else if page[i..to].starts_with("<!--") {
            let e = page[i + 4..to].find("-->").map_or(to, |k| i + 4 + k + 3);
            out.push(tok(i, e, Kind::Comment));
            i = e;
        } else if c == b'<' && i + 1 < to && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'/' || b[i + 1] == b'!') {
            // the tag name with its '<' or '</'
            let s = i;
            i += if b[i + 1] == b'/' { 2 } else { 1 };
            while i < to && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'!') {
                i += 1;
            }
            let name = page[s..i].trim_start_matches(['<', '/']).to_ascii_lowercase();
            let closing = b[s + 1] == b'/';
            out.push(tok(s, i, Kind::Tag));
            // attributes up to '>'
            while i < to && b[i] != b'>' {
                let s = i;
                if b[i].is_ascii_whitespace() {
                    while i < to && b[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    out.push(tok(s, i, Kind::Ws));
                } else if b[i] == b'=' {
                    i += 1;
                    out.push(tok(s, i, Kind::Punct));
                    // the value: quoted or up to whitespace or '>'
                    if i < to && (b[i] == b'"' || b[i] == b'\'') {
                        let q = b[i];
                        let s = i;
                        i += 1;
                        while i < to && b[i] != q {
                            i += 1;
                        }
                        i = (i + 1).min(to);
                        out.push(tok(s, i, Kind::Str));
                    } else {
                        let s = i;
                        while i < to && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                            i += 1;
                        }
                        if i > s {
                            out.push(tok(s, i, Kind::Str));
                        }
                    }
                } else if b[i] == b'/' {
                    i += 1;
                    out.push(tok(s, i, Kind::Tag));
                } else {
                    while i < to && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'>' && b[i] != b'/' {
                        i = next_char(b, i);
                    }
                    out.push(tok(s, i.min(to), Kind::Attr));
                }
            }
            if i < to {
                out.push(tok(i, i + 1, Kind::Tag));
                i += 1;
            }
            // a script or style element: its contents up to the closing tag are a region
            if let (false, Some(lang)) = (closing, raw_lang(&name)) {
                let close = format!("</{name}");
                let e = find_ci(&page[i..to], &close).map_or(to, |k| i + k);
                if e > i {
                    out.push(tok(i, e, Kind::Text));
                    kids.push((i, e, lang));
                }
                i = e;
            }
        } else {
            let s = i;
            while i < to && b[i] != b'<' && !b[i].is_ascii_whitespace() {
                i = next_char(b, i);
            }
            if i == s {
                i = next_char(b, i); // a lone '<'
            }
            out.push(tok(s, i.min(to), Kind::Text));
            i = i.min(to);
        }
    }
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    (0..h.len().saturating_sub(n.len() - 1)).find(|&k| h[k..k + n.len()].eq_ignore_ascii_case(n))
}

// ---------------------------------------------------------------- JavaScript

const JS_KEYWORDS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "export",
    "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "let", "new", "null", "of", "return", "static",
    "super", "switch", "this", "throw", "true", "try", "typeof", "undefined", "var", "void", "while", "with", "yield",
];

const JS_BUILTINS: &[&str] = &[
    "Math", "Array", "Float32Array", "Uint8Array", "Uint32Array", "Int32Array", "Float64Array", "Int16Array", "Uint16Array", "Int8Array",
    "Uint8ClampedArray", "ArrayBuffer", "DataView", "Object", "String", "Number", "Date", "JSON", "Promise", "AudioContext", "Audio",
    "Blob", "URL", "Image", "Map", "Set", "window", "document", "navigator", "performance", "console", "requestAnimationFrame",
    "setTimeout", "setInterval", "onclick", "onkeydown", "onload", "GPUBufferUsage", "GPUTextureUsage", "GPUShaderStage", "GPUMapMode",
    "GPUColorWrite",
];

/// Punctuators, longest first.
const JS_PUNCT: &[&str] = &[
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.",
    "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<", ">>",
];

/// Whether a '/' after this token starts a regular expression (not a division).
fn regex_allowed(prev: Option<(&str, Kind)>) -> bool {
    match prev {
        None => true,
        Some((t, Kind::Punct)) => !matches!(t, ")" | "]" | "}"),
        Some((t, Kind::Keyword)) => !matches!(t, "this" | "null" | "true" | "false" | "undefined" | "super"),
        Some(_) => false,
    }
}

/// The script from..to; holes: nested regions (in template literals), left for their lexers.
fn lex_js(page: &str, from: usize, to: usize, holes: &[(usize, usize)], out: &mut Vec<Token>) {
    let b = page.as_bytes();
    let mut i = from;
    // per open template literal: the brace depth of its ${ } expression
    let mut templates: Vec<usize> = Vec::new();
    let mut braces = 0usize;
    let mut prev: Option<(usize, usize, Kind)> = None;
    let push = |out: &mut Vec<Token>, prev: &mut Option<(usize, usize, Kind)>, t: Token| {
        if t.kind != Kind::Ws && t.kind != Kind::Comment {
            *prev = Some((t.start, t.end, t.kind));
        }
        out.push(t);
    };
    // a template literal's text from s (its '`' or the '}' that ends a ${ }), i after that: up
    // to '${' or the closing '`', in pieces around the holes; true: it stopped at '${'
    let template = |mut s: usize, i: &mut usize, out: &mut Vec<Token>| -> bool {
        while *i < to {
            if let Some(&(_, he)) = holes.iter().find(|h| h.0 == *i && h.1 > h.0) {
                if *i > s {
                    out.push(tok(s, *i, Kind::Str));
                }
                *i = he;
                s = he;
                continue;
            }
            match b[*i] {
                b'\\' => *i = (*i + 2).min(to),
                b'`' => {
                    *i += 1;
                    out.push(tok(s, *i, Kind::Str));
                    return false;
                }
                b'$' if *i + 1 < to && b[*i + 1] == b'{' => {
                    *i += 2;
                    out.push(tok(s, *i, Kind::Str));
                    return true;
                }
                _ => *i += 1,
            }
        }
        if *i > s {
            out.push(tok(s, *i, Kind::Str));
        }
        false
    };
    while i < to {
        let c = b[i];
        let s = i;
        if c.is_ascii_whitespace() {
            while i < to && b[i].is_ascii_whitespace() {
                i += 1;
            }
            push(out, &mut prev, tok(s, i, Kind::Ws));
        } else if page[i..to].starts_with("//") {
            while i < to && b[i] != b'\n' {
                i += 1;
            }
            push(out, &mut prev, tok(s, i, Kind::Comment));
        } else if page[i..to].starts_with("/*") {
            i = page[i + 2..to].find("*/").map_or(to, |k| i + 2 + k + 2);
            push(out, &mut prev, tok(s, i, Kind::Comment));
        } else if c == b'`' {
            i += 1;
            if template(s, &mut i, out) {
                templates.push(braces);
            }
            prev = Some((s, i, Kind::Str));
        } else if c == b'}' && templates.last() == Some(&braces) {
            templates.pop();
            i += 1;
            if template(s, &mut i, out) {
                templates.push(braces);
            }
            prev = Some((s, i, Kind::Str));
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < to && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(to);
            push(out, &mut prev, tok(s, i, Kind::Str));
        } else if c.is_ascii_digit() || (c == b'.' && i + 1 < to && b[i + 1].is_ascii_digit()) {
            i = number_end(b, i, to, true);
            push(out, &mut prev, tok(s, i, Kind::Num));
        } else if is_word(c) {
            while i < to && is_word(b[i]) {
                i = next_char(b, i);
            }
            i = i.min(to);
            let w = &page[s..i];
            let after_dot = prev.is_some_and(|(ps, pe, _)| &page[ps..pe] == "." || &page[ps..pe] == "?.");
            let kind = if after_dot {
                Kind::Ident
            } else if JS_KEYWORDS.contains(&w) {
                Kind::Keyword
            } else if JS_BUILTINS.contains(&w) {
                Kind::Builtin
            } else {
                Kind::Ident
            };
            push(out, &mut prev, tok(s, i, kind));
        } else if c == b'/' && regex_allowed(prev.map(|(ps, pe, k)| (&page[ps..pe], k))) {
            // a regular expression literal (with its flags)
            i += 1;
            let mut class = false;
            while i < to && b[i] != b'\n' {
                match b[i] {
                    b'\\' => i += 1,
                    b'[' => class = true,
                    b']' => class = false,
                    b'/' if !class => break,
                    _ => {}
                }
                i += 1;
            }
            i = (i + 1).min(to);
            while i < to && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            push(out, &mut prev, tok(s, i, Kind::Str));
        } else {
            let p = JS_PUNCT.iter().find(|p| page[i..to].starts_with(**p)).map_or(next_char(b, i) - i, |p| p.len());
            i += p;
            match c {
                b'{' => braces += 1,
                b'}' => braces = braces.saturating_sub(1),
                _ => {}
            }
            push(out, &mut prev, tok(s, i.min(to), Kind::Punct));
            i = i.min(to);
        }
    }
}

/// The end of a number literal at i (decimal with fraction and exponent, hex / binary / octal,
/// suffixes such as `u`, `f`, `i` or JavaScript's `n`, and `_` separators).
fn number_end(b: &[u8], mut i: usize, to: usize, js: bool) -> usize {
    if b[i] == b'0' && i + 1 < to && matches!(b[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O') && (b[i + 1] | 0x20 == b'x' || js) {
        i += 2;
        while i < to && (b[i].is_ascii_hexdigit() || b[i] == b'_') {
            i += 1;
        }
    } else {
        while i < to && (b[i].is_ascii_digit() || b[i] == b'_') {
            i += 1;
        }
        if i < to && b[i] == b'.' {
            i += 1;
            while i < to && (b[i].is_ascii_digit() || b[i] == b'_') {
                i += 1;
            }
        }
        if i < to && (b[i] | 0x20) == b'e' {
            let mut j = i + 1;
            if j < to && (b[j] == b'+' || b[j] == b'-') {
                j += 1;
            }
            if j < to && b[j].is_ascii_digit() {
                i = j;
                while i < to && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
        }
    }
    while i < to && b[i].is_ascii_alphabetic() {
        i += 1; // suffix
    }
    i
}

// ---------------------------------------------------------------- GLSL, WGSL, CSS

#[derive(Clone, Copy, PartialEq, Eq)]
enum CLang {
    Glsl,
    Wgsl,
    Css,
}

const GLSL_KEYWORDS: &[&str] = &[
    "attribute", "break", "case", "centroid", "const", "continue", "default", "discard", "do", "else", "false", "flat", "for", "highp",
    "if", "in", "inout", "invariant", "layout", "location", "lowp", "mediump", "out", "precision", "return", "smooth", "struct", "switch",
    "true", "uniform", "varying", "while",
];

const GLSL_TYPES: &[&str] = &[
    "void", "bool", "int", "uint", "float", "vec2", "vec3", "vec4", "bvec2", "bvec3", "bvec4", "ivec2", "ivec3", "ivec4", "uvec2", "uvec3",
    "uvec4", "mat2", "mat3", "mat4", "mat2x2", "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4", "sampler2D",
    "sampler3D", "samplerCube", "sampler2DArray", "sampler2DShadow", "isampler2D", "usampler2D", "isampler3D", "usampler3D",
];

const SHADER_BUILTINS: &[&str] = &[
    // GLSL and WGSL functions
    "radians", "degrees", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "pow",
    "exp", "log", "exp2", "log2", "sqrt", "inversesqrt", "inverseSqrt", "abs", "sign", "floor", "ceil", "fract", "mod", "min", "max",
    "clamp", "mix", "step", "smoothstep", "length", "distance", "dot", "cross", "normalize", "reflect", "refract", "faceforward",
    "faceForward", "trunc", "round", "roundEven", "isnan", "isinf", "matrixCompMult", "transpose", "inverse", "determinant",
    "outerProduct", "lessThan", "lessThanEqual", "greaterThan", "greaterThanEqual", "equal", "notEqual", "any", "all", "not", "texture2D",
    "texture2DLod", "textureCube", "texture", "textureLod", "texelFetch", "textureSize", "dFdx", "dFdy", "fwidth", "dpdx", "dpdy",
    "floatBitsToInt", "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat", "select", "saturate", "fma", "arrayLength", "textureLoad",
    "textureStore", "textureSample", "textureSampleLevel", "textureDimensions", "workgroupBarrier", "storageBarrier", "textureBarrier",
    "atomicAdd", "atomicSub", "atomicMax", "atomicMin", "atomicLoad", "atomicStore", "atomicExchange", "atomicOr", "atomicAnd",
    "atomicXor", "bitcast", "pack4x8unorm", "unpack4x8unorm", "countOneBits", "reverseBits", "extractBits", "insertBits",
    "firstLeadingBit", "firstTrailingBit", "quantizeToF16", "modf", "frexp", "ldexp", // GLSL variables
    "gl_FragColor", "gl_FragCoord", "gl_FragData", "gl_Position", "gl_PointCoord", "gl_FrontFacing", "gl_FragDepth",
];

const WGSL_KEYWORDS: &[&str] = &[
    "alias", "break", "case", "const", "const_assert", "continue", "continuing", "default", "diagnostic", "discard", "else", "enable",
    "false", "fn", "for", "if", "let", "loop", "override", "requires", "return", "struct", "switch", "true", "var", "while", "function",
    "private", "workgroup", "uniform", "storage", "read", "write", "read_write",
];

fn is_wgsl_type(w: &str) -> bool {
    const BASE: &[&str] = &[
        "bool", "f32", "f16", "i32", "u32", "array", "atomic", "ptr", "sampler", "sampler_comparison", "vec2", "vec3", "vec4", "mat2x2",
        "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4",
    ];
    if BASE.contains(&w) || w.starts_with("texture_") {
        return true;
    }
    // vec3f, mat4x4h, ...
    let (head, last) = w.split_at(w.len().saturating_sub(1));
    matches!(last, "f" | "i" | "u" | "h") && BASE[10..].contains(&head)
}

const C_PUNCT: &[&str] =
    &["<<=", ">>=", "->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "^^", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^="];

fn lex_c(page: &str, from: usize, to: usize, lang: CLang, out: &mut Vec<Token>) {
    let b = page.as_bytes();
    let mut i = from;
    let mut prev_kind = Kind::Ws;
    while i < to {
        let c = b[i];
        let s = i;
        let kind = if c.is_ascii_whitespace() {
            while i < to && b[i].is_ascii_whitespace() {
                i += 1;
            }
            Kind::Ws
        } else if page[i..to].starts_with("//") {
            while i < to && b[i] != b'\n' {
                i += 1;
            }
            Kind::Comment
        } else if page[i..to].starts_with("/*") {
            i = page[i + 2..to].find("*/").map_or(to, |k| i + 2 + k + 2);
            Kind::Comment
        } else if c == b'#' && lang == CLang::Glsl {
            while i < to && b[i] != b'\n' {
                i += 1;
            }
            Kind::Directive
        } else if c == b'@' && lang == CLang::Wgsl {
            i += 1;
            while i < to && is_word(b[i]) {
                i += 1;
            }
            Kind::Directive
        } else if (c == b'"' || c == b'\'') && lang == CLang::Css {
            i += 1;
            while i < to && b[i] != c {
                i += 1;
            }
            i = (i + 1).min(to);
            Kind::Str
        } else if c.is_ascii_digit() || (c == b'.' && i + 1 < to && b[i + 1].is_ascii_digit()) {
            i = number_end(b, i, to, false);
            if lang == CLang::Css {
                while i < to && (b[i].is_ascii_alphabetic() || b[i] == b'%') {
                    i += 1;
                }
            }
            Kind::Num
        } else if c == b'#' && lang == CLang::Css {
            i += 1;
            while i < to && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'_') {
                i += 1;
            }
            Kind::Num
        } else if is_word(c) || (lang == CLang::Css && c == b'-' && i + 1 < to && is_word(b[i + 1])) {
            i += 1;
            while i < to && (is_word(b[i]) || (lang == CLang::Css && b[i] == b'-')) {
                i = next_char(b, i);
            }
            i = i.min(to);
            let w = &page[s..i];
            let member = prev_kind == Kind::Punct && b[s - 1] == b'.';
            match lang {
                _ if member => Kind::Ident,
                CLang::Glsl if GLSL_KEYWORDS.contains(&w) => Kind::Keyword,
                CLang::Glsl if GLSL_TYPES.contains(&w) => Kind::Type,
                CLang::Wgsl if WGSL_KEYWORDS.contains(&w) => Kind::Keyword,
                CLang::Wgsl if is_wgsl_type(w) => Kind::Type,
                CLang::Glsl | CLang::Wgsl if SHADER_BUILTINS.contains(&w) => Kind::Builtin,
                CLang::Css if prev_kind == Kind::Punct && b[s - 1] == b':' => Kind::Str,
                CLang::Css if page[i..to].trim_start().starts_with(':') => Kind::Attr,
                _ => Kind::Ident,
            }
        } else {
            let p = C_PUNCT.iter().find(|p| lang != CLang::Css && page[i..to].starts_with(**p)).map_or(next_char(b, i) - i, |p| p.len());
            i = (i + p).min(to);
            Kind::Punct
        };
        if kind != Kind::Ws && kind != Kind::Comment {
            prev_kind = kind;
        }
        out.push(tok(s, i, kind));
    }
}

/// The tokens of a standalone text in one language (no regions), for aligning a readable print
/// with the page.
pub fn lex_text(text: &str, lang: Lang) -> Vec<Token> {
    let mut out = Vec::new();
    match lang {
        Lang::Js => lex_js(text, 0, text.len(), &[], &mut out),
        Lang::Glsl => lex_c(text, 0, text.len(), CLang::Glsl, &mut out),
        Lang::Wgsl => lex_c(text, 0, text.len(), CLang::Wgsl, &mut out),
        Lang::Css => lex_c(text, 0, text.len(), CLang::Css, &mut out),
        Lang::Html => lex_html(text, 0, text.len(), &mut out, &mut Vec::new()),
        Lang::Yaml => lex_yaml(text, &mut out),
    }
    out
}

/// YAML for the project files: comments, keys, quoted and plain scalars, the flow punctuation.
fn lex_yaml(text: &str, out: &mut Vec<Token>) {
    let b = text.as_bytes();
    let delim = |c: u8| matches!(c, b',' | b'{' | b'}' | b'[' | b']');
    let mut i = 0;
    while i < b.len() {
        let (s, c) = (i, b[i]);
        let kind = if c.is_ascii_whitespace() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            Kind::Ws
        } else if c == b'#' && (s == 0 || b[s - 1].is_ascii_whitespace()) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            Kind::Comment
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' && c == b'"' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            Kind::Str
        } else if delim(c)
            || matches!(c, b':' | b'-' | b'|' | b'>' | b'&' | b'*' | b'!')
                && b.get(i + 1).is_none_or(|n| n.is_ascii_whitespace() || delim(*n))
        {
            i += 1;
            Kind::Punct
        } else {
            while i < b.len()
                && !b[i].is_ascii_whitespace()
                && !delim(b[i])
                && !(b[i] == b':' && b.get(i + 1).is_none_or(|n| n.is_ascii_whitespace() || delim(*n)))
            {
                i += 1;
            }
            let word = &text[s..i];
            if b.get(i) == Some(&b':') {
                Kind::Attr
            } else if matches!(word, "true" | "false" | "null" | "yes" | "no" | "~") {
                Kind::Keyword
            } else if word.parse::<f64>().is_ok() || word.starts_with(|c: char| c.is_ascii_digit()) {
                Kind::Num
            } else {
                Kind::Ident
            }
        };
        out.push(tok(s, i.max(s + 1).min(b.len()), kind));
        i = i.max(s + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, toks: &[Token]) -> Vec<(String, Kind)> {
        toks.iter().filter(|t| t.kind != Kind::Ws).map(|t| (text[t.start..t.end].to_string(), t.kind)).collect()
    }

    #[test]
    fn page_regions_cover_everything() {
        let page =
            "<html>\n<canvas id=c><style>a{b:#fff}</style><script>g=`precision highp float;void main(){}`;x=a/2/b;r=/a\\/b/g</script>";
        let s = page.find("precision").unwrap();
        let e = page.find("}`").unwrap() + 1;
        let (toks, regions) = lex_page(page, &[(s, e, Lang::Glsl, "scene".into())]);
        assert!(covers(&toks, page.len()));
        assert_eq!(regions.len(), 4);
        assert_eq!(regions[3].parent, Some(2));
        let k = kinds(page, &toks);
        assert!(k.contains(&("precision".into(), Kind::Keyword)));
        assert!(k.contains(&("float".into(), Kind::Type)));
        assert!(k.contains(&("`".into(), Kind::Str)), "the template literal is cut around the shader: {k:?}");
        assert!(k.contains(&("/a\\/b/g".into(), Kind::Str)), "regex literal: {k:?}");
        assert!(k.contains(&("#fff".into(), Kind::Num)));
        let glsl: Vec<_> = toks.iter().filter(|t| t.region == 3).collect();
        assert_eq!(glsl.first().unwrap().start, s);
        assert_eq!(glsl.last().unwrap().end, e);
    }

    #[test]
    fn snapshot_pages_are_covered() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let page = std::fs::read_to_string(&path).unwrap();
            let (toks, _) = lex_page(&page, &[]);
            let mut at = 0;
            for t in &toks {
                assert!(
                    t.start == at && t.end > t.start,
                    "{}: a gap or overlap at byte {at}: {:?}",
                    path.display(),
                    &page[at.saturating_sub(40)..(at + 40).min(page.len())]
                );
                at = t.end;
            }
            assert_eq!(at, page.len(), "{}", path.display());
        }
    }

    #[test]
    fn yaml() {
        let y = "# c\ntokens: {P_W: W/2, P_T: {text: 'a b'}}\nlist: [1, .5]\nok: true # end\n";
        let t = lex_text(y, Lang::Yaml);
        assert!(covers(&t, y.len()));
        let k = kinds(y, &t);
        for want in [
            ("# c", Kind::Comment),
            ("tokens", Kind::Attr),
            ("P_W", Kind::Attr),
            ("W/2", Kind::Ident),
            ("'a b'", Kind::Str),
            (".5", Kind::Num),
            ("true", Kind::Keyword),
            ("# end", Kind::Comment),
        ] {
            assert!(k.contains(&(want.0.into(), want.1)), "{want:?}: {k:?}");
        }
    }

    #[test]
    fn numbers_and_templates() {
        let js = "a=1e-4+.5+0x1F+2.;b=`x${c+`y${d}`}z`;e={f:1}";
        let t = lex_text(js, Lang::Js);
        assert!(covers(&t, js.len()));
        let k = kinds(js, &t);
        for n in ["1e-4", ".5", "0x1F", "2."] {
            assert!(k.contains(&(n.into(), Kind::Num)), "{n}: {k:?}");
        }
        assert!(k.contains(&("`x${".into(), Kind::Str)));
        assert!(k.contains(&("}z`".into(), Kind::Str)));
        assert!(k.contains(&("e".into(), Kind::Ident)));
        let w = "@compute @workgroup_size(8)fn main(@builtin(global_invocation_id)i:vec3u){var a:array<f32,4>;a[0]=1u;}";
        let k = kinds(w, &lex_text(w, Lang::Wgsl));
        assert!(k.contains(&("@compute".into(), Kind::Directive)));
        assert!(k.contains(&("vec3u".into(), Kind::Type)));
        assert!(k.contains(&("1u".into(), Kind::Num)));
        assert!(k.contains(&("fn".into(), Kind::Keyword)));
    }
}
