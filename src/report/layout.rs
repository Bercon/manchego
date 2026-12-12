//! The pretty print: where soft whitespace goes between the page's tokens. Soft whitespace is
//! the viewer's, not the page's: each token gets a hint for what to show before it (nothing, a
//! space, or a line break and an indent), and the page's own whitespace stays its own tokens.
//!
//! One pass over the tokens with a stack of regions: entering a nested region (the script in the
//! markup, a shader in the script) starts a line one level deeper than where it sits, and leaving
//! it goes back to the enclosing region's level. Within a region the rules are per language: the
//! markup puts each tag on its own line and indents elements that are closed; the C-like
//! languages (JavaScript, GLSL, WGSL, CSS) break after `{` and `;` and around `}`, and space
//! binary operators and commas.

use super::{Kind, Lang, Region, Token, SOFT_NONE, SOFT_SPACE};
use std::collections::HashSet;

/// Elements that never have contents.
const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];

/// Binary operators: spaced on both sides when they follow an operand.
const BINARY: &[&str] = &[
    "=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", ">>>=", "**=", "&&=", "||=", "??=", "==", "===", "!=",
    "!==", "<", ">", "<=", ">=", "&&", "||", "^^", "??", "+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", ">>>", "**", "=>",
    "->",
];

/// Keywords that take a space before their `(`.
const HEADS: &[&str] = &["if", "for", "while", "switch", "catch", "with"];

/// Keywords that end an operand (an operator after them is binary).
const OPERAND_WORDS: &[&str] = &["this", "true", "false", "null", "undefined", "super"];

struct Ctx {
    region: usize,
    lang: Lang,
    depth: i16,
    parens: i32,
    /// `?` waiting for their `:`
    ternary: i32,
    /// WGSL template brackets open (`array<f32,4>`)
    angle: i32,
    /// the previous token was a binary operator spaced on its left, so it is spaced on its right
    spaced: bool,
    /// markup: the tag being read opens an element that is closed later
    tag_opens: bool,
    /// the previous token that isn't whitespace or a comment
    prev: Option<(usize, usize, Kind)>,
}

impl Ctx {
    fn new(region: usize, lang: Lang, depth: i16) -> Ctx {
        Ctx { region, lang, depth, parens: 0, ternary: 0, angle: 0, spaced: false, tag_opens: false, prev: None }
    }
}

/// Set every token's soft hint.
pub fn layout(page: &str, tokens: &mut [Token], regions: &[Region]) {
    let tags = Tags::new(page, tokens);
    let holds = |a: usize, mut r: usize| loop {
        if r == a {
            return true;
        }
        match regions[r].parent {
            Some(p) => r = p,
            None => return false,
        }
    };
    let mut stack = vec![Ctx::new(0, regions[0].lang, 0)];
    let mut hard_ws = false;
    let mut pending: Option<i16> = None;
    for (i, tok) in tokens.iter_mut().enumerate() {
        let t = *tok;
        let r = t.region as usize;
        // region changes: leave regions until one holds this token, then enter down to it
        while !holds(stack.last().unwrap().region, r) {
            stack.pop();
            pending = Some(stack.last().unwrap().depth);
        }
        while stack.last().unwrap().region != r {
            let top = stack.last().unwrap();
            let mut child = r;
            while regions[child].parent != Some(top.region) {
                child = regions[child].parent.unwrap();
            }
            // the markup indented the element already; code indents what it holds
            let depth = if top.lang == Lang::Html { top.depth.max(1) } else { top.depth + 1 };
            stack.push(Ctx::new(child, regions[child].lang, depth));
            pending = Some(depth);
        }
        if t.kind == Kind::Ws {
            hard_ws = true;
            continue;
        }
        let ctx = stack.last_mut().unwrap();
        let mut soft = match ctx.lang {
            Lang::Html => html_soft(page, ctx, &t, i, &tags),
            _ => c_soft(page, ctx, &t),
        };
        // a region began or ended: a line break, at the level the rules give if they give one
        if let Some(d) = pending.take()
            && soft < 0
        {
            soft = d;
        }
        if (hard_ws && soft == SOFT_SPACE) || i == 0 {
            soft = SOFT_NONE;
        }
        tok.soft = soft;
        hard_ws = false;
        if t.kind != Kind::Comment {
            ctx.prev = Some((t.start, t.end, t.kind));
        }
    }
}

/// The markup's elements that are closed: the open tags (token index) a later closing tag closes,
/// and those closing tags. Only these indent (intros rarely close their elements).
struct Tags {
    opens: HashSet<usize>,
    closes: HashSet<usize>,
}

impl Tags {
    fn new(page: &str, tokens: &[Token]) -> Tags {
        let mut stack: Vec<(String, usize)> = Vec::new();
        let (mut opens, mut closes) = (HashSet::new(), HashSet::new());
        for (i, t) in tokens.iter().enumerate() {
            if t.region != 0 || t.kind != Kind::Tag {
                continue;
            }
            let text = &page[t.start..t.end];
            if let Some(name) = text.strip_prefix("</") {
                let name = name.to_ascii_lowercase();
                if let Some(k) = stack.iter().rposition(|(n, _)| *n == name) {
                    opens.insert(stack[k].1);
                    closes.insert(i);
                    stack.truncate(k);
                }
            } else if let Some(name) = text.strip_prefix('<') {
                let name = name.to_ascii_lowercase();
                if !VOID.contains(&name.as_str()) && !name.starts_with('!') {
                    stack.push((name, i));
                }
            }
        }
        Tags { opens, closes }
    }
}

fn html_soft(page: &str, ctx: &mut Ctx, t: &Token, i: usize, tags: &Tags) -> i16 {
    let text = &page[t.start..t.end];
    match t.kind {
        Kind::Tag if text.starts_with("</") => {
            if tags.closes.contains(&i) {
                ctx.depth -= 1;
            }
            ctx.depth.max(0)
        }
        Kind::Tag if text.starts_with('<') => {
            ctx.tag_opens = tags.opens.contains(&i);
            ctx.depth.max(0)
        }
        Kind::Tag if text == ">" => {
            if std::mem::take(&mut ctx.tag_opens) {
                ctx.depth += 1;
            }
            SOFT_NONE
        }
        Kind::Attr => SOFT_SPACE,
        _ => SOFT_NONE,
    }
}

fn ends_operand(page: &str, prev: Option<(usize, usize, Kind)>) -> bool {
    match prev {
        Some((s, e, k)) => match k {
            Kind::Ident | Kind::Num | Kind::Str | Kind::Builtin | Kind::Type => true,
            Kind::Keyword => OPERAND_WORDS.contains(&&page[s..e]),
            Kind::Punct => matches!(&page[s..e], ")" | "]" | "++" | "--"),
            _ => false,
        },
        None => false,
    }
}

fn c_soft(page: &str, ctx: &mut Ctx, t: &Token) -> i16 {
    let text = &page[t.start..t.end];
    let prev = ctx.prev.map(|(s, e, k)| (&page[s..e], k));
    let operand = ends_operand(page, ctx.prev);
    let spaced = std::mem::take(&mut ctx.spaced);
    let word = matches!(t.kind, Kind::Ident | Kind::Keyword | Kind::Builtin | Kind::Type | Kind::Directive);
    // what the previous token asks for after it
    let mut soft = match prev {
        None => SOFT_NONE,
        Some(("{", Kind::Punct)) if text != "}" => ctx.depth,
        Some(("}", Kind::Punct)) => match text {
            ";" | "," | ")" | "]" | "." | "}" => SOFT_NONE,
            "else" | "while" | "catch" | "finally" => SOFT_SPACE,
            _ if ctx.parens > 0 => SOFT_NONE,
            _ => ctx.depth,
        },
        Some((";", Kind::Punct)) if ctx.parens > 0 => SOFT_SPACE,
        Some((";", Kind::Punct)) if text != "}" => ctx.depth,
        Some((",", Kind::Punct)) => SOFT_SPACE,
        Some((":", Kind::Punct)) => SOFT_SPACE,
        Some((")" | ">", Kind::Punct)) if ctx.parens == 0 && word => SOFT_SPACE,
        Some((_, Kind::Directive)) if ctx.lang == Lang::Wgsl && text != "(" => SOFT_SPACE,
        Some(_) if spaced => SOFT_SPACE,
        _ => SOFT_NONE,
    };
    match text {
        "{" if t.kind == Kind::Punct => {
            if soft == SOFT_NONE && !matches!(prev, None | Some(("(" | "[" | "{", _))) {
                soft = SOFT_SPACE;
            }
            ctx.depth += 1;
        }
        "}" if t.kind == Kind::Punct => {
            ctx.depth -= 1;
            if prev.map(|p| p.0) != Some("{") {
                soft = ctx.depth.max(0);
            }
        }
        "(" | "[" if t.kind == Kind::Punct => {
            if matches!(prev, Some((w, Kind::Keyword)) if HEADS.contains(&w)) {
                soft = SOFT_SPACE;
            }
            ctx.parens += 1;
        }
        ")" | "]" if t.kind == Kind::Punct => ctx.parens -= 1,
        "<" if ctx.lang == Lang::Wgsl && matches!(prev, Some((_, Kind::Type)) | Some(("var", Kind::Keyword))) => ctx.angle += 1,
        ">" | ">>" if ctx.angle > 0 => ctx.angle -= text.len() as i32,
        "?" if operand && ctx.lang != Lang::Css => {
            ctx.ternary += 1;
            soft = SOFT_SPACE;
            ctx.spaced = true;
        }
        ":" if ctx.ternary > 0 => {
            ctx.ternary -= 1;
            soft = SOFT_SPACE;
        }
        _ if t.kind == Kind::Punct && ctx.lang != Lang::Css && BINARY.contains(&text) && (operand || text == "=>") => {
            soft = SOFT_SPACE;
            ctx.spaced = true;
        }
        _ if t.kind == Kind::Directive && ctx.lang == Lang::Glsl => soft = ctx.depth,
        _ => {}
    }
    soft
}

#[cfg(test)]
mod tests {
    use crate::report::{Lang, Report};

    /// The page with its soft whitespace: '\n' and two spaces per level, ' '.
    fn pretty(page: &str, embedded: &[(usize, usize, Lang, String)]) -> String {
        let r = Report::new("t", page, embedded);
        let mut out = String::new();
        for t in &r.tokens {
            match t.soft {
                -2 => out.push(' '),
                n if n >= 0 => {
                    out.push('\n');
                    out.push_str(&"  ".repeat(n as usize));
                }
                _ => {}
            }
            out.push_str(&page[t.start..t.end]);
        }
        out
    }

    #[test]
    fn c_like() {
        let page = "<script>for(i=0;i<9;i++){if(a)b=-c;else{d(e,f)}}x=a?b:c</script>";
        assert_eq!(
            pretty(page, &[]),
            "<script>\n  for (i = 0; i < 9; i++) {\n    if (a) b = -c;\n    else {\n      d(e, f)\n    }\n  }\n  x = a ? b : c\n</script>"
        );
    }

    #[test]
    fn nested_shader() {
        let page = "<html>\n<body><script>s=`void main(){gl_FragColor=vec4(1);}`</script></body>";
        let s = page.find("void").unwrap();
        let e = page.find(";}").unwrap() + 2;
        assert_eq!(
            pretty(page, &[(s, e, Lang::Glsl, "scene".into())]),
            "<html>\n\n<body>\n  <script>\n    s = `\n      void main() {\n        gl_FragColor = vec4(1);\n      }\n    `\n  </script>\n</body>"
        );
    }

    #[test]
    fn wgsl_templates() {
        let page = "<script>s=`var<private>a:array<f32,4>;@compute @workgroup_size(8)fn m(){a[0]=1;}`</script>";
        let s = page.find("var").unwrap();
        let e = page.find("}`").unwrap() + 1;
        let p = pretty(page, &[(s, e, Lang::Wgsl, "fire".into())]);
        assert!(p.contains("a: array<f32, 4>;"), "{p}");
        assert!(p.contains("@compute @workgroup_size(8) fn m() {"), "{p}");
    }
}
