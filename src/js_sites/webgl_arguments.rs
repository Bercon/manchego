//! Arguments of WebGL calls that may be written otherwise for the same result, each a choice of
//! the search.
//!
//! In the calls the author's annotations stand for (page/webgl_calls.rs):
//!
//! - `/*@WEBGL_BUFFER_DATA*/`: the usage, a hint, any of the constants the context's version has, and
//!   the corners, any triangle that covers the screen;
//! - `/*@WEBGL_VERTEX_ATTRIB_POINTER*/`: `normalized`, which floats ignore, and the stride, `0` or the
//!   packed attribute's size;
//! - `/*@WEBGL_GET_EXTENSION name*/`: the name, which is compared without regard to case.
//!
//! In every call on the context, a boolean's spelling: WebIDL converts the argument, so `0` is `!1` and
//! `1` is `!0`. The context is the variable the script sets once, from `getContext`, and uses for
//! nothing but its members and `with` (aliases::WEBGL_WITH stands for it in there).

use super::{Cx, Key};
use crate::page::{ALIAS_SENTINELS, WEBGL_ANNOTATED, WEBGL_WITH};
use oxc::ast::ast::*;
use oxc::ast_visit::{Visit, walk};
use oxc::span::{GetSpan, Span};

/// The WebGL context, where the script shows that a variable is that and nothing else: set once, and
/// used for nothing but its members and `with`.
pub(super) fn context(program: &Program, cx: &Cx) -> Option<Key> {
    let mut c = Context { cx, key: None, writes: Vec::new(), made: 0 };
    c.visit_program(program);
    let key = c.key.clone()?;
    let mut uses = Uses { cx, key: &key, escapes: c.made != 1 };
    uses.visit_program(program);
    let proven = !uses.escapes && c.writes.iter().filter(|w| **w == key).count() == 1;
    proven.then_some(key)
}

/// The places in the script (what stands there first) and what each may be written as.
pub(super) fn find(program: &Program, cx: &Cx, webgl2: bool) -> Vec<(Span, Vec<String>)> {
    let mut calls = Calls { cx, key: context(program, cx), webgl2, found: Vec::new(), corners: Vec::new() };
    calls.visit_program(program);
    calls.found.append(&mut calls.corners);
    calls.found
}

/// The WebGL context: the variable of the script's one WebGL `getContext`.
struct Context<'c, 's> {
    cx: &'c Cx<'s>,
    key: Option<Key>,
    /// every variable written, as often as it is
    writes: Vec<Key>,
    /// how often the script makes one
    made: usize,
}

impl Context<'_, '_> {
    /// Whether an expression makes a context.
    fn makes(e: &Expression) -> bool {
        let Expression::CallExpression(call) = e.without_parentheses() else { return false };
        let Expression::StaticMemberExpression(m) = &call.callee else { return false };
        m.property.name == "getContext"
            && matches!(call.arguments.first().and_then(text_of), Some("webgl" | "experimental-webgl" | "webgl2"))
    }

    /// A variable set to `value`: the context, if that makes one.
    fn set(&mut self, key: Option<Key>, value: &Expression) {
        if key.is_some() && Self::makes(value) {
            self.key = key;
        }
    }
}

impl<'a> Visit<'a> for Context<'_, '_> {
    fn visit_expression(&mut self, it: &Expression<'a>) {
        self.made += usize::from(!matches!(it, Expression::ParenthesizedExpression(_)) && Self::makes(it));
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
        "vertexAttribPointer" => 3..4,
        "uniformMatrix2fv" | "uniformMatrix3fv" | "uniformMatrix4fv" => 1..2,
        "uniformMatrix2x3fv" | "uniformMatrix2x4fv" | "uniformMatrix3x2fv" | "uniformMatrix3x4fv" | "uniformMatrix4x2fv"
        | "uniformMatrix4x3fv" => 1..2,
        _ => 0..0,
    }
}

/// The calls on the context.
struct Calls<'c, 's> {
    cx: &'c Cx<'s>,
    key: Option<Key>,
    webgl2: bool,
    found: Vec<(Span, Vec<String>)>,
    /// the corners' places, after all others
    corners: Vec<(Span, Vec<String>)>,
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
        self.key.is_some() && self.cx.key(o).is_some_and(|(k, _)| Some(&k) == self.key.as_ref() || k == Key::Global(WEBGL_WITH.to_string()))
    }

    /// Whether arguments hold an annotation's marker: they may be others than they are here. (A bare
    /// call inside `with` among them is the context's, as `g.name()` is.)
    fn held(&self, arguments: Span) -> bool {
        self.cx.text(arguments).contains("/*@")
    }

    /// A boolean's other spelling.
    fn call(&mut self, method: &str, args: &[Argument]) {
        // (an argument's place is known only without a spread before it)
        if args.iter().any(Argument::is_spread) {
            return;
        }
        for a in args.iter().take(booleans(method).end).skip(booleans(method).start) {
            match boolean_of(Some(a)) {
                Some(false) => self.may_be(a, ["0", "!1"]),
                Some(true) => self.may_be(a, ["1", "!0"]),
                None => {}
            }
        }
    }

    /// A call that an annotation stands for, as page::webgl_call writes it.
    fn annotated(&mut self, args: &[Argument]) {
        const USAGES: [&str; 9] = ["35044", "35040", "35048", "35041", "35042", "35045", "35046", "35049", "35050"];
        match args {
            [name] => self.extension(name),
            [_, data, usage] => {
                // (WebGL 1 has the DRAW ones)
                self.may_be(usage, USAGES[..if self.webgl2 { 9 } else { 3 }].iter().copied());
                if let Argument::NewExpression(new) = data
                    && let [Argument::ArrayExpression(a)] = new.arguments.as_slice()
                    && let (Some(first), Some(last)) = (a.elements.first(), a.elements.last())
                {
                    let span = Span::new(first.span().start, last.span().end);
                    let written = self.cx.text(span).to_string();
                    let others = triangles().into_iter().filter(|t| *t != written).collect::<Vec<_>>();
                    let alts = [vec![written], others].concat();
                    self.corners.push((span, alts));
                }
            }
            [_, _, _, normalized, stride, _] => {
                self.may_be(normalized, ["0", "1", "2", "3", "4", "5", "!0", "!1", "5126"]);
                self.may_be(stride, ["0", "8"]);
            }
            _ => {}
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
        {
            match it.arguments.as_slice() {
                [args @ .., Argument::Identifier(mark)] if mark.name == WEBGL_ANNOTATED => self.annotated(args),
                args if self.on_context(m) => self.call(m.property.name.as_str(), args),
                _ => {}
            }
        }
        walk::walk_call_expression(self, it);
    }
}

/// Whether the triangle covers the clip space's square, its edges included.
pub fn covers(c: &[f64; 6]) -> bool {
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
    use super::{covers, triangles};

    const SETUP: &str = "g=c.getContext(`webgl`);";
    /// The places found in a script: what is there, and how many others may be.
    fn places(js: &str) -> Vec<(String, Vec<String>)> {
        let opts = SiteOptions { kinds: vec![SiteKind::Choices], ..SiteOptions::default() };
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

    /// The annotated calls' choices.
    fn annotated(js: &str, webgl2: bool) -> Vec<(String, Vec<String>)> {
        let js = crate::annotations::block_annotations(js, "t").unwrap().0;
        let js = crate::page::place_webgl_calls(&js, "g", false).unwrap();
        let opts = SiteOptions { kinds: vec![SiteKind::Choices], webgl2, ..SiteOptions::default() };
        let sites = find(&js, &opts).unwrap();
        sites.into_iter().map(|s| (js[s.members[0].0..s.members[0].1].to_string(), s.site.alts)).collect()
    }

    #[test]
    fn booleans_in_either_spelling() {
        let of = |call: &str| places(&format!("{SETUP}{call}"));
        let alts = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(of("g.depthMask(!1)"), [("!1".to_string(), alts(&["!1", "0"]))]);
        assert_eq!(of("g.uniformMatrix4fv(l,!1,m)"), [("!1".to_string(), alts(&["!1", "0"]))]);
        assert_eq!(of("g.vertexAttribPointer(0,2,5121,1,0,0)"), [("1".to_string(), alts(&["1", "!0"]))]);
        assert_eq!(of("g.colorMask(!0,0,x,1)").len(), 3);
        // not booleans: a number stays one, and `f` isn't the context's
        assert!(of("g.uniform1i(l,!1);f(!1);h.depthMask(!1);g.depthMask(...a,!1)").is_empty());
    }

    /// Nothing but a boolean's spelling changes in a call written out.
    #[test]
    fn calls_written_out_stay() {
        let js = "g.bufferData(34962,new Float32Array([1,1,1,-3,-3,1]),35044);g.getExtension(e);g.vertexAttribPointer(0,2,5126,0,0,0)";
        assert_eq!(places(&format!("{SETUP}{js}")), [("0".to_string(), vec!["0".to_string(), "!1".to_string()])]);
    }

    #[test]
    fn annotated_calls() {
        let buffer = annotated("/*@WEBGL_BUFFER_DATA*/", false);
        assert_eq!(buffer[0], ("35044".to_string(), ["35044", "35040", "35048"].map(String::from).to_vec()));
        assert_eq!(
            (buffer[1].0.as_str(), buffer[1].1.len()),
            ("1,1,1,-3,-3,1", triangles().len() + usize::from(!triangles().contains(&buffer[1].0)))
        );
        assert_eq!(annotated("/*@WEBGL_BUFFER_DATA*/", true)[0].1.len(), 9);
        let pointer = annotated("with(g){/*@WEBGL_VERTEX_ATTRIB_POINTER*/}", false);
        assert_eq!(pointer.iter().map(|p| p.1.len()).collect::<Vec<_>>(), [9, 2]);
        let name = annotated("/*@WEBGL_GET_EXTENSION OES_texture_float*/", false);
        assert_eq!((name.len(), name[0].1.len()), (1, 9));
        assert!(name[0].1.iter().all(|a| a[1..a.len() - 1].eq_ignore_ascii_case("OES_texture_float")));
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
