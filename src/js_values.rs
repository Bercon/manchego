//! The template literals of a script whose text the minifier may calculate with. Oxc gets a
//! placeholder for each (js::minify), and folds what it knows: a length, a number, a comparison.

use oxc::ast::ast::*;
use oxc::ast_visit::{Visit, walk};
use oxc::span::GetSpan;
use oxc::syntax::scope::ScopeFlags;
use std::collections::{HashMap, HashSet};

/// Where a value may come from: the templates (where they start) and the names.
#[derive(Default)]
struct Sources {
    templates: Vec<u32>,
    names: Vec<String>,
}

impl<'a> Visit<'a> for Sources {
    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        if it.expressions.is_empty() {
            self.templates.push(it.span.start);
        }
        walk::walk_template_literal(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.names.push(it.name.to_string());
    }

    // (a function's own values are no part of the expression's)
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
}

#[derive(Default)]
struct Values {
    /// what is calculated with
    used: Sources,
    /// per name, what it is given anywhere
    given: HashMap<String, Sources>,
}

/// The functions and the strings' methods whose calls may be worked out ahead.
const FUNCTIONS: &[&str] = &[
    "Number", "String", "Boolean", "BigInt", "parseInt", "parseFloat", "isNaN", "isFinite", "encodeURI", "encodeURIComponent", "decodeURI",
    "decodeURIComponent", "RegExp",
];
const METHODS: &[&str] = &[
    "indexOf", "lastIndexOf", "includes", "startsWith", "endsWith", "replace", "replaceAll", "concat", "at", "charAt", "charCodeAt",
    "codePointAt", "substring", "slice", "repeat", "padStart", "padEnd", "split", "localeCompare",
];
const OBJECTS: &[&str] = &["Math", "Number", "String"];

fn parameters<'b, 'a>(e: &'b Expression<'a>) -> Option<&'b FormalParameters<'a>> {
    match e.without_parentheses() {
        Expression::FunctionExpression(f) => Some(&f.params),
        Expression::ArrowFunctionExpression(f) => Some(&f.params),
        _ => None,
    }
}

impl<'a> Values {
    fn give(&mut self, name: &str, value: &Expression<'a>) {
        self.given.entry(name.to_string()).or_default().visit_expression(value);
        if let Some(params) = parameters(value) {
            self.called(name, params);
        }
    }

    /// The parameters get what the function's calls have (`name()`, which is no name in a script).
    fn called(&mut self, name: &str, params: &FormalParameters<'a>) {
        for p in params.items.iter().flat_map(|p| p.pattern.get_binding_identifiers()) {
            self.given.entry(p.name.to_string()).or_default().names.push(format!("{name}()"));
        }
    }
}

impl<'a> Visit<'a> for Values {
    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        self.used.visit_expression(&it.object);
        walk::walk_static_member_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        self.used.visit_expression(&it.object);
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        self.used.visit_expression(&it.argument);
        walk::walk_unary_expression(self, it);
    }

    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        // (joined strings are found where the placeholders go back)
        if it.operator != BinaryOperator::Addition {
            self.used.visit_expression(&it.left);
            self.used.visit_expression(&it.right);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_logical_expression(&mut self, it: &LogicalExpression<'a>) {
        self.used.visit_expression(&it.left);
        walk::walk_logical_expression(self, it);
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        self.used.visit_expression(&it.test);
        walk::walk_conditional_expression(self, it);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        self.used.visit_expression(&it.test);
        walk::walk_if_statement(self, it);
    }

    fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
        self.used.visit_expression(&it.test);
        walk::walk_while_statement(self, it);
    }

    fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
        self.used.visit_expression(&it.test);
        walk::walk_do_while_statement(self, it);
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        if let Some(test) = &it.test {
            self.used.visit_expression(test);
        }
        walk::walk_for_statement(self, it);
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        self.used.visit_expression(&it.discriminant);
        for test in it.cases.iter().filter_map(|c| c.test.as_ref()) {
            self.used.visit_expression(test);
        }
        walk::walk_switch_statement(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let known = match &it.callee {
            Expression::Identifier(f) => FUNCTIONS.contains(&f.name.as_str()),
            Expression::StaticMemberExpression(f) => {
                METHODS.contains(&f.property.name.as_str())
                    || matches!(&f.object, Expression::Identifier(o) if OBJECTS.contains(&o.name.as_str()))
            }
            _ => false,
        };
        if known {
            self.used.visit_arguments(&it.arguments);
        }
        if let Expression::Identifier(f) = &it.callee {
            self.given.entry(format!("{}()", f.name)).or_default().visit_arguments(&it.arguments);
        } else if let Some(params) = parameters(&it.callee) {
            let at = it.span.start.to_string();
            self.called(&at, params);
            self.given.entry(format!("{at}()")).or_default().visit_arguments(&it.arguments);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &it.id {
            self.called(&id.name, &it.params);
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(value) = &it.init {
            for name in it.id.get_binding_identifiers() {
                self.give(&name.name, value);
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = &it.left {
            self.give(&name.name, &it.right);
            if it.operator != AssignmentOperator::Assign && it.operator != AssignmentOperator::Addition {
                self.used.names.push(name.name.to_string());
                self.used.visit_expression(&it.right);
            }
        }
        walk::walk_assignment_expression(self, it);
    }
}

/// Where the template literals start whose text the script calculates with, itself or by way of a
/// variable. Variables go by name, so it may be some more.
pub fn calculated_templates(program: &Program) -> HashSet<u32> {
    let mut v = Values::default();
    v.visit_program(program);
    debug_assert_eq!(program.span().start, 0);
    let mut out: HashSet<u32> = v.used.templates.into_iter().collect();
    let mut names = v.used.names;
    while let Some(name) = names.pop() {
        if let Some(from) = v.given.remove(&name) {
            out.extend(from.templates);
            names.extend(from.names);
        }
    }
    out
}
