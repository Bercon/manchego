//! The GLSL preprocessor, tokenizer and parser (GLSL ES 1.00 expressions in full: assignments,
//! ++ / -- and the comma operator inside expressions too; the declarations and statements the
//! intros use, anything else is an error). Errors are strings.
//!
//! GLSL ES 3.00 (WebGL 2) is parsed by the same code: its builtins, types and keywords are in the
//! lists below too (a superset: none is short enough to change the generated names), and module
//! `in` / `out` variables, `layout(location=N)` included, are declarations of their own kind.
//! The `#version` line is dropped; the page writes it (api.rs).

use crate::glsl::ast::{Literal, Module, Node, Id};
use crate::glsl::dec::Dec;
use std::collections::{HashMap, HashSet};

pub type Result<T> = std::result::Result<T, String>;

pub const BUILTIN_TYPES: &[&str] = &[
    "void", "bool", "int", "float", "vec2", "vec3", "vec4", "bvec2", "bvec3", "bvec4", "ivec2", "ivec3", "ivec4", "mat2",
    "mat3", "mat4", "sampler2D", "samplerCube",
    // GLSL ES 3.00
    "uint", "uvec2", "uvec3", "uvec4", "mat2x2", "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4", "mat4x2", "mat4x3",
    "mat4x4", "sampler3D", "samplerCubeShadow", "sampler2DShadow", "sampler2DArray", "sampler2DArrayShadow",
    "isampler2D", "isampler3D", "isamplerCube", "isampler2DArray", "usampler2D", "usampler3D", "usamplerCube",
    "usampler2DArray",
];
pub const BUILTIN_FUNCTIONS: &[&str] = &[
    "radians", "degrees", "sin", "cos", "tan", "asin", "acos", "atan", "pow", "exp", "log", "exp2", "log2", "sqrt",
    "inversesqrt", "abs", "sign", "floor", "ceil", "fract", "mod", "min", "max", "clamp", "mix", "step", "smoothstep",
    "length", "distance", "dot", "cross", "normalize", "faceforward", "reflect", "refract", "matrixCompMult", "lessThan",
    "lessThanEqual", "greaterThan", "greaterThanEqual", "equal", "notEqual", "any", "all", "not", "texture2D",
    "texture2DProj", "texture2DLod", "texture2DProjLod", "textureCube", "textureCubeLod", "dFdx", "dFdy", "fwidth",
    // GLSL ES 3.00
    "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "trunc", "round", "roundEven", "modf", "isnan", "isinf",
    "floatBitsToInt", "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat", "packSnorm2x16", "unpackSnorm2x16",
    "packUnorm2x16", "unpackUnorm2x16", "packHalf2x16", "unpackHalf2x16", "outerProduct", "transpose", "determinant",
    "inverse", "texture", "textureProj", "textureLod", "textureOffset", "textureProjOffset", "textureLodOffset",
    "textureProjLod", "textureProjLodOffset", "texelFetch", "texelFetchOffset", "textureGrad", "textureGradOffset",
    "textureProjGrad", "textureProjGradOffset", "textureSize",
];
pub const BUILTIN_VARIABLES: &[&str] = &[
    "gl_FragCoord", "gl_FragColor", "gl_FragData", "gl_FrontFacing", "gl_PointCoord", "gl_Position", "gl_PointSize", "true",
    "false", "gl_FragDepth", "gl_VertexID", "gl_InstanceID", "gl_DepthRange",
    // the implementation's limits (ints)
    "gl_MaxVertexAttribs", "gl_MaxVertexUniformVectors", "gl_MaxVaryingVectors", "gl_MaxVertexOutputVectors",
    "gl_MaxFragmentInputVectors", "gl_MaxVertexTextureImageUnits", "gl_MaxCombinedTextureImageUnits",
    "gl_MaxTextureImageUnits", "gl_MaxFragmentUniformVectors", "gl_MaxDrawBuffers", "gl_MinProgramTexelOffset",
    "gl_MaxProgramTexelOffset",
];
pub const KEYWORDS: &[&str] = &[
    "attribute", "const", "uniform", "varying", "break", "continue", "do", "for", "while", "if", "else", "in", "out",
    "inout", "float", "int", "void", "bool", "true", "false", "lowp", "mediump", "highp", "precision", "invariant",
    "discard", "return", "mat2", "mat3", "mat4", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "bvec2", "bvec3",
    "bvec4", "sampler2D", "samplerCube", "struct", "asm", "class", "union", "enum", "typedef", "template", "this",
    "packed", "goto", "switch", "default", "inline", "noinline", "volatile", "public", "static", "extern", "external",
    "interface", "flat", "long", "short", "double", "half", "fixed", "unsigned", "superp", "input", "output", "hvec2",
    "hvec3", "hvec4", "dvec2", "dvec3", "dvec4", "fvec2", "fvec3", "fvec4", "sampler1D", "sampler3D", "sampler1DShadow",
    "sampler2DShadow", "sampler2DRect", "sampler3DRect", "sampler2DRectShadow", "sizeof", "cast", "namespace", "using",
    // GLSL ES 3.00 (its reserved words for later versions are left out: they are longer than any generated
    // name, and a GLSL ES 1.00 shader may use them as names)
    "layout", "centroid", "smooth", "case", "uint", "uvec2", "uvec3", "uvec4", "mat2x2", "mat2x3", "mat2x4", "mat3x2",
    "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4", "samplerCubeShadow", "sampler2DArray", "sampler2DArrayShadow",
    "isampler2D", "isampler3D", "isamplerCube", "isampler2DArray", "usampler2D", "usampler3D", "usamplerCube",
    "usampler2DArray",
];
pub const PRECISIONS: &[&str] = &["lowp", "mediump", "highp"];
/// The kinds of a module `in` / `out` declaration (GLSL ES 3.00): plain, or with a location.
pub const IO_KINDS: &[&str] = &[
    "in", "out", "layout(location=0)out", "layout(location=1)out", "layout(location=2)out", "layout(location=3)out",
    "layout(location=4)out", "layout(location=5)out", "layout(location=6)out", "layout(location=7)out",
    "layout(location=0)in", "layout(location=1)in", "layout(location=2)in", "layout(location=3)in",
    "layout(location=4)in", "layout(location=5)in", "layout(location=6)in", "layout(location=7)in",
];

/// A module `out` variable (a fragment shader output, GLSL ES 3.00): written like gl_FragColor.
pub fn is_output(kind: &str) -> bool {
    kind.ends_with("out") && is_io(kind)
}

/// The `in` / `out` kinds with an interpolation qualifier (`flat in`, `layout(location=1)smooth out`),
/// made as the parser meets them.
static QUALIFIED_IO: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

/// A module `in` / `out` kind: one of IO_KINDS, or one with an interpolation qualifier.
pub fn is_io(kind: &str) -> bool {
    IO_KINDS.contains(&kind) || QUALIFIED_IO.lock().unwrap().contains(&kind)
}

fn qualified_io(kind: String) -> &'static str {
    let mut all = QUALIFIED_IO.lock().unwrap();
    if let Some(k) = all.iter().find(|k| **k == kind) {
        return k;
    }
    let k: &'static str = Box::leak(kind.into_boxed_str());
    all.push(k);
    k
}

const INTERPOLATION: &[&str] = &["flat", "smooth", "centroid"];

/// A variable the program may write: a module or local variable, or an output (VarDecl kinds).
pub fn is_writable(kind: &str) -> bool {
    kind.is_empty() || is_output(kind)
}
const PARAM_QUALS: &[&str] = &["in", "out", "inout"];
const DECL_QUALS: &[&str] = &["const", "uniform"];
pub const ASSIGN_OPS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", ">>=", "<<="];
/// Binary operators by precedence (higher binds tighter), all left associative.
pub const BINARY_LEVELS: &[(&str, u8)] = &[
    ("*", 14), ("/", 14), ("%", 14), ("+", 13), ("-", 13), ("<<", 12), (">>", 12), ("<", 11), (">", 11), ("<=", 11),
    (">=", 11), ("==", 10), ("!=", 10), ("&", 9), ("^", 8), ("|", 7), ("&&", 6), ("^^", 5), ("||", 4),
];
const LOWEST_BINARY: u8 = 4;
const HIGHEST_BINARY: u8 = 14;
/// The comma operator: lowest, left associative.
pub const COMMA: u8 = 1;
/// = += ... : right associative.
pub const ASSIGN: u8 = 2;
pub const TERNARY: u8 = 3;
/// Prefix operators (- + ! ~ ++ --).
pub const UNARY: u8 = 15;
/// Primary and postfix expressions (calls, [], ., i++).
pub const PRIMARY: u8 = 16;
/// Every operator / punctuation token, longest first (the tokenizer tries them in this order).
const OPS: &[&str] = &[
    "<<=", ">>=", "&&", "||", "^^", "==", "!=", "<=", ">=", "<<", ">>", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "-", "+", "*", "/", "%", "&", "|", "^", "~", "!", "<", ">", "=", "(", ")", "[", "]", "{", "}", ",",
    ";", ":", ".", "?",
];

pub fn binary_level(op: &str) -> Option<u8> {
    BINARY_LEVELS.iter().find(|(o, _)| *o == op).map(|(_, l)| *l)
}

/// The static copy of a known word (operator, qualifier, keyword) for the tree's &'static str fields.
pub fn intern(s: &str) -> &'static str {
    for list in [OPS, ASSIGN_OPS, PRECISIONS, PARAM_QUALS, DECL_QUALS, KEYWORDS, IO_KINDS] {
        if let Some(x) = list.iter().find(|x| **x == s) {
            return x;
        }
    }
    match s {
        "" => "",
        "const in" => "const in",
        "const out" => "const out",
        "const inout" => "const inout",
        _ if is_io(s) => qualified_io(s.to_string()),
        _ => panic!("intern: unknown word {s:?}"),
    }
}

pub fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}
pub fn is_builtin_type(s: &str) -> bool {
    BUILTIN_TYPES.contains(&s)
}

// ---------------------------------------------------------------------------------------------
// Preprocessor

fn line_count(s: &str) -> usize {
    s.bytes().filter(|&c| c == b'\n').count()
}

/// // comments dropped, block comments become their newlines (or a
/// space); keep_alternatives: /*| */ comments stay, on one line.
pub fn strip_comments(source: &str, keep_alternatives: bool) -> String {
    let b = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut copied = 0;
    while i + 1 < b.len() {
        if b[i] == b'/' && b[i + 1] == b'/' {
            out.push_str(&source[copied..i]);
            let end = source[i..].find('\n').map_or(b.len(), |k| i + k);
            i = end;
            copied = i;
        } else if b[i] == b'/' && b[i + 1] == b'*' {
            let Some(k) = source[i + 2..].find("*/") else {
                // no closing */: the text stays
                i += 1;
                continue;
            };
            out.push_str(&source[copied..i]);
            let end = i + 2 + k + 2;
            let comment = &source[i..end];
            if keep_alternatives && comment.starts_with("/*|") {
                out.push_str(&comment.split('\n').collect::<Vec<_>>().join(" "));
            } else {
                let n = line_count(comment);
                if n > 0 {
                    out.push_str(&"\n".repeat(n));
                } else {
                    out.push(' ');
                }
            }
            i = end;
            copied = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&source[copied..]);
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The preprocessor: comments dropped (except alternative expressions), object-like #defines
/// expanded recursively (also inside the alternatives). Other directives are errors.
/// A macro: its parameters (None for an object-like one) and its body.
type Macro = (Option<Vec<String>>, String);

/// The GLSL ES preprocessor: `#define` (object- and function-like), `#undef`, `#if` / `#ifdef` /
/// `#ifndef` / `#elif` / `#else` / `#endif` (with `defined`), `\` line continuations. `#version`
/// is dropped (the page writes it, api.rs), and so are `#pragma` and `#line`. GL_ES and
/// GL_FRAGMENT_PRECISION_HIGH are defined. Each line keeps its
/// place, so error messages give the source's line numbers.
pub fn preprocess(source: &str) -> Result<String> {
    let source = strip_comments(source, true);
    // \ continuations: the joined line, then empty lines for the ones joined
    let mut lines: Vec<String> = Vec::new();
    let mut pending: Option<(String, usize)> = None;
    for line in source.split('\n') {
        let (mut text, joined) = pending.take().unwrap_or_default();
        text.push_str(line.strip_suffix('\r').unwrap_or(line));
        if let Some(t) = text.strip_suffix('\\') {
            pending = Some((t.to_string(), joined + 1));
            continue;
        }
        lines.push(text);
        lines.extend(std::iter::repeat_n(String::new(), joined));
    }
    if let Some((text, joined)) = pending {
        lines.push(text);
        lines.extend(std::iter::repeat_n(String::new(), joined.saturating_sub(1)));
    }
    // the predefined macros (__VERSION__ when the source has a #version line)
    let mut macros: HashMap<String, Macro> =
        [("GL_ES", "1"), ("GL_FRAGMENT_PRECISION_HIGH", "1")].iter().map(|(k, v)| (k.to_string(), (None, v.to_string()))).collect();
    // per #if: (the enclosing lines are kept, a branch was taken, this branch is kept)
    let mut conds: Vec<(bool, bool, bool)> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let err = |msg: &str| Err(format!("GLSL line {}: {msg}", n + 1));
        let active = conds.last().is_none_or(|c| c.2);
        let s = line.trim();
        let Some(rest) = s.strip_prefix('#') else {
            out.push(if active { expand(line, &macros)? } else { String::new() });
            continue;
        };
        out.push(String::new());
        let rest = rest.trim_start();
        let word_len = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
        let (directive, args) = (&rest[..word_len], rest[word_len..].trim());
        match directive {
            "if" | "ifdef" | "ifndef" => {
                let keep = active
                    && match directive {
                        "if" => eval_condition(args, &macros).map_err(|e| format!("GLSL line {}: {e}", n + 1))?,
                        "ifdef" => macros.contains_key(args),
                        _ => !macros.contains_key(args),
                    };
                conds.push((active, keep, keep));
            }
            "elif" => {
                let Some(&(outer, taken, _)) = conds.last() else { return err("#elif without #if") };
                let keep = outer && !taken && eval_condition(args, &macros).map_err(|e| format!("GLSL line {}: {e}", n + 1))?;
                *conds.last_mut().unwrap() = (outer, taken || keep, keep);
            }
            "else" => {
                let Some(&(outer, taken, _)) = conds.last() else { return err("#else without #if") };
                *conds.last_mut().unwrap() = (outer, true, outer && !taken);
            }
            "endif" => {
                if conds.pop().is_none() {
                    return err("#endif without #if");
                }
            }
            _ if !active => {}
            "version" => {
                let v = args.split_whitespace().next().unwrap_or("100");
                macros.insert("__VERSION__".to_string(), (None, v.to_string()));
            }
            "pragma" | "line" | "" => {}
            "define" => {
                let name_len = args.find(|c: char| !is_word_char(c)).unwrap_or(args.len());
                let name = &args[..name_len];
                if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || word_len == rest.len() {
                    return err("#define needs a name");
                }
                let tail = &args[name_len..];
                let m = match tail.strip_prefix('(') {
                    Some(t) => {
                        let Some(close) = t.find(')') else { return err("#define: no ')'") };
                        let params: Vec<String> = t[..close].split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
                        (Some(params), t[close + 1..].trim().to_string())
                    }
                    None => (None, tail.trim().to_string()),
                };
                macros.insert(name.to_string(), m);
            }
            "undef" => {
                macros.remove(args);
            }
            "error" => return err(&format!("#error {args}")),
            _ => return err(&format!("unsupported directive {s:?}")),
        }
    }
    if !conds.is_empty() {
        return Err("GLSL: #if without #endif".to_string());
    }
    Ok(out.join("\n"))
}

/// The word at i (a maximal run of word characters starting with a letter or _), as its end.
fn word_end(c: &[char], i: usize) -> Option<usize> {
    if !(c[i].is_ascii_alphabetic() || c[i] == '_') || (i > 0 && is_word_char(c[i - 1])) {
        return None;
    }
    Some((i..c.len()).find(|&k| !is_word_char(c[k])).unwrap_or(c.len()))
}

/// The arguments of a call whose '(' is at open, split at the top-level commas, and the index
/// after its ')'; None when it isn't closed.
fn macro_args(c: &[char], open: usize) -> Option<(Vec<String>, usize)> {
    let mut depth = 0;
    let mut args = vec![String::new()];
    for (k, &ch) in c.iter().enumerate().skip(open) {
        match ch {
            '(' => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let args = if args.len() == 1 && args[0].trim().is_empty() { vec![] } else { args.iter().map(|a| a.trim().to_string()).collect() };
                    return Some((args, k + 1));
                }
            }
            ',' if depth == 1 => {
                args.push(String::new());
                continue;
            }
            _ => {}
        }
        args.last_mut().unwrap().push(ch);
    }
    None
}

/// The line with the macros expanded (again in the result, until nothing changes).
fn expand(line: &str, macros: &HashMap<String, Macro>) -> Result<String> {
    if macros.is_empty() {
        return Ok(line.to_string());
    }
    let mut text = line.to_string();
    for _ in 0..32 {
        let c: Vec<char> = text.chars().collect();
        let mut new = String::with_capacity(text.len());
        let mut i = 0;
        while i < c.len() {
            let Some(end) = word_end(&c, i) else {
                new.push(c[i]);
                i += 1;
                continue;
            };
            let word: String = c[i..end].iter().collect();
            match macros.get(&word) {
                Some((None, body)) => {
                    new.push_str(body);
                    i = end;
                }
                Some((Some(params), body)) => {
                    let open = (end..c.len()).find(|&k| !c[k].is_whitespace());
                    let Some((args, after)) = open.filter(|&k| c[k] == '(').and_then(|k| macro_args(&c, k)) else {
                        new.push_str(&word);
                        i = end;
                        continue;
                    };
                    if args.len() != params.len() {
                        return Err(format!("GLSL: macro {word} takes {} arguments", params.len()));
                    }
                    let b: Vec<char> = body.chars().collect();
                    let mut j = 0;
                    new.push(' ');
                    while j < b.len() {
                        match word_end(&b, j) {
                            Some(e) => {
                                let w: String = b[j..e].iter().collect();
                                match params.iter().position(|p| *p == w) {
                                    Some(k) => new.push_str(&format!("({})", args[k])),
                                    None => new.push_str(&w),
                                }
                                j = e;
                            }
                            None => {
                                new.push(b[j]);
                                j += 1;
                            }
                        }
                    }
                    new.push(' ');
                    i = after;
                }
                None => {
                    new.push_str(&word);
                    i = end;
                }
            }
        }
        if new == text {
            return Ok(text);
        }
        text = new;
    }
    Err("GLSL: recursive #define".to_string())
}

/// An #if / #elif condition: `defined X` / `defined(X)`, then the macros, then any other name
/// is 0; integer arithmetic, comparisons and logic as in C.
fn eval_condition(args: &str, macros: &HashMap<String, Macro>) -> Result<bool> {
    let c: Vec<char> = args.chars().collect();
    let mut text = String::new();
    let mut i = 0;
    while i < c.len() {
        match word_end(&c, i) {
            Some(end) if c[i..end].iter().collect::<String>() == "defined" => {
                let mut k = end;
                while k < c.len() && c[k].is_whitespace() {
                    k += 1;
                }
                let paren = k < c.len() && c[k] == '(';
                if paren {
                    k += 1;
                    while k < c.len() && c[k].is_whitespace() {
                        k += 1;
                    }
                }
                let Some(e) = (k < c.len()).then(|| word_end(&c, k)).flatten() else { return Err("defined needs a name".to_string()) };
                let name: String = c[k..e].iter().collect();
                k = e;
                if paren {
                    while k < c.len() && c[k].is_whitespace() {
                        k += 1;
                    }
                    if k >= c.len() || c[k] != ')' {
                        return Err("defined( needs a ')'".to_string());
                    }
                    k += 1;
                }
                text.push_str(if macros.contains_key(&name) { " 1 " } else { " 0 " });
                i = k;
            }
            Some(end) => {
                text.extend(&c[i..end]);
                i = end;
            }
            None => {
                text.push(c[i]);
                i += 1;
            }
        }
    }
    let expanded = expand(&text, macros)?;
    let toks: Vec<Tok> = tokenize(&expanded)?.into_iter().filter(|t| t.kind != Kind::Eof).collect();
    let mut k = 0;
    let v = cond_expr(&toks, &mut k, 0)?;
    if k != toks.len() {
        return Err(format!("unexpected {:?} in a condition", toks[k].text));
    }
    Ok(v != 0)
}

/// Precedence climbing over i64 (the C preprocessor's operators).
fn cond_expr(t: &[Tok], k: &mut usize, min: u8) -> Result<i64> {
    let mut left = cond_unary(t, k)?;
    loop {
        let Some(tok) = t.get(*k) else { return Ok(left) };
        let lvl = match tok.text.as_str() {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" => 6,
            "<" | ">" | "<=" | ">=" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => return Ok(left),
        };
        if tok.kind != Kind::Op || lvl <= min {
            return Ok(left);
        }
        let op = tok.text.clone();
        *k += 1;
        let r = cond_expr(t, k, lvl)?;
        left = match op.as_str() {
            "||" => (left != 0 || r != 0) as i64,
            "&&" => (left != 0 && r != 0) as i64,
            "|" => left | r,
            "^" => left ^ r,
            "&" => left & r,
            "==" => (left == r) as i64,
            "!=" => (left != r) as i64,
            "<" => (left < r) as i64,
            ">" => (left > r) as i64,
            "<=" => (left <= r) as i64,
            ">=" => (left >= r) as i64,
            "<<" => left.wrapping_shl(r as u32),
            ">>" => left.wrapping_shr(r as u32),
            "+" => left.wrapping_add(r),
            "-" => left.wrapping_sub(r),
            "*" => left.wrapping_mul(r),
            _ if r == 0 => return Err("division by zero in a condition".to_string()),
            "/" => left.wrapping_div(r),
            _ => left.wrapping_rem(r),
        };
    }
}

fn cond_unary(t: &[Tok], k: &mut usize) -> Result<i64> {
    let Some(tok) = t.get(*k) else { return Err("a condition ends early".to_string()) };
    *k += 1;
    match (tok.kind, tok.text.as_str()) {
        (Kind::Op, "!") => Ok((cond_unary(t, k)? == 0) as i64),
        (Kind::Op, "~") => Ok(!cond_unary(t, k)?),
        (Kind::Op, "-") => Ok(cond_unary(t, k)?.wrapping_neg()),
        (Kind::Op, "+") => cond_unary(t, k),
        (Kind::Op, "(") => {
            let v = cond_expr(t, k, 0)?;
            if t.get(*k).is_none_or(|x| x.text != ")") {
                return Err("a condition needs a ')'".to_string());
            }
            *k += 1;
            Ok(v)
        }
        (Kind::Int, _) => parse_literal(tok)?.value.to_i128().map(|v| v as i64).ok_or_else(|| "a number too large".to_string()),
        // a name that is no macro
        (Kind::Ident, _) => Ok(0),
        _ => Err(format!("unexpected {:?} in a condition", tok.text)),
    }
}

// ---------------------------------------------------------------------------------------------
// Tokens

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Float,
    Int,
    Op,
    Alt,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Tok {
    pub kind: Kind,
    pub text: String,
    pub pos: usize,
}

fn digits_at(b: &[u8], i: usize) -> usize {
    b[i..].iter().take_while(|c| c.is_ascii_digit()).count()
}

/// Length of an exponent ([eE][+-]?\d+) at i, or 0.
fn exponent_at(b: &[u8], i: usize) -> usize {
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let s = if i + 1 < b.len() && (b[i + 1] == b'+' || b[i + 1] == b'-') { 2 } else { 1 };
        let d = if i + s <= b.len() { digits_at(b, i + s) } else { 0 };
        if d > 0 {
            return s + d;
        }
    }
    0
}

pub fn tokenize(source: &str) -> Result<Vec<Tok>> {
    let b = source.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = source[i..].chars().next().unwrap();
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let (kind, len) = if source[i..].starts_with("/*|") {
            match source[i + 3..].find("*/") {
                Some(k) => (Kind::Alt, 3 + k + 2),
                None => (Kind::Op, 1),
            }
        } else if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            // float: \d+\.\d*(exp)? | \.\d+(exp)? | \d+exp ; else int: 0x.. | \d+
            let d = digits_at(b, i);
            if d > 0 && i + d < b.len() && b[i + d] == b'.' {
                let f = digits_at(b, i + d + 1);
                let e = exponent_at(b, i + d + 1 + f);
                (Kind::Float, d + 1 + f + e)
            } else if d == 0 {
                let f = digits_at(b, i + 1);
                let e = exponent_at(b, i + 1 + f);
                (Kind::Float, 1 + f + e)
            } else if exponent_at(b, i + d) > 0 {
                (Kind::Float, d + exponent_at(b, i + d))
            } else if b[i] == b'0' && i + 2 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') && i + 2 < b.len() && b[i + 2].is_ascii_hexdigit() {
                let h = b[i + 2..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
                (Kind::Int, 2 + h)
            } else {
                (Kind::Int, d)
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            let n = b[i..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
            (Kind::Ident, n)
        } else if let Some(op) = OPS.iter().find(|op| source[i..].starts_with(**op)) {
            (Kind::Op, op.len())
        } else {
            let line = line_count(&source[..i]) + 1;
            return Err(format!("GLSL: unexpected character {c:?} at line {line}"));
        };
        // suffixes: an int's u (uint), a float's f (dropped by parse_literal)
        let len = match kind {
            Kind::Int if i + len < b.len() && (b[i + len] == b'u' || b[i + len] == b'U') => len + 1,
            Kind::Float if i + len < b.len() && (b[i + len] == b'f' || b[i + len] == b'F') => len + 1,
            _ => len,
        };
        toks.push(Tok { kind, text: source[i..i + len].to_string(), pos: i });
        i += len;
    }
    toks.push(Tok { kind: Kind::Eof, text: String::new(), pos: b.len() });
    Ok(toks)
}

// ---------------------------------------------------------------------------------------------
// Parser

pub struct Parser<'a> {
    toks: Vec<Tok>,
    i: usize,
    source: &'a str,
    structs: HashSet<String>,
    pub m: Module,
}

/// A literal token. A uint (`1u`, `0x1Fu`) keeps its text in hex_text like a hex int, which the
/// printer writes as it is and the folds leave alone; an octal int is read as its decimal value; a
/// float's `f` suffix is dropped.
pub fn parse_literal(tok: &Tok) -> Result<Literal> {
    if tok.kind == Kind::Int {
        let full = tok.text.as_str();
        let unsigned = full.ends_with(['u', 'U']);
        let t = full.trim_end_matches(['u', 'U']);
        if t.len() > 2 && (t.starts_with("0x") || t.starts_with("0X")) {
            let v = num_bigint::BigUint::parse_bytes(&t.as_bytes()[2..], 16).unwrap();
            return Ok(Literal { value: Dec::from_biguint(v), is_float: false, hex_text: Some(full.to_string()) });
        }
        let v = if t.len() > 1 && t.starts_with('0') {
            match num_bigint::BigUint::parse_bytes(&t.as_bytes()[1..], 8) {
                Some(v) => Dec::from_biguint(v),
                None => return Err(format!("GLSL: bad octal literal {t:?}")),
            }
        } else {
            Dec::parse(t).unwrap()
        };
        let hex_text = unsigned.then(|| format!("{}u", v.int_string()));
        return Ok(Literal { value: v, is_float: false, hex_text });
    }
    let t = tok.text.trim_end_matches(['f', 'F']);
    Ok(Literal { value: Dec::parse(t).unwrap(), is_float: true, hex_text: None })
}

impl<'a> Parser<'a> {
    pub fn new(source: &'a str) -> Result<Parser<'a>> {
        Ok(Parser { toks: tokenize(source)?, i: 0, source, structs: HashSet::new(), m: Module::default() })
    }

    fn peek(&self, k: usize) -> &Tok {
        &self.toks[(self.i + k).min(self.toks.len() - 1)]
    }

    fn error<T>(&self, msg: &str) -> Result<T> {
        let tok = self.peek(0);
        let line = line_count(&self.source[..tok.pos.min(self.source.len())]) + 1;
        Err(format!("GLSL line {line} near {:?}: {msg}", tok.text))
    }

    fn at(&self, text: &str, k: usize) -> bool {
        let t = self.peek(k);
        t.text == text && matches!(t.kind, Kind::Op | Kind::Ident)
    }

    fn accept(&mut self, text: &str) -> bool {
        if self.at(text, 0) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, text: &str) -> Result<()> {
        if !self.at(text, 0) {
            return self.error(&format!("expected {text:?}"));
        }
        self.i += 1;
        Ok(())
    }

    fn word(&mut self) -> Result<String> {
        if self.peek(0).kind != Kind::Ident {
            return self.error("expected a word");
        }
        self.i += 1;
        Ok(self.toks[self.i - 1].text.clone())
    }

    fn ident(&mut self) -> Result<String> {
        let t = self.peek(0);
        if t.kind != Kind::Ident || (is_keyword(&t.text) && !is_builtin_type(&t.text)) {
            return self.error("expected identifier");
        }
        self.i += 1;
        Ok(self.toks[self.i - 1].text.clone())
    }

    fn is_type(&self, k: usize) -> bool {
        let t = self.peek(k);
        t.kind == Kind::Ident && (is_builtin_type(&t.text) || self.structs.contains(&t.text) || PRECISIONS.contains(&t.text.as_str()))
    }

    fn ty(&mut self) -> Result<Id> {
        let prec = if PRECISIONS.contains(&self.peek(0).text.as_str()) { intern(&self.peek(0).text.clone()) } else { "" };
        if !prec.is_empty() {
            self.i += 1;
        }
        let name = self.peek(0).text.clone();
        if !self.is_type(0) {
            return self.error("expected a type");
        }
        self.i += 1;
        Ok(self.m.add(Node::Type { name, precision: prec }))
    }

    /// `[N]` (Some("[N]")), `[]` (Some("[]")) or nothing (None). A size is an integer literal.
    fn array_dims(&mut self) -> Result<Option<String>> {
        if !self.accept("[") {
            return Ok(None);
        }
        if self.accept("]") {
            return Ok(Some("[]".to_string()));
        }
        let tok = self.peek(0).clone();
        if tok.kind != Kind::Int {
            return self.error("an array's size must be an integer literal");
        }
        let n = parse_literal(&tok)?.value.int_string();
        self.i += 1;
        self.expect("]")?;
        if self.at("[", 0) {
            return self.error("arrays of arrays are not GLSL ES 3.00");
        }
        Ok(Some(format!("[{n}]")))
    }

    /// The type node `elem` as an array type (`vec2` + `[8]` -> `vec2[8]`).
    fn array_of(&mut self, elem: Id, dims: &str) -> Result<Id> {
        let Node::Type { name, precision } = self.m.node(elem).clone() else { unreachable!() };
        if name.contains('[') {
            return self.error("arrays of arrays are not GLSL ES 3.00");
        }
        if !is_builtin_type(&name) {
            return self.error("arrays of structs are not supported");
        }
        Ok(self.m.add(Node::Type { name: format!("{name}{dims}"), precision }))
    }

    /// A type with an optional array size (`float[3]`): a parameter's, a member's, a return type.
    fn sized_ty(&mut self) -> Result<Id> {
        let t = self.ty()?;
        match self.array_dims()? {
            None => Ok(t),
            Some(d) if d == "[]" => self.error("this array needs a size"),
            Some(d) => self.array_of(t, &d),
        }
    }

    /// The number of tokens of a type at k (precision, name, array size), 0 when there is none.
    fn type_len(&self, k: usize) -> usize {
        let p = PRECISIONS.contains(&self.peek(k).text.as_str()) as usize;
        if !self.is_type(k + p) || (p == 1 && PRECISIONS.contains(&self.peek(k + 1).text.as_str())) {
            return 0;
        }
        let n = p + 1;
        if self.at("[", k + n) {
            if self.at("]", k + n + 1) {
                return n + 2;
            }
            if self.peek(k + n + 1).kind == Kind::Int && self.at("]", k + n + 2) {
                return n + 3;
            }
        }
        n
    }

    // -- module
    pub fn module(mut self) -> Result<Module> {
        let mut prototypes = false;
        while self.peek(0).kind != Kind::Eof {
            if self.accept("precision") {
                if !PRECISIONS.contains(&self.peek(0).text.as_str()) {
                    return self.error("expected a precision");
                }
                let prec = intern(&self.word()?);
                let ty = self.ty()?;
                let d = self.m.add(Node::Precision { precision: prec, ty, section: None });
                self.m.decls.push(d);
                self.expect(";")?;
            } else if self.at("struct", 0) {
                let ds = self.struct_decl()?;
                self.m.decls.extend(ds);
            } else if self.at("layout", 0)
                || ((self.at("in", 0) || self.at("out", 0)) && self.is_type(1))
                || INTERPOLATION.contains(&self.peek(0).text.as_str())
            {
                let kind = self.io_kind()?;
                let ds = self.declaration_of(kind)?;
                self.m.decls.extend(ds);
                self.expect(";")?;
            } else if self.type_len(0) > 0 && self.peek(self.type_len(0)).kind == Kind::Ident && self.at("(", self.type_len(0) + 1) {
                // a prototype (`float f(vec3 p);`) is dropped: the functions are put in an order
                // that needs none at the end
                if let Some(d) = self.function()? {
                    self.m.decls.push(d);
                } else {
                    prototypes = true;
                }
            } else {
                let ds = self.declaration()?;
                self.m.decls.extend(ds);
                self.expect(";")?;
            }
        }
        if prototypes {
            self.callees_first()?;
        }
        Ok(self.m)
    }

    /// Move each function after the functions it calls (GLSL has no recursion, so there is such
    /// an order): what a prototype allowed, a call before the definition, without one.
    fn callees_first(&mut self) -> Result<()> {
        let m = &mut self.m;
        for _ in 0..m.decls.len() * m.decls.len() + 1 {
            let mut moved = false;
            for i in 0..m.decls.len() {
                let Node::Function { body, .. } = m.node(m.decls[i]) else { continue };
                let called: HashSet<&str> = crate::glsl::effects::walk(m, *body)
                    .into_iter()
                    .filter_map(|n| match m.node(n) {
                        Node::Call { callee, .. } => Some(m.type_name(*callee)),
                        _ => None,
                    })
                    .collect();
                let last = (i + 1..m.decls.len()).rev().find(|&j| matches!(m.node(m.decls[j]), Node::Function { name, .. } if called.contains(name.as_str())));
                if let Some(j) = last {
                    let d = m.decls.remove(i);
                    m.decls.insert(j, d);
                    moved = true;
                    break;
                }
            }
            if !moved {
                return Ok(());
            }
        }
        Err("GLSL: recursive functions".to_string())
    }

    /// A struct, and the variables declared with it (`struct S{float a;} s;`).
    fn struct_decl(&mut self) -> Result<Vec<Id>> {
        self.expect("struct")?;
        let name = self.ident()?;
        self.structs.insert(name.clone());
        self.expect("{")?;
        let mut members = Vec::new();
        while !self.accept("}") {
            let t = self.sized_ty()?;
            let mut first = true;
            loop {
                let mut ty = if first { t } else { self.m.deep_copy(t) };
                first = false;
                let n = self.ident()?;
                if let Some(d) = self.array_dims()? {
                    if d == "[]" {
                        return self.error("a member array needs a size");
                    }
                    ty = self.array_of(ty, &d)?;
                }
                members.push(self.m.add(Node::Param { qual: "", name: n, ty }));
                if !self.accept(",") {
                    break;
                }
            }
            self.expect(";")?;
        }
        let mut out = vec![self.m.add(Node::Struct { name: name.clone(), members, section: None })];
        if !self.at(";", 0) {
            // the variables: a declaration of the struct's type
            let at = self.i;
            self.toks.insert(at, Tok { kind: Kind::Ident, text: name, pos: self.toks[at].pos });
            out.extend(self.declaration_of("")?);
        }
        self.expect(";")?;
        Ok(out)
    }

    /// A function definition, or None for a prototype.
    fn function(&mut self) -> Result<Option<Id>> {
        let ret = self.sized_ty()?;
        let name = self.ident()?;
        self.expect("(")?;
        let mut params = Vec::new();
        if self.at("void", 0) && self.at(")", 1) {
            self.i += 1;
        }
        while !self.accept(")") {
            let mut qual = String::new();
            if self.accept("const") {
                qual.push_str("const");
            }
            if PARAM_QUALS.contains(&self.peek(0).text.as_str()) {
                let w = self.word()?;
                qual = format!("{qual} {w}").trim().to_string();
            }
            let mut ty = self.sized_ty()?;
            let n = self.ident()?;
            if let Some(d) = self.array_dims()? {
                if d == "[]" {
                    return self.error("a parameter array needs a size");
                }
                ty = self.array_of(ty, &d)?;
            }
            params.push(self.m.add(Node::Param { qual: intern(&qual), name: n, ty }));
            if !self.at(")", 0) {
                self.expect(",")?;
            }
        }
        if self.accept(";") {
            return Ok(None);
        }
        let body = self.block()?;
        Ok(Some(self.m.add(Node::Function { ret, name, params, body, section: None, attrs: "" })))
    }

    /// `[layout(location = N)] in|out` of a module declaration, as one of IO_KINDS.
    fn io_kind(&mut self) -> Result<&'static str> {
        let mut layout = String::new();
        if self.accept("layout") {
            self.expect("(")?;
            if self.word()? != "location" {
                return self.error("only layout(location = N) is supported");
            }
            self.expect("=")?;
            let n = self.peek(0).text.clone();
            if self.peek(0).kind != Kind::Int {
                return self.error("a location must be an integer literal");
            }
            self.i += 1;
            self.expect(")")?;
            layout = format!("layout(location={n})");
        }
        // flat / smooth, then centroid
        let mut interp = String::new();
        while INTERPOLATION.contains(&self.peek(0).text.as_str()) {
            interp.push_str(&self.word()?);
            interp.push(' ');
        }
        let dir = self.word()?;
        if dir != "in" && dir != "out" {
            return self.error("expected in or out");
        }
        let kind = format!("{layout}{dir}");
        let Some(k) = IO_KINDS.iter().find(|k| **k == kind) else {
            return self.error("locations 0 to 7 are supported");
        };
        if interp.is_empty() {
            return Ok(k);
        }
        Ok(qualified_io(format!("{layout}{interp}{dir}")))
    }

    /// [qualifier] type name [= init] {, name [= init]} (without the ';'). Each declarator gets
    /// its own copy of the type node. A uniform or an output may be an array, `uniform vec2 X[8]`,
    /// `out vec4 O[2]` (outputs at locations 0 and 1): its type node is named `vec2[8]`.
    fn declaration(&mut self) -> Result<Vec<Id>> {
        let kind = if DECL_QUALS.contains(&self.peek(0).text.as_str()) { intern(&self.word()?) } else { "" };
        self.declaration_of(kind)
    }

    fn declaration_of(&mut self, kind: &'static str) -> Result<Vec<Id>> {
        let t = self.ty()?;
        // `float[3] a, b`: every declarator an array of 3
        let shared = self.array_dims()?;
        let mut out = Vec::new();
        loop {
            let name = self.ident()?;
            let mut ty = if out.is_empty() { t } else { self.m.deep_copy(t) };
            let dims = match (shared.clone(), self.array_dims()?) {
                (Some(_), Some(_)) => return self.error("arrays of arrays are not GLSL ES 3.00"),
                (a, b) => a.or(b),
            };
            let init = if self.accept("=") { Some(self.assign_expr()?) } else { None };
            if let Some(mut d) = dims {
                if d == "[]" {
                    // an unsized array takes its size from its initializer, an array constructor
                    let n = init.and_then(|i| match self.m.node(i) {
                        Node::Call { callee, args } => {
                            let c = self.m.type_name(*callee);
                            if c.ends_with("[]") { Some(args.len().to_string()) } else { c.find('[').map(|k| c[k + 1..c.len() - 1].to_string()) }
                        }
                        _ => None,
                    });
                    match n {
                        Some(n) => d = format!("[{n}]"),
                        None => return self.error("an unsized array needs an array constructor as its initializer"),
                    }
                }
                ty = self.array_of(ty, &d)?;
            }
            out.push(self.m.add(Node::VarDecl { kind, name, ty, init, section: None, gone: false }));
            if !self.accept(",") {
                return Ok(out);
            }
        }
    }

    // -- statements
    fn block(&mut self) -> Result<Id> {
        self.expect("{")?;
        let mut stmts = Vec::new();
        while !self.accept("}") {
            stmts.extend(self.statement()?);
        }
        Ok(self.m.add(Node::Block { stmts, comma: false }))
    }

    fn body(&mut self) -> Result<Id> {
        if self.at("{", 0) {
            return self.block();
        }
        let stmts = self.statement()?;
        if stmts.len() == 1 && matches!(self.m.node(stmts[0]), Node::Block { comma: true, .. }) {
            return Ok(stmts[0]);
        }
        Ok(self.m.add(Node::Block { stmts, comma: false }))
    }

    fn statement(&mut self) -> Result<Vec<Id>> {
        if self.at("{", 0) {
            return Ok(vec![self.block()?]);
        }
        if self.at("if", 0) {
            return Ok(vec![self.if_stmt()?]);
        }
        if self.accept("for") {
            self.expect("(")?;
            // nothing, an expression statement, or one declaration of any number of variables
            let init = if self.at(";", 0) {
                vec![]
            } else if self.is_decl_start() {
                self.declaration()?
            } else {
                let e = self.expr()?;
                vec![self.stmt_of(e)?]
            };
            self.expect(";")?;
            let cond = if self.at(";", 0) { None } else { Some(self.expr()?) };
            self.expect(";")?;
            let update = if self.at(")", 0) {
                None
            } else {
                let e = self.expr()?;
                Some(self.stmt_of(e)?)
            };
            self.expect(")")?;
            let body = self.body()?;
            return Ok(vec![self.m.add(Node::For { init, cond, update, body })]);
        }
        if self.accept("do") {
            let body = self.body()?;
            self.expect("while")?;
            self.expect("(")?;
            let cond = self.expr()?;
            self.expect(")")?;
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::DoWhile { body, cond })]);
        }
        if self.accept("switch") {
            self.expect("(")?;
            let expr = self.expr()?;
            self.expect(")")?;
            // the body: statements and the case / default labels between them
            self.expect("{")?;
            let mut stmts = Vec::new();
            while !self.accept("}") {
                if self.accept("case") {
                    let value = self.expr()?;
                    self.expect(":")?;
                    stmts.push(self.m.add(Node::Case { value: Some(value) }));
                } else if self.accept("default") {
                    self.expect(":")?;
                    stmts.push(self.m.add(Node::Case { value: None }));
                } else {
                    if stmts.is_empty() {
                        return self.error("a switch body starts with a case or default label");
                    }
                    stmts.extend(self.statement()?);
                }
            }
            let body = self.m.add(Node::Block { stmts, comma: false });
            return Ok(vec![self.m.add(Node::Switch { expr, body })]);
        }
        if self.accept("while") {
            self.expect("(")?;
            let cond = self.expr()?;
            self.expect(")")?;
            let body = self.body()?;
            return Ok(vec![self.m.add(Node::While { cond, body })]);
        }
        if self.accept("return") {
            let e = if self.at(";", 0) { None } else { Some(self.expr()?) };
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Return { expr: e })]);
        }
        if ["break", "continue", "discard"].contains(&self.peek(0).text.as_str()) {
            let word = intern(&self.peek(0).text.clone());
            self.i += 1;
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Keyword { word })]);
        }
        if self.at(";", 0) {
            self.i += 1;
            return Ok(vec![]);
        }
        if self.is_decl_start() {
            let d = self.declaration()?;
            self.expect(";")?;
            return Ok(d);
        }
        let s = self.simple_stmt()?;
        if self.accept(",") {
            let mut stmts = vec![s, self.simple_stmt()?];
            while self.accept(",") {
                stmts.push(self.simple_stmt()?);
            }
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Block { stmts, comma: true })]);
        }
        self.expect(";")?;
        Ok(vec![s])
    }

    fn is_decl_start(&self) -> bool {
        let t = self.peek(0).text.as_str();
        if DECL_QUALS.contains(&t) || PRECISIONS.contains(&t) {
            return true;
        }
        let n = self.type_len(0);
        n > 0 && self.peek(n).kind == Kind::Ident
    }

    fn if_stmt(&mut self) -> Result<Id> {
        self.expect("if")?;
        self.expect("(")?;
        let cond = self.expr()?;
        self.expect(")")?;
        let then = self.body()?;
        let mut other = if self.accept("else") { Some(if self.at("if", 0) { self.if_stmt()? } else { self.body()? }) } else { None };
        // `else { if ... }` is `else if ...` (the printer writes it so)
        if let Some(Node::Block { stmts, comma: false }) = other.map(|o| self.m.node(o))
            && stmts.len() == 1
            && matches!(self.m.node(stmts[0]), Node::If { .. })
        {
            other = Some(stmts[0]);
        }
        Ok(self.m.add(Node::If { cond, then, other }))
    }

    /// One statement of `a, b, c;` (an assignment expression).
    fn simple_stmt(&mut self) -> Result<Id> {
        let e = self.assign_expr()?;
        self.stmt_of(e)
    }

    /// An expression as a statement: an assignment, ++ / -- (always postfix), a call, or any other
    /// expression with a side effect (CallStmt).
    fn stmt_of(&mut self, e: Id) -> Result<Id> {
        match self.m.node_mut(e) {
            Node::Assign { .. } => return Ok(e),
            Node::IncDec { prefix, .. } => {
                *prefix = false;
                return Ok(e);
            }
            _ => {}
        }
        let effect = crate::glsl::effects::walk(&self.m, e)
            .into_iter()
            .any(|n| matches!(self.m.node(n), Node::Assign { .. } | Node::IncDec { .. } | Node::Call { .. }));
        if effect {
            return Ok(self.m.add(Node::CallStmt { call: e }));
        }
        self.error("expected an assignment, increment or call statement")
    }

    fn lvalue(&self, e: Id) -> Result<()> {
        let mut r = e;
        while let Node::Index { expr, .. } | Node::Member { expr, .. } = self.m.node(r) {
            r = *expr;
        }
        if !matches!(self.m.node(r), Node::Ident { .. }) {
            return self.error("assignment to something that is not a variable");
        }
        Ok(())
    }

    // -- expressions
    /// expression: assignment expressions joined by the comma operator.
    fn expr(&mut self) -> Result<Id> {
        let mut e = self.assign_expr()?;
        while self.accept(",") {
            let right = self.assign_expr()?;
            e = self.m.add(Node::Comma { left: e, right });
        }
        Ok(e)
    }

    fn ternary_expr(&mut self) -> Result<Id> {
        let cond = self.binary_expr(LOWEST_BINARY)?;
        if self.accept("?") {
            let a = self.expr()?;
            self.expect(":")?;
            // GLSL ES 1.00: `cond ? expression : assignment_expression`
            let b = self.assign_expr()?;
            return Ok(self.m.add(Node::Ternary { cond, a, b }));
        }
        Ok(cond)
    }

    /// assignment_expression (right associative), with the alternative comments of a choice.
    fn assign_expr(&mut self) -> Result<Id> {
        let e = self.ternary_expr()?;
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && ASSIGN_OPS.contains(&tok.text.as_str()) {
            self.lvalue(e)?;
            self.i += 1;
            let rhs = self.assign_expr()?;
            return Ok(self.m.add(Node::Assign { lhs: e, op: intern(&tok.text), rhs }));
        }
        if self.peek(0).kind == Kind::Alt {
            let mut options = vec![e];
            while self.peek(0).kind == Kind::Alt {
                let text = self.peek(0).text.clone();
                let inner = &text[3..text.len() - 2];
                let mut sub = Parser::new(inner)?;
                // the sub parser builds into its own arena: import the option
                let o = sub.assign_expr()?;
                if sub.peek(0).kind != Kind::Eof {
                    return sub.error("an alternative comment must hold exactly one expression");
                }
                options.push(self.m.import(&sub.m, o));
                self.i += 1;
            }
            return Ok(self.m.add(Node::Choice { options, hidden: false }));
        }
        Ok(e)
    }

    fn binary_expr(&mut self, level: u8) -> Result<Id> {
        if level > HIGHEST_BINARY {
            return self.unary_expr();
        }
        let mut left = self.binary_expr(level + 1)?;
        while self.peek(0).kind == Kind::Op && binary_level(&self.peek(0).text) == Some(level) {
            let op = intern(&self.peek(0).text.clone());
            self.i += 1;
            let right = self.binary_expr(level + 1)?;
            left = self.m.add(Node::Binary { op, left, right });
        }
        Ok(left)
    }

    fn unary_expr(&mut self) -> Result<Id> {
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && ["-", "+", "!", "~"].contains(&tok.text.as_str()) {
            self.i += 1;
            let expr = self.unary_expr()?;
            return Ok(self.m.add(Node::Unary { op: intern(&tok.text), expr }));
        }
        if tok.kind == Kind::Op && (tok.text == "++" || tok.text == "--") {
            self.i += 1;
            let lhs = self.unary_expr()?;
            self.lvalue(lhs)?;
            return Ok(self.m.add(Node::IncDec { lhs, op: intern(&tok.text), prefix: true }));
        }
        self.postfix_expr()
    }

    fn postfix_expr(&mut self) -> Result<Id> {
        let mut e = self.primary_expr()?;
        loop {
            if self.accept("[") {
                let index = self.expr()?;
                e = self.m.add(Node::Index { expr: e, index });
                self.expect("]")?;
            } else if self.accept(".") {
                let mut name = self.ident()?;
                if name == "length" && self.at("(", 0) {
                    // `.length()` of an array, a vector or a matrix: a Member named `length()`
                    self.expect("(")?;
                    self.expect(")")?;
                    name.push_str("()");
                }
                e = self.m.add(Node::Member { expr: e, name });
            } else if self.at("++", 0) || self.at("--", 0) {
                self.lvalue(e)?;
                let op = intern(&self.peek(0).text.clone());
                self.i += 1;
                e = self.m.add(Node::IncDec { lhs: e, op, prefix: false });
            } else {
                return Ok(e);
            }
        }
    }

    fn primary_expr(&mut self) -> Result<Id> {
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Float || tok.kind == Kind::Int {
            self.i += 1;
            let lit = parse_literal(&tok)?;
            return Ok(self.m.add(Node::Literal(lit)));
        }
        if self.accept("(") {
            let e = self.expr()?;
            self.expect(")")?;
            return Ok(e);
        }
        if tok.kind == Kind::Ident {
            let name = tok.text;
            if is_keyword(&name) && !is_builtin_type(&name) && name != "true" && name != "false" {
                return self.error("expected an expression");
            }
            self.i += 1;
            let mut name = name;
            if is_builtin_type(&name) && self.at("[", 0) {
                // an array constructor, `float[3](...)` or `float[](...)`
                let d = self.array_dims()?.unwrap();
                name.push_str(&d);
                if !self.at("(", 0) {
                    return self.error("expected an array constructor");
                }
            }
            if self.accept("(") {
                let mut args = Vec::new();
                if self.at("void", 0) && self.at(")", 1) {
                    self.i += 1;
                }
                while !self.accept(")") {
                    args.push(self.assign_expr()?);
                    if !self.at(")", 0) {
                        self.expect(",")?;
                    }
                }
                let callee = self.m.add(Node::Type { name, precision: "" });
                return Ok(self.m.add(Node::Call { callee, args }));
            }
            return Ok(self.m.add(Node::Ident { name }));
        }
        self.error("expected an expression")
    }
}

pub fn parse(source: &str) -> Result<Module> {
    Parser::new(source)?.module()
}
