//! The script's groups on their way through Oxc: expression groups as calls, the other markers as
//! `debugger;` statements, and both back.

use super::marker;
use crate::glsl::parse::Result;
use std::collections::HashMap;

/// The call an expression group is while the script is parsed (to_alt_calls).
pub const ALT_CALL: &str = "__MGALT__";

/// For Oxc: expression groups as calls (to_alt_calls), and each other marker becomes
/// `;debugger;`; returns those markers in order. An error if the script has its own `debugger`.
pub fn to_debugger(js: &str) -> Result<(String, Vec<String>)> {
    if !js.contains("/*@") {
        return Ok((js.to_string(), Vec::new()));
    }
    if has_word(js, "debugger") {
        return Err("annotations: the script has a debugger statement, which the minifier's markers use".into());
    }
    let js = to_alt_calls(js)?;
    let mut out = String::with_capacity(js.len());
    let mut ids = Vec::new();
    let mut rest = js.as_str();
    while let Some(k) = rest.find("/*@") {
        let end = rest[k..].find("@*/").ok_or("annotations: an unfinished marker")? + k + 3;
        out.push_str(&rest[..k]);
        out.push_str(";debugger;");
        ids.push(rest[k..end].to_string());
        rest = &rest[end..];
    }
    out.push_str(rest);
    Ok((out, ids))
}

/// The script's groups inside expressions (the first marker right after `=`, `(`, `,`, an
/// operator or `return`) as calls, `__MGALT__(g,(member),(member))`, so that the script parses
/// (markers between two members don't): Oxc and the build's other passes treat each member as
/// an expression of its own. from_alt_calls makes them markers again. The other markers stay.
pub fn to_alt_calls(js: &str) -> Result<String> {
    if !js.contains("/*@") {
        return Ok(js.to_string());
    }
    // the markers: (start, end, group and index)
    let mut marks = Vec::new();
    let mut from = 0;
    while let Some(k) = js[from..].find("/*@") {
        let at = from + k;
        let end = js[at..].find("@*/").ok_or("annotations: an unfinished marker")? + at + 3;
        let gi = js[at + 3..end - 3].split_once('.').and_then(|(g, i)| Some((g.parse::<usize>().ok()?, i.parse::<usize>().ok()?)));
        marks.push((at, end, gi));
        from = end;
    }
    let mut last: HashMap<usize, usize> = HashMap::new();
    for &(_, _, gi) in &marks {
        if let Some((g, i)) = gi {
            let n = last.entry(g).or_insert(0);
            *n = (*n).max(i);
        }
    }
    let expression: std::collections::HashSet<usize> = marks
        .iter()
        .filter_map(|&(at, _, gi)| gi.filter(|&(g, i)| i == 0 && last[&g] >= 2 && in_expression(&js[..at])).map(|(g, _)| g))
        .collect();
    if expression.is_empty() {
        return Ok(js.to_string());
    }
    let mut out = String::with_capacity(js.len());
    let mut pos = 0;
    for &(at, end, gi) in &marks {
        let Some((g, i)) = gi.filter(|(g, _)| expression.contains(g)) else { continue };
        out.push_str(&js[pos..at]);
        pos = end;
        if i == 0 {
            out.push_str(&format!("{ALT_CALL}({g},("));
        } else if i < last[&g] {
            out.push_str("),(");
        } else {
            out.push_str("))");
        }
    }
    out.push_str(&js[pos..]);
    Ok(out)
}

/// Each annotation group's code in the script, first marker to last: (start, end). Its members may trade
/// places or be left out.
pub fn group_spans(js: &str) -> Vec<(u32, u32)> {
    let mut spans: HashMap<&str, (u32, u32)> = HashMap::new();
    for (at, _) in js.match_indices("/*@") {
        if let Some((group, _)) = js[at + 3..].split_once('.').filter(|(g, _)| g.parse::<usize>().is_ok()) {
            spans.entry(group).or_insert((at as u32, at as u32)).1 = at as u32;
        }
    }
    spans.into_values().collect()
}

/// Whether code right after `before` is inside an expression: after an operator, `=`, `(`, `[`,
/// `,`, `?` or a keyword that takes an expression (comments, markers and space skipped).
pub(super) fn in_expression(before: &str) -> bool {
    let mut b = before;
    loop {
        b = b.trim_end();
        if b.ends_with("*/") {
            match b.rfind("/*") {
                Some(k) => b = &b[..k],
                None => return false,
            }
            continue;
        }
        let line = b.rfind('\n').map_or(0, |k| k + 1);
        if let Some(k) = b[line..].find("//") {
            b = &b[..line + k];
            continue;
        }
        break;
    }
    let Some(c) = b.chars().last() else { return false };
    if "=([,?+-*/%&|^!~<>".contains(c) {
        return true;
    }
    let word: String =
        b.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect::<Vec<_>>().into_iter().rev().collect();
    matches!(word.as_str(), "return" | "typeof" | "void" | "in" | "of" | "new" | "delete" | "await" | "yield" | "instanceof")
}

/// After Oxc: the `debugger` statements back to their markers, in order (the expression groups
/// stay calls: from_alt_calls).
pub fn from_debugger(js: &str, ids: &[String]) -> Result<String> {
    if ids.is_empty() {
        return Ok(js.to_string());
    }
    let stmt: Vec<&String> = ids.iter().collect();
    let mut out = String::with_capacity(js.len());
    let mut rest = js;
    let mut n = 0;
    while let Some(k) = find_word(rest, "debugger") {
        out.push_str(&rest[..k]);
        let id = stmt.get(n).ok_or("annotations: the minifier added debugger statements")?;
        out.push_str(id);
        n += 1;
        rest = &rest[k + "debugger".len()..];
    }
    out.push_str(rest);
    if n != stmt.len() {
        return Err(format!("annotations: the minifier dropped {} of the markers (a group in dead code?)", stmt.len() - n));
    }
    Ok(out)
}

/// The expression groups' calls (to_alt_calls) back to their markers. A member keeps
/// parentheses where the code around would read it otherwise.
pub fn from_alt_calls(js: &str) -> Result<String> {
    if !js.contains(ALT_CALL) {
        return Ok(js.to_string());
    }
    use oxc::allocator::Allocator;
    use oxc::ast::ast::*;
    use oxc::ast_visit::{Visit, walk};
    use oxc::span::{GetSpan, SourceType};

    #[derive(Default)]
    struct Calls {
        /// (start, end, group, members: (start, end, needs parentheses where any expression
        /// may stand, needs them elsewhere))
        calls: Vec<(u32, u32, usize, Vec<(u32, u32, bool, bool)>)>,
        /// where any expression but a sequence may stand
        open: std::collections::HashSet<(u32, u32)>,
    }
    fn span(e: &Expression) -> (u32, u32) {
        (e.span().start, e.span().end)
    }
    impl<'a> Visit<'a> for Calls {
        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            if let Expression::Identifier(id) = &it.callee
                && id.name == ALT_CALL
                && let Some(Argument::NumericLiteral(g)) = it.arguments.first()
            {
                let members = it.arguments[1..]
                    .iter()
                    .filter_map(|a| a.as_expression())
                    .map(|a| {
                        // a member as written: `(a+b)` stands for `a+b`, comments in it kept
                        let (e, inside) = match a {
                            Expression::ParenthesizedExpression(p) => (&p.expression, 1),
                            e => (e, 0),
                        };
                        let simple = matches!(
                            e,
                            Expression::Identifier(_)
                                | Expression::NumericLiteral(_)
                                | Expression::StringLiteral(_)
                                | Expression::BooleanLiteral(_)
                                | Expression::NullLiteral(_)
                                | Expression::TemplateLiteral(_)
                                | Expression::StaticMemberExpression(_)
                                | Expression::ComputedMemberExpression(_)
                                | Expression::CallExpression(_)
                                | Expression::ParenthesizedExpression(_)
                                | Expression::ArrayExpression(_)
                                | Expression::ThisExpression(_)
                        );
                        (a.span().start + inside, a.span().end - inside, matches!(e, Expression::SequenceExpression(_)), !simple)
                    })
                    .collect();
                self.calls.push((it.span.start, it.span.end, g.value as usize, members));
            }
            for a in &it.arguments {
                if let Some(e) = a.as_expression() {
                    self.open.insert(span(e));
                }
            }
            walk::walk_call_expression(self, it);
        }
        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            if let Some(e) = &it.init {
                self.open.insert(span(e));
            }
            walk::walk_variable_declarator(self, it);
        }
        fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
            self.open.insert(span(&it.right));
            walk::walk_assignment_expression(self, it);
        }
        fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
            if let Some(e) = &it.argument {
                self.open.insert(span(e));
            }
            walk::walk_return_statement(self, it);
        }
        fn visit_parenthesized_expression(&mut self, it: &ParenthesizedExpression<'a>) {
            self.open.insert(span(&it.expression));
            walk::walk_parenthesized_expression(self, it);
        }
        fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
            self.open.insert(span(&it.consequent));
            self.open.insert(span(&it.alternate));
            walk::walk_conditional_expression(self, it);
        }
    }

    let allocator = Allocator::default();
    let parsed = oxc::parser::Parser::new(&allocator, js, SourceType::script()).parse();
    if parsed.diagnostics.has_errors() {
        return Err(format!("annotations: the minified script doesn't parse: {:?}", parsed.diagnostics.first()));
    }
    let mut c = Calls::default();
    c.visit_program(&parsed.program);
    c.calls.sort_by_key(|c| c.0);
    let mut seen = std::collections::HashSet::new();
    for call in &c.calls {
        if !seen.insert(call.2) {
            return Err(format!("annotations: the minifier copied the expression group {}", call.2));
        }
    }
    // js[a..b] with the calls in it as markers (one parse: markers between members don't parse)
    fn render(js: &str, a: u32, b: u32, c: &Calls, out: &mut String) {
        let mut pos = a;
        for (start, end, g, members) in &c.calls {
            if *start < pos || *end > b {
                continue;
            }
            out.push_str(&js[pos as usize..*start as usize]);
            let open = c.open.contains(&(*start, *end));
            for (i, &(ma, mb, seq, other)) in members.iter().enumerate() {
                out.push_str(&marker(*g, i));
                let paren = (open && seq) || (!open && other);
                if paren {
                    out.push('(');
                }
                render(js, ma, mb, c, out);
                if paren {
                    out.push(')');
                }
            }
            out.push_str(&marker(*g, members.len()));
            pos = *end;
        }
        out.push_str(&js[pos as usize..b as usize]);
    }
    let mut out = String::with_capacity(js.len());
    render(js, 0, js.len() as u32, &c, &mut out);
    Ok(out)
}

fn find_word(s: &str, w: &str) -> Option<usize> {
    let b = s.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let mut from = 0;
    while let Some(k) = s[from..].find(w) {
        let at = from + k;
        let end = at + w.len();
        if (at == 0 || !ident(b[at - 1])) && (end == b.len() || !ident(b[end])) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

fn has_word(s: &str, w: &str) -> bool {
    find_word(s, w).is_some()
}
