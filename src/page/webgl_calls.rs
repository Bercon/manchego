//! The annotations that stand for a whole WebGL call (`/*@WEBGL_BUFFER_DATA*/`): the call is written here,
//! and the search picks its arguments among those that do the same (js_sites/webgl_arguments.rs).
//!
//! The call goes through the build on the context, `g.name(..)`, or as `WEBGL_WITH.name(..)` inside
//! `with (g)`, with WEBGL_ANNOTATED as one more argument, which comes off with WEBGL_WITH
//! (drop_webgl_with).
//!
//! A call written out that an annotation could stand for is an error.

use super::WEBGL_WITH;
use crate::glsl::parse::Result;
use oxc::allocator::Allocator;
use oxc::ast::ast::*;
use oxc::ast_visit::{Visit, walk};
use oxc::parser::Parser;
use oxc::span::SourceType;

/// The last argument of a call an annotation stands for.
pub const WEBGL_ANNOTATED: &str = "WEBGL_ANNOTATED";

/// The context of such a call until place_webgl_calls.
const PLACE: &str = "WEBGL_ANNOTATED_CONTEXT";

const METHODS: [&str; 3] = ["bufferData", "vertexAttribPointer", "getExtension"];

/// The call an annotation stands for, or what is wrong with it; None: no annotation of a call.
pub fn webgl_call(word: &str, arg: &str) -> Option<Result<String>> {
    let call = match word {
        "WEBGL_BUFFER_DATA" => "bufferData(34962,new Float32Array([1,1,1,-3,-3,1]),35044",
        "WEBGL_VERTEX_ATTRIB_POINTER" => "vertexAttribPointer(0,2,5126,0,0,0",
        "WEBGL_GET_EXTENSION" => {
            return Some(if extension_name(arg) {
                Ok(format!("{PLACE}.getExtension(`{arg}`,{WEBGL_ANNOTATED})"))
            } else {
                Err("write /*@WEBGL_GET_EXTENSION OES_texture_float*/, the extension's name after it".into())
            });
        }
        _ => return None,
    };
    Some(if arg.is_empty() { Ok(format!("{PLACE}.{call},{WEBGL_ANNOTATED})")) } else { Err("takes nothing after it".into()) })
}

fn extension_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The script with those calls on the context: bare (WEBGL_WITH) inside `with (context)`. An error for a
/// call written out that needs its annotation, except in the debug page. context: empty with WebGPU.
pub fn place_webgl_calls(js: &str, context: &str, debug: bool) -> Result<String> {
    let annotated = js.contains(PLACE);
    if context.is_empty() {
        return if annotated { Err("the script has a /*@WEBGL_...*/ annotation, and api is webgpu".into()) } else { Ok(js.to_string()) };
    }
    if !annotated && (debug || !METHODS.iter().any(|m| js.contains(m))) {
        return Ok(js.to_string());
    }
    // (groups inside expressions parse only as calls)
    let parsed_js = crate::annotations::to_alt_calls(js)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &parsed_js, SourceType::script()).parse();
    if parsed.diagnostics.has_errors() {
        return Err(format!("the script doesn't parse: {:?}", parsed.diagnostics.first()));
    }
    let mut calls = Calls { context, with: 0, bare: Vec::new(), missing: None };
    calls.visit_program(&parsed.program);
    if let (Some((method, annotation)), false) = (calls.missing, debug) {
        return Err(format!(
            "the script has a call of {method} whose arguments the search would pick: write {annotation} in its place, the whole call \
             (docs/ANNOTATIONS.md)"
        ));
    }
    let parts: Vec<&str> = js.split(PLACE).collect();
    if parts.len() != calls.bare.len() + 1 {
        return Err("a /*@WEBGL_...*/ annotation is no statement or expression of the script (is it in a string?)".into());
    }
    let mut out = parts[0].to_string();
    for (bare, part) in calls.bare.iter().zip(&parts[1..]) {
        out.push_str(if *bare { WEBGL_WITH } else { context });
        out.push_str(part);
    }
    Ok(out)
}

struct Calls<'c> {
    context: &'c str,
    with: usize,
    /// the annotated calls in the order they are written: whether each is inside `with (context)`
    bare: Vec<bool>,
    /// a method called without the annotation it needs, and that
    missing: Option<(&'static str, String)>,
}

/// A number written as such, perhaps with a minus.
fn number(e: &Expression) -> Option<f64> {
    match e.without_parentheses() {
        Expression::NumericLiteral(n) => Some(n.value),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => number(&u.argument).map(|n| -n),
        _ => None,
    }
}

/// Whether an argument is this constant, as a number or as `g.NAME`.
fn is_constant(a: &Argument, value: f64, name: &str) -> bool {
    match a.as_expression().map(|e| e.without_parentheses()) {
        Some(Expression::StaticMemberExpression(m)) => m.property.name == name,
        Some(e) => number(e) == Some(value),
        None => false,
    }
}

/// The annotation that stands for this call: none where its arguments aren't those it has.
fn annotation(method: &str, args: &[Argument]) -> Option<(&'static str, String)> {
    let is = |k: usize, values: &[f64]| args[k].as_expression().and_then(number).is_some_and(|n| values.contains(&n));
    match (method, args) {
        ("bufferData", [target, Argument::NewExpression(new), _]) => {
            let Expression::Identifier(id) = &new.callee else { return None };
            let [Argument::ArrayExpression(a)] = new.arguments.as_slice() else { return None };
            let numbers: Option<Vec<f64>> = a.elements.iter().map(|e| e.as_expression().and_then(number)).collect();
            let corners = <[f64; 6]>::try_from(numbers?).ok()?;
            let ours = is_constant(target, 34962.0, "ARRAY_BUFFER") && id.name == "Float32Array" && crate::js_sites::covers(&corners);
            ours.then(|| (METHODS[0], "/*@WEBGL_BUFFER_DATA*/".into()))
        }
        ("vertexAttribPointer", [_, _, kind, _, _, _]) => {
            let ours = is(0, &[0.0]) && is(1, &[2.0]) && is_constant(kind, 5126.0, "FLOAT") && is(4, &[0.0, 8.0]) && is(5, &[0.0]);
            ours.then(|| (METHODS[1], "/*@WEBGL_VERTEX_ATTRIB_POINTER*/".into()))
        }
        ("getExtension", [name]) => {
            let name = match name {
                Argument::StringLiteral(s) => s.value.as_str()?,
                Argument::TemplateLiteral(t) if t.expressions.is_empty() => t.quasis.first()?.value.cooked.as_ref()?.as_str()?,
                _ => return None,
            };
            extension_name(name).then(|| (METHODS[2], format!("/*@WEBGL_GET_EXTENSION {name}*/")))
        }
        _ => None,
    }
}

impl<'a> Visit<'a> for Calls<'_> {
    fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
        self.visit_expression(&it.object);
        let ours = matches!(it.object.without_parentheses(), Expression::Identifier(id) if id.name == self.context);
        self.with += usize::from(ours);
        self.visit_statement(&it.body);
        self.with -= usize::from(ours);
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if it.name == PLACE {
            self.bare.push(self.with > 0);
        }
        walk::walk_identifier_reference(self, it);
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let method = match it.callee.without_parentheses() {
            Expression::StaticMemberExpression(m) => match m.object.without_parentheses() {
                Expression::Identifier(o) if o.name == self.context || o.name == WEBGL_WITH => m.property.name.as_str(),
                _ => "",
            },
            Expression::Identifier(id) if self.with > 0 => id.name.as_str(),
            _ => "",
        };
        if self.missing.is_none() {
            self.missing = annotation(method, &it.arguments);
        }
        walk::walk_call_expression(self, it);
    }
}

#[cfg(test)]
mod tests {
    use super::super::drop_webgl_with;
    use super::*;

    fn of(js: &str) -> Result<String> {
        let js = crate::annotations::block_annotations(js, "t").unwrap().0;
        place_webgl_calls(&js, "g", false).map(|js| drop_webgl_with(&js))
    }

    #[test]
    fn calls_go_on_the_context_or_bare() {
        assert_eq!(
            of("/*@WEBGL_GET_EXTENSION A_b*/\nwith(g){f=()=>{/*@WEBGL_VERTEX_ATTRIB_POINTER*/}}with(o)/*@WEBGL_BUFFER_DATA*/").unwrap(),
            "g.getExtension(`A_b`);\nwith(g){f=()=>{vertexAttribPointer(0,2,5126,0,0,0)}}\
             with(o)g.bufferData(34962,new Float32Array([1,1,1,-3,-3,1]),35044);"
        );
        assert!(of("a=`/*@WEBGL_BUFFER_DATA*/`").unwrap_err().contains("in a string"));
        let js = crate::annotations::block_annotations("/*@WEBGL_BUFFER_DATA*/", "t").unwrap().0;
        assert!(place_webgl_calls(&js, "", false).unwrap_err().contains("webgpu"));
    }

    /// A call that an annotation stands for has to be one; others are the author's.
    #[test]
    fn calls_that_need_their_annotation() {
        for (js, annotation) in [
            ("g.bufferData(34962,new Float32Array([1,1,1,-3,-3,1]),35044)", "/*@WEBGL_BUFFER_DATA*/"),
            ("with(g)/*@WEBGL*/.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW)", "/*@WEBGL_BUFFER_DATA*/"),
            ("with(g){vertexAttribPointer(0,2,g.FLOAT,false,0,0)}", "/*@WEBGL_VERTEX_ATTRIB_POINTER*/"),
            ("x=g.getExtension('OES_texture_float')", "/*@WEBGL_GET_EXTENSION OES_texture_float*/"),
        ] {
            assert!(of(js).is_err_and(|e| e.contains(annotation)), "{js}");
            let text = crate::annotations::block_annotations(js, "t").unwrap().0;
            assert_eq!(place_webgl_calls(&text, "g", true).unwrap(), text);
            assert!(place_webgl_calls(&text, "", false).is_ok());
        }
        for js in [
            "g.bufferData(34962,x,35044);g.bufferData(34963,new Uint16Array([0,1,2]),35044)",
            "g.bufferData(34962,new Float32Array([0,0,1,0,0,1]),35044)",
            "g.vertexAttribPointer(1,2,5126,0,0,0);g.vertexAttribPointer(0,2,5126,0,16,8);g.vertexAttribPointer(0,3,5126,0,0,0)",
            "g.getExtension(e);h.getExtension('A');getExtension('A')",
        ] {
            assert_eq!(of(js).unwrap(), js);
        }
    }
}
