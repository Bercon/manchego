//! Arguments of WebGL calls that may be written otherwise for the same result, each a choice of
//! the search. Only what the WebGL specification leaves no doubt about, and only where the script
//! shows it:
//!
//! - `bufferData`'s usage: a hint, any of the constants the context's version has;
//! - a boolean: WebIDL converts the argument, so `0` is `!1` and `1` is `!0`;
//! - `vertexAttribPointer`'s `normalized` for floats, which ignore it, and its stride where the
//!   attribute is packed: `0` or the attribute's size;
//! - an extension's name, which `getExtension` compares without regard to case;
//! - the corners of the one triangle that covers the screen, any that cover it (`Triangle`).
//!
//! The calls are those on the context: the variable the script sets once, from `getContext`, and
//! uses for nothing but its members and `with` (aliases::WEBGL_WITH stands for it in there).

use super::{Cx, Key};
use crate::page::{ALIAS_SENTINELS, WEBGL_WITH};
use oxc::ast::ast::*;
use oxc::ast_visit::{Visit, walk};
use oxc::span::{GetSpan, Span};

/// The words of shader code that make a triangle's corners matter beyond what it covers, or that
/// may change what the vertex shader's text means.
const SHADER_WORDS: [&str; 5] = ["gl_FrontFacing", "gl_Position", "gl_VertexID", "gl_InstanceID", "#define"];

/// Whether these shaders give the same picture for any triangle that covers the screen, drawn by
/// a vertex shader that only passes its corners on.
pub fn corners_free<'t>(mut shaders: impl Iterator<Item = &'t str>) -> bool {
    shaders.all(|s| !SHADER_WORDS.iter().any(|w| s.contains(w)))
}

/// Parts of names (in lower case) of what sees a triangle's corners, or writes or draws them in a
/// way not followed here: a script with one of them keeps its triangle.
const CORNER_WORDS: [&str; 19] = [
    "subdata", "drawelements", "drawrange", "instanced", "multidraw", "feedback", "cullface", "frontface", "separate", "getvertexattrib",
    "vertexattribi", "divisor", "provoking", "polygon", "clip_", "gl_frontfacing", "gl_vertexid", "#define", "eval",
];

/// The WebGL context and its version, where the script shows that a variable is that and nothing
/// else: set once, and used for nothing but its members and `with`.
pub(super) fn context(program: &Program, cx: &Cx) -> Option<(Key, u8)> {
    let mut c = Context { cx, key: None, version: 0, writes: Vec::new(), made: 0 };
    c.visit_program(program);
    let key = c.key.clone()?;
    let mut uses = Uses { cx, key: &key, escapes: c.made != 1 };
    uses.visit_program(program);
    let proven = !uses.escapes && c.writes.iter().filter(|w| **w == key).count() == 1;
    proven.then_some((key, c.version))
}

/// The places in the script (what stands there first) and what each may be written as.
pub(super) fn find(program: &Program, cx: &Cx, corners: bool) -> Vec<(Span, Vec<String>)> {
    let Some((key, version)) = context(program, cx) else { return Vec::new() };
    let mut calls = Calls { cx, key, webgl2: version == 2, found: Vec::new(), triangle: Triangle::default() };
    calls.visit_program(program);
    let mut found = calls.found;
    if corners && let Some(site) = calls.triangle.site(cx) {
        found.push(site);
    }
    found
}

/// The WebGL context: the variable of the script's one WebGL `getContext`.
struct Context<'c, 's> {
    cx: &'c Cx<'s>,
    key: Option<Key>,
    version: u8,
    /// every variable written, as often as it is
    writes: Vec<Key>,
    /// how often the script makes one
    made: usize,
}

impl Context<'_, '_> {
    /// The version of the context an expression makes.
    fn version(e: &Expression) -> Option<u8> {
        let Expression::CallExpression(call) = e.without_parentheses() else { return None };
        let Expression::StaticMemberExpression(m) = &call.callee else { return None };
        match (m.property.name.as_str(), text_of(call.arguments.first()?)?) {
            ("getContext", "webgl" | "experimental-webgl") => Some(1),
            ("getContext", "webgl2") => Some(2),
            _ => None,
        }
    }

    /// A variable set to `value`: the context, if that makes one.
    fn set(&mut self, key: Option<Key>, value: &Expression) {
        if let (Some(v), Some(key)) = (Self::version(value), key) {
            (self.key, self.version) = (Some(key), v);
        }
    }
}

impl<'a> Visit<'a> for Context<'_, '_> {
    fn visit_expression(&mut self, it: &Expression<'a>) {
        self.made += usize::from(!matches!(it, Expression::ParenthesizedExpression(_)) && Self::version(it).is_some());
        walk::walk_expression(self, it);
    }
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.writes.extend(it.symbol_id.get().map(Key::Sym));
    }
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        // (`var g;` sets nothing)
        if let BindingPattern::BindingIdentifier(id) = &it.id {
            if let Some(value) = &it.init {
                self.set(id.symbol_id.get().map(Key::Sym), value);
                self.visit_binding_identifier(id);
                self.visit_expression(value);
            }
            return;
        }
        walk::walk_variable_declarator(self, it);
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left {
            let key = self.cx.key(id).map(|k| k.0);
            if it.operator == AssignmentOperator::Assign {
                self.set(key, &it.right);
            }
        }
        walk::walk_assignment_expression(self, it);
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(id) = it.reference_id.get() else { return };
        if self.cx.scoping.get_reference(id).is_write() {
            self.writes.extend(self.cx.key(it).map(|k| k.0));
        }
    }
}

/// Whether the context is used for anything but `g.name`, `with(g)`, its own setting and the alias
/// loop, or a member of it is set.
struct Uses<'c, 's> {
    cx: &'c Cx<'s>,
    key: &'c Key,
    escapes: bool,
}

impl Uses<'_, '_> {
    fn is_context(&self, e: &Expression) -> bool {
        matches!(e.without_parentheses(), Expression::Identifier(id) if self.cx.key(id).is_some_and(|k| k.0 == *self.key))
    }
}

impl<'a> Visit<'a> for Uses<'_, '_> {
    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if !self.is_context(&it.object) {
            walk::walk_static_member_expression(self, it);
        }
    }
    fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
        // inside another object's `with` a bare name may be its property
        self.escapes |= !self.is_context(&it.object);
        self.visit_statement(&it.body);
    }
    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        if !ALIAS_SENTINELS.iter().any(|s| self.cx.text(it.span).contains(s)) {
            walk::walk_for_in_statement(self, it);
        }
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        match &it.left {
            // (the value of its setting is a call, which is looked through as any other)
            AssignmentTarget::AssignmentTargetIdentifier(id) if self.cx.key(id).is_some_and(|k| k.0 == *self.key) => {
                self.visit_expression(&it.right);
            }
            AssignmentTarget::StaticMemberExpression(m) if self.is_context(&m.object) => self.escapes = true,
            _ => walk::walk_assignment_expression(self, it),
        }
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.escapes |= self.cx.key(it).is_some_and(|k| k.0 == *self.key);
    }
}

/// The text of a string or of a template without expressions.
fn text_of<'t>(a: &'t Argument) -> Option<&'t str> {
    match a {
        Argument::StringLiteral(s) => s.value.as_str(),
        Argument::TemplateLiteral(t) if t.expressions.is_empty() => t.quasis.first()?.value.cooked.as_ref()?.as_str(),
        _ => None,
    }
}

/// A number written as such, perhaps with a minus.
fn number(e: &Expression) -> Option<f64> {
    match e {
        Expression::NumericLiteral(n) => Some(n.value),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => match &u.argument {
            Expression::NumericLiteral(n) => Some(-n.value),
            _ => None,
        },
        _ => None,
    }
}

fn number_of(a: Option<&Argument>) -> Option<f64> {
    a?.as_expression().and_then(number)
}

/// What a literal is as a boolean.
fn boolean_of(a: Option<&Argument>) -> Option<bool> {
    match a?.as_expression()? {
        Expression::BooleanLiteral(b) => Some(b.value),
        Expression::NumericLiteral(n) => Some(n.value != 0.0),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => match &u.argument {
            Expression::NumericLiteral(n) => Some(n.value == 0.0),
            _ => None,
        },
        _ => None,
    }
}

/// The arguments of a method that WebIDL converts to booleans.
fn booleans(method: &str) -> std::ops::Range<usize> {
    match method {
        "depthMask" => 0..1,
        "colorMask" => 0..4,
        "sampleCoverage" => 1..2,
        "uniformMatrix2fv" | "uniformMatrix3fv" | "uniformMatrix4fv" => 1..2,
        "uniformMatrix2x3fv" | "uniformMatrix2x4fv" | "uniformMatrix3x2fv" | "uniformMatrix3x4fv" | "uniformMatrix4x2fv"
        | "uniformMatrix4x3fv" => 1..2,
        _ => 0..0,
    }
}

const FLOAT: f64 = 5126.0;

/// The calls on the context.
struct Calls<'c, 's> {
    cx: &'c Cx<'s>,
    key: Key,
    webgl2: bool,
    found: Vec<(Span, Vec<String>)>,
    triangle: Triangle,
}

impl Calls<'_, '_> {
    /// An argument that may be any of `others` too.
    fn may_be<'t>(&mut self, a: &Argument, others: impl IntoIterator<Item = &'t str>) {
        let written = self.cx.text(a.span()).to_string();
        let mut alts = vec![written];
        for o in others {
            if !alts.iter().any(|x| x == o) {
                alts.push(o.to_string());
            }
        }
        self.found.push((a.span(), alts));
    }

    fn on_context(&self, callee: &StaticMemberExpression) -> bool {
        let Expression::Identifier(o) = callee.object.without_parentheses() else { return false };
        self.cx.key(o).is_some_and(|(k, _)| k == self.key || k == Key::Global(WEBGL_WITH.to_string()))
    }

    /// Whether arguments hold an annotation's marker: they may be others than they are here. (A bare
    /// call inside `with` among them is the context's, as `g.name()` is.)
    fn held(&self, arguments: Span) -> bool {
        self.cx.text(arguments).contains("/*@")
    }

    fn call(&mut self, method: &str, args: &[Argument]) {
        // (an argument's place is known only without a spread before it)
        if args.iter().any(Argument::is_spread) {
            return;
        }
        match method {
            "bufferData" if args.len() == 3 => self.buffer_data(args),
            "vertexAttribPointer" if args.len() == 6 => self.pointer(args),
            "getExtension" if args.len() == 1 => self.extension(&args[0]),
            "enableVertexAttribArray" => self.triangle.enabled += 1,
            "enable" => {
                const CULL_FACE: f64 = 2884.0;
                self.triangle.known_enables += usize::from(number_of(args.first()).is_some_and(|n| n != CULL_FACE));
            }
            "drawArrays" if args.len() == 3 => {
                // TRIANGLES, TRIANGLE_STRIP or TRIANGLE_FAN of three. (The buffer has no more: a first
                // other than 0 draws nothing.)
                let mode = number_of(args.first());
                self.triangle.draws += usize::from([4.0, 5.0, 6.0].map(Some).contains(&mode) && number_of(args.get(2)) == Some(3.0));
            }
            _ => {
                for a in args.iter().take(booleans(method).end).skip(booleans(method).start) {
                    match boolean_of(Some(a)) {
                        Some(false) => self.may_be(a, ["0", "!1"]),
                        Some(true) => self.may_be(a, ["1", "!0"]),
                        None => {}
                    }
                }
            }
        }
    }

    fn buffer_data(&mut self, args: &[Argument]) {
        const USAGES: [&str; 9] = ["35040", "35044", "35048", "35041", "35042", "35045", "35046", "35049", "35050"];
        // (WebGL 1 has the DRAW ones)
        let usages = &USAGES[..if self.webgl2 { 9 } else { 3 }];
        if number_of(args.get(2)).is_some_and(|n| usages.iter().any(|u| u.parse() == Ok(n))) {
            self.may_be(&args[2], usages.iter().copied());
        }
        // `new Float32Array([x,y,x,y,x,y])` for ARRAY_BUFFER
        if number_of(args.first()) == Some(34962.0)
            && let Argument::NewExpression(new) = &args[1]
            && let Expression::Identifier(id) = &new.callee
            && id.name == "Float32Array"
            && self.cx.is_global(id)
            && let [Argument::ArrayExpression(a)] = new.arguments.as_slice()
            && let Some(numbers) = a.elements.iter().map(|e| e.as_expression().and_then(number)).collect::<Option<Vec<f64>>>()
            && let Ok(corners) = <[f64; 6]>::try_from(numbers)
        {
            let span = Span::new(a.elements[0].span().start, a.elements[5].span().end);
            self.triangle.corners.push((span, corners));
        }
    }

    fn pointer(&mut self, args: &[Argument]) {
        let n: Vec<Option<f64>> = args.iter().map(|a| number_of(Some(a))).collect();
        let boolean = boolean_of(args.get(3));
        if n[2] == Some(FLOAT) {
            if boolean.is_some() {
                self.may_be(&args[3], ["0", "1", "2", "3", "4", "5", "!0", "!1", "5126"]);
            }
            if let (Some(size @ 1.0..=4.0), Some(stride)) = (n[1], n[4])
                && size.fract() == 0.0
                && (stride == 0.0 || stride == size * 4.0)
            {
                self.may_be(&args[4], ["0", ["4", "8", "12", "16"][size as usize - 1]]);
                self.triangle.pointers += usize::from(size == 2.0 && boolean.is_some() && n[5] == Some(0.0));
            }
        } else {
            match boolean {
                Some(false) => self.may_be(&args[3], ["0", "!1"]),
                Some(true) => self.may_be(&args[3], ["1", "!0"]),
                None => {}
            }
        }
    }

    /// The name in either case, in any quotes.
    fn extension(&mut self, a: &Argument) {
        let Some(name) = text_of(a) else { return };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return;
        }
        let lower = name.to_ascii_lowercase();
        let first = format!("{}{}", name[..1].to_ascii_uppercase(), &lower[1..]);
        let all: Vec<String> = [name, &lower, &first].iter().flat_map(|n| ['`', '"', '\''].map(|q| format!("{q}{n}{q}"))).collect();
        self.may_be(a, all.iter().map(String::as_str));
    }
}

impl<'a> Visit<'a> for Calls<'_, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &it.callee
            && !it.optional
            && !self.held(Span::new(m.span.end, it.span.end))
            && self.on_context(m)
        {
            self.call(m.property.name.as_str(), &it.arguments);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_expression(&mut self, it: &Expression<'a>) {
        let text = match it {
            Expression::StringLiteral(s) => s.value.as_str(),
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
                t.quasis.first().and_then(|q| q.value.cooked.as_ref()).and_then(|c| c.as_str())
            }
            // a shader put together, or changed
            Expression::BinaryExpression(b) => {
                self.triangle.shaders_changed |= [&b.left, &b.right].iter().any(|e| self.cx.text(e.span()).contains("gl_Position"));
                None
            }
            Expression::StaticMemberExpression(m) => {
                self.triangle.shaders_changed |= matches!(m.object, Expression::StringLiteral(_) | Expression::TemplateLiteral(_))
                    && self.cx.text(m.object.span()).contains("gl_Position");
                None
            }
            _ => None,
        };
        self.triangle.vertex_shaders += usize::from(text.is_some_and(passes_on));
        walk::walk_expression(self, it);
    }
}

/// Whether this is a vertex shader whose only input is its position, passed on as it is.
fn passes_on(shader: &str) -> bool {
    let code = shader.trim_start();
    let code = code.strip_prefix("#version 300 es\n").unwrap_or(code);
    let mut words: Vec<String> = Vec::new();
    for c in code.chars() {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        match words.last_mut() {
            Some(w) if word(c) && w.ends_with(word) => w.push(c),
            _ => words.push(c.to_string()),
        }
    }
    words.retain(|w| !w.trim().is_empty());
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ["attribute" | "in", "vec4", p, ";", "void", "main", "(", ")", "{", "gl_Position", "=", q, rest @ ..] = words.as_slice() else {
        return false;
    };
    p == q && matches!(rest, [";", "}"])
}

/// What the script draws, as far as the one triangle goes: its corners may be others where they
/// are the script's only vertices, and nothing but the vertex shader's `gl_Position=p` sees them.
#[derive(Default)]
struct Triangle {
    corners: Vec<(Span, [f64; 6])>,
    /// vertexAttribPointer for them: two floats a corner, packed, from the start
    pointers: usize,
    enabled: usize,
    /// drawArrays of three corners
    draws: usize,
    /// calls of `enable` for something known, not CULL_FACE
    known_enables: usize,
    /// texts that are a vertex shader that passes its position on
    vertex_shaders: usize,
    shaders_changed: bool,
}

/// How often a word is in the script, in any case, also in strings and longer words.
fn count(js: &str, word: &str) -> usize {
    js.to_ascii_lowercase().matches(word).count()
}

impl Triangle {
    /// The corners' place and the others that may stand there.
    fn site(self, cx: &Cx) -> Option<(Span, Vec<String>)> {
        let [(span, corners)] = self.corners.as_slice() else { return None };
        let js = cx.js;
        // every mention of these is a call seen here, so there is one buffer with one attribute
        let known = count(js, "bufferdata") == 1
            && self.pointers == 1
            && self.enabled == 1
            && count(js, "vertexattrib") == 2
            && self.draws > 0
            && count(js, "drawarrays") == self.draws
            && count(js, ".enable(") == self.known_enables
            && self.vertex_shaders > 0
            && count(js, "gl_position") == self.vertex_shaders
            && !self.shaders_changed
            && !CORNER_WORDS.iter().any(|w| count(js, w) > 0);
        if !known || !covers(corners) {
            return None;
        }
        let mut alts = vec![cx.text(*span).to_string()];
        for t in triangles() {
            if !alts.contains(&t) {
                alts.push(t);
            }
        }
        Some((*span, alts))
    }
}

/// Whether the triangle covers the clip space's square, its edges included.
fn covers(c: &[f64; 6]) -> bool {
    let p = [(c[0], c[1]), (c[2], c[3]), (c[4], c[5])];
    let side = |a: (f64, f64), b: (f64, f64), q: (f64, f64)| (b.0 - a.0) * (q.1 - a.1) - (b.1 - a.1) * (q.0 - a.0);
    let area = side(p[0], p[1], p[2]);
    area != 0.0
        && [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
            .iter()
            .all(|&q| (0..3).all(|i| side(p[i], p[(i + 1) % 3], q) * area.signum() >= 0.0))
}

/// The triangles worth a try: numbers to 3, at most two with a minus, that repeat (three numbers
/// twice, or one three times in a row).
fn triangles() -> Vec<String> {
    let mut out = Vec::new();
    for k in 0..7usize.pow(6) {
        let v: [i32; 6] = std::array::from_fn(|i| (k / 7usize.pow(i as u32) % 7) as i32 - 3);
        let repeats = v[..3] == v[3..] || v.windows(3).any(|w| w[0] == w[1] && w[1] == w[2]);
        if repeats && v.iter().filter(|&&x| x < 0).count() <= 2 && covers(&v.map(f64::from)) {
            out.push(v.map(|x| x.to_string()).join(","));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{corners_free, covers, passes_on, triangles};

    const SETUP: &str = "g=c.getContext(`webgl`);";
    const VERTEX: &str = "s(`attribute vec4 p;void main(){gl_Position=p;}`);";
    const DRAWN: &str = "g.bufferData(34962,new Float32Array([1,1,1,-3,-3,1]),35044);g.vertexAttribPointer(0,2,5126,0,0,0);\
                         g.enableVertexAttribArray(0);g.drawArrays(4,0,3)";

    /// The places found in a script: what is there, and how many others may be.
    fn places(js: &str) -> Vec<(String, Vec<String>)> {
        let opts = SiteOptions { kinds: vec![SiteKind::Choices], free_corners: true, ..SiteOptions::default() };
        let mut out: Vec<(String, Vec<String>)> = find(js, &opts)
            .unwrap()
            .into_iter()
            .map(|s| (js[s.members[0].0..s.members[0].1].to_string(), s.site.alts))
            // (the quotes of other strings)
            .filter(|s| !(s.0.starts_with(['`', '"', '\'']) && s.1.iter().all(|a| a[1..a.len() - 1] == s.0[1..s.0.len() - 1])))
            .collect();
        for (at, alts) in &out {
            assert_eq!(at, &alts[0]);
        }
        out.sort();
        out
    }

    fn has(js: &str, at: &str) -> bool {
        places(js).iter().any(|p| p.0 == at)
    }

    fn triangle(js: &str) -> bool {
        has(js, "1,1,1,-3,-3,1")
    }

    #[test]
    fn usages_and_booleans() {
        let of = |call: &str| places(&format!("{SETUP}{call}"));
        let alts = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(of("g.bufferData(34962,x,35044)"), [("35044".to_string(), alts(&["35044", "35040", "35048"]))]);
        assert_eq!(places("g=c.getContext('webgl2');g.bufferData(34962,x,35044)")[0].1.len(), 9);
        // no usage of this version; a range of the data
        assert!(of("g.bufferData(34962,x,35045)").is_empty());
        assert!(of("g.bufferData(34962,x,u)").is_empty());
        assert!(of("g.bufferData(34962,x,35044,0)").is_empty());
        assert_eq!(of("g.depthMask(!1)"), [("!1".to_string(), alts(&["!1", "0"]))]);
        assert_eq!(of("g.uniformMatrix4fv(l,!1,m)"), [("!1".to_string(), alts(&["!1", "0"]))]);
        assert_eq!(of("g.colorMask(!0,0,x,1)").len(), 3);
        // not booleans: a number stays one, and `f` isn't the context's
        assert!(of("g.uniform1i(l,!1);f(!1);h.depthMask(!1);g.depthMask(...a,!1)").is_empty());
    }

    #[test]
    fn attribute_pointers() {
        let of = |args: &str| places(&format!("{SETUP}g.vertexAttribPointer({args})"));
        // floats: normalized is ignored, a stride of 0 is the packed one's
        assert_eq!(of("0,2,5126,!1,0,0").len(), 2);
        assert!(of("0,2,5126,!1,0,0").iter().any(|p| p.0 == "0" && p.1 == ["0", "8"]));
        assert!(of("0,3,5126,x,12,0").iter().all(|p| p.1 == ["12", "0"]));
        // another stride, another type (its boolean counts), a type not known
        assert_eq!(of("0,2,5126,!1,16,0").len(), 1);
        assert_eq!(of("0,2,5121,!1,0,0"), [("!1".to_string(), vec!["!1".to_string(), "0".to_string()])]);
        assert_eq!(of("0,2,5121,1,0,0")[0].1, ["1", "!0"]);
        assert_eq!(of("0,2,t,!1,0,0")[0].1, ["!1", "0"]);
    }

    #[test]
    fn extensions_in_either_case() {
        let p = places(&format!("{SETUP}g.getExtension('OES_texture_float')"));
        assert_eq!(p[0].1.len(), 9);
        assert!(p[0].1.iter().all(|a| a[1..a.len() - 1].eq_ignore_ascii_case("OES_texture_float")));
        assert!(places(&format!("{SETUP}g.getUniformLocation(p,'A');h.getExtension('A')")).is_empty());
    }

    /// The receiver has to be the context: set once, from getContext, and kept to itself.
    #[test]
    fn only_on_the_context() {
        let call = "g.depthMask(!1)";
        assert!(has(&format!("{SETUP}{call}"), "!1"));
        assert!(has(&format!("let g=c.getContext('webgl');{call}"), "!1"));
        assert!(has(&format!("var g;g=c.getContext('webgl');{call}"), "!1"));
        assert!(has(&format!("{SETUP}with(g)WEBGL_WITH_CONTEXT.depthMask(!1)"), "!1"));
        for js in [
            call.to_string(),
            format!("g=c.getContext('2d');{call}"),
            format!("{SETUP}g=f();{call}"),
            format!("{SETUP}g=c.getContext('webgl');{call}"),
            format!("{SETUP}function f(g){{{call}}}"),
            format!("{SETUP}g.depthMask=f;{call}"),
            format!("{SETUP}g[x]=f;{call}"),
            format!("{SETUP}for(i in g)g[i[0]]=g[i];{call}"),
            format!("{SETUP}h=g;{call}"),
            format!("{SETUP}f(g);{call}"),
            format!("{SETUP}with(o){call}"),
            format!("{SETUP}o=[c.getContext('webgl')];{call}"),
        ] {
            assert!(!has(&js, "!1"), "{js}");
        }
    }

    #[test]
    fn a_triangle_that_covers_the_screen() {
        let all = format!("{SETUP}{VERTEX}{DRAWN}");
        assert!(triangle(&all));
        // the first corner a call's undefined, a strip, two draws, blending
        assert!(triangle(&all.replace("(4,0,3)", "(5,g.uniform1f(l,t),3);g.drawArrays(4,0,3);g.enable(3042)")));
        // the same calls bare, inside `with`
        let bare = format!("{SETUP}{VERTEX}with(g){{{}}}", DRAWN.replace("g.", "WEBGL_WITH_CONTEXT."));
        assert!(triangle(&bare));
        let first = "(4,WEBGL_WITH_CONTEXT.uniform1f(WEBGL_WITH_CONTEXT.getUniformLocation(p,`t`),t),3)";
        assert!(triangle(&bare.replace("(4,0,3)", first)));
        assert!(!triangle(&bare.replace("(4,0,3)", &first.replace(",3)", ",6)"))));
        assert!(!triangle(&bare.replace("with(g)", "with(o)").replace("(4,0,3)", first)));
        assert!(!triangle(&bare.replace("(4,0,3)", "(4,/*@0.0@*/0/*@0.1@*/,3)")));
        let refused = [
            // read, drawn or changed otherwise
            all.replace("35044)", "35044);g.bufferSubData(34962,0,x)"),
            all.replace("(4,0,3)", "(4,0,3);g.drawArrays(1,0,2)"),
            all.replace("(4,0,3)", "(4,0,n)"),
            all.replace("(4,0,3)", "(4,0,3);g.drawElements(4,3,5121,0)"),
            all.replace("35044)", "35044);g.bufferData(34962,x,35044)"),
            all.replace("(0,2,5126,0,0,0)", "(0,3,5126,0,0,0)"),
            all.replace("(0,2,5126,0,0,0)", "(0,2,5126,0,16,0)"),
            all.replace("(0,2,5126,0,0,0)", "(0,2,5126,0,0,4)"),
            all.replace("g.enableV", "g.vertexAttrib1f(1,1);g.enableV"),
            // the winding, the edges
            format!("{all};g.enable(2884)"),
            format!("{all};g.enable(x)"),
            format!("{all};g.frontFace(2304)"),
            format!("{all};g.getExtension('WEBGL_polygon_mode')"),
            // the vertex shader
            all.replace("gl_Position=p;", "gl_Position=p*.5;"),
            all.replace("gl_Position=p;", "gl_Position=p;v=p;"),
            all.replace("attribute vec4 p;", "attribute vec4 p;varying vec4 v;"),
            all.replace("s(`", "s(d+`"),
            all.replace("}`)", "}`.replace(`=p`,`=p*p`))"),
            all.replace(VERTEX, ""),
            // not a triangle over the screen, not these numbers
            all.replace("-3,-3", "-2,-3"),
            all.replace("[1,1,1,", "[1,1,x,"),
            all.replace("Float32", "Int8"),
        ];
        for js in refused {
            assert!(js != all);
            let p = places(&js);
            assert!(!p.iter().any(|p| p.1.len() > 9), "{js}: {p:?}");
        }
        let opts = SiteOptions { kinds: vec![SiteKind::Choices], ..SiteOptions::default() };
        assert!(find(&all, &opts).unwrap().iter().all(|s| s.site.alts.len() <= 9));
    }

    #[test]
    fn shaders_that_see_no_corners() {
        assert!(corners_free(["void main(){gl_FragColor=gl_FragCoord.xyxy;}"].into_iter()));
        assert!(!corners_free(["void main(){}", "bool f(){return gl_FrontFacing;}"].into_iter()));
        assert!(!corners_free(["#define p q"].into_iter()));
        assert!(passes_on("attribute vec4 p;void main(){gl_Position=p;}"));
        assert!(passes_on("#version 300 es\nin vec4 pos ; void main() { gl_Position = pos; }"));
        for no in [
            "attribute vec2 p;void main(){gl_Position=vec4(p,0,1);}",
            "attribute vec4 p;void main(){gl_Position=q;}",
            "attribute vec4 p;void main(){gl_Position=p;}void f(){}",
            "attribute vec4 p;uniform vec4 q;void main(){gl_Position=p;}",
        ] {
            assert!(!passes_on(no), "{no}");
        }
    }

    #[test]
    fn every_triangle_covers() {
        let all = triangles();
        assert!(all.len() > 9 && all.contains(&"1,1,-3,1,1,-3".to_string()), "{all:?}");
        // samples of the square, edges and corners too, are in each
        for t in &all {
            let c: Vec<f64> = t.split(',').map(|x| x.parse().unwrap()).collect();
            let (x, y) = (|i: usize| c[2 * i], |i: usize| c[2 * i + 1]);
            let area = (x(1) - x(0)) * (y(2) - y(0)) - (x(2) - x(0)) * (y(1) - y(0));
            for k in 0..81 {
                let (px, py) = ((k % 9) as f64 / 4.0 - 1.0, (k / 9) as f64 / 4.0 - 1.0);
                let a = ((x(1) - px) * (y(2) - py) - (x(2) - px) * (y(1) - py)) / area;
                let b = ((x(2) - px) * (y(0) - py) - (x(0) - px) * (y(2) - py)) / area;
                assert!(a >= -1e-12 && b >= -1e-12 && a + b <= 1.0 + 1e-12, "{t} at {px},{py}");
            }
        }
        assert!(!covers(&[1.0, 1.0, 1.0, -2.0, -3.0, 1.0]) && !covers(&[0.0; 6]));
    }
}
