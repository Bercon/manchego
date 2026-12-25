//! Which of the script's top-level variables always have a value before they are read, so that their
//! declaration may go (js::drop_top_level_declarations): reading a global nothing assigned throws, where
//! a declared one is undefined.

use oxc::ast::ast::*;
use oxc::ast_visit::{walk, Visit};
use oxc::semantic::{ScopeFlags, Scoping, SymbolId};
use oxc::span::GetSpan;
use std::collections::HashSet;

/// Those of the `asked` variables whose every read comes after an assignment, on every path: in the same
/// function, or before the function was made. (No assignment is undone, so what held when an arrow function
/// was made holds whenever it runs. A function declaration may run before anything else.)
/// - An assignment in a branch, a loop's body, `try` or `switch` counts only inside it, one in both arms
///   of an `if` or `?:` after it too. In `with` it may be to a property: it counts only inside.
/// - An assignment in strict code throws where the variable isn't declared: such a variable stays.
/// - `groups`: spans of the code whose statements may change order or be left out (annotations): their
///   assignments don't count.
pub fn always_assigned(program: &Program, scoping: &Scoping, asked: HashSet<SymbolId>, groups: Vec<(u32, u32)>) -> HashSet<SymbolId> {
    let unseen = |n: &str| scoping.root_unresolved_references().keys().any(|k| k.as_str() == n);
    if unseen("eval") || unseen("Function") {
        return HashSet::new();
    }
    let mut flow = Flow { scoping, safe: asked, set: HashSet::new(), groups };
    flow.visit_program(program);
    flow.safe
}

struct Flow<'s> {
    scoping: &'s Scoping,
    /// the variables without a read that may come first, so far
    safe: HashSet<SymbolId>,
    /// the variables assigned on every path to here
    set: HashSet<SymbolId>,
    groups: Vec<(u32, u32)>,
}

impl Flow<'_> {
    /// Code that may not run, or not to its end: what it assigns counts only inside. Returns that.
    fn maybe(&mut self, visit: impl FnOnce(&mut Self)) -> HashSet<SymbolId> {
        let before = self.set.clone();
        visit(self);
        std::mem::replace(&mut self.set, before)
    }

    /// One of two branches runs: what both assign is assigned after them.
    fn either(&mut self, a: impl FnOnce(&mut Self), b: impl FnOnce(&mut Self)) {
        let a = self.maybe(a);
        let b = self.maybe(b);
        self.set = a.intersection(&b).copied().collect();
    }

    fn assigned(&mut self, s: Option<SymbolId>, at: u32) {
        if let Some(s) = s
            && !self.groups.iter().any(|g| g.0 <= at && at < g.1)
        {
            self.set.insert(s);
        }
    }

    fn symbol(&self, it: &IdentifierReference) -> Option<SymbolId> {
        it.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id())
    }

    fn target(&mut self, it: &AssignmentTarget) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = it {
            self.assigned(self.symbol(id), id.span.start);
        }
    }
}

impl<'a> Visit<'a> for Flow<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(r) = it.reference_id.get().map(|r| self.scoping.get_reference(r)) else { return };
        let Some(s) = r.symbol_id() else { return };
        if r.is_read() && !self.set.contains(&s) || r.is_write() && self.scoping.scope_flags(r.scope_id()).is_strict_mode() {
            self.safe.remove(&s);
        }
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if let Expression::Identifier(id) = &it.argument {
            match it.operator {
                // the one read that doesn't throw
                UnaryOperator::Typeof => return,
                // a global that wasn't declared can be deleted
                UnaryOperator::Delete => {
                    self.symbol(id).map(|s| self.safe.remove(&s));
                }
                _ => {}
            }
        }
        walk::walk_unary_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if it.operator.is_logical() {
            self.visit_assignment_target(&it.left);
            self.maybe(|f| f.visit_expression(&it.right));
        } else if it.left.is_assignment_target_pattern() {
            self.visit_expression(&it.right);
            self.maybe(|f| f.visit_assignment_target(&it.left));
        } else {
            self.visit_assignment_target(&it.left);
            self.visit_expression(&it.right);
            self.target(&it.left);
        }
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(init) = &it.init {
            self.visit_expression(init);
        }
        self.maybe(|f| f.visit_binding_pattern(&it.id));
        if let BindingPattern::BindingIdentifier(id) = &it.id
            && it.init.is_some()
        {
            self.assigned(id.symbol_id.get(), id.span.start);
        }
    }

    fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
        self.maybe(|f| walk::walk_formal_parameters(f, it));
    }

    fn visit_logical_expression(&mut self, it: &LogicalExpression<'a>) {
        self.visit_expression(&it.left);
        self.maybe(|f| f.visit_expression(&it.right));
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        self.visit_expression(&it.test);
        self.either(|f| f.visit_expression(&it.consequent), |f| f.visit_expression(&it.alternate));
    }

    /// `a?.[b]`
    fn visit_chain_expression(&mut self, it: &ChainExpression<'a>) {
        self.maybe(|f| walk::walk_chain_expression(f, it));
    }

    /// An annotated expression is a call of its members while the script is parsed: one of them stays.
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if matches!(&it.callee, Expression::Identifier(id) if id.name == crate::annotations::ALT_CALL) {
            for a in &it.arguments {
                self.maybe(|f| f.visit_argument(a));
            }
        } else {
            walk::walk_call_expression(self, it);
        }
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        self.visit_expression(&it.test);
        self.either(
            |f| f.visit_statement(&it.consequent),
            |f| {
                if let Some(s) = &it.alternate {
                    f.visit_statement(s);
                }
            },
        );
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        if let Some(init) = &it.init {
            self.visit_for_statement_init(init);
        }
        if let Some(test) = &it.test {
            self.visit_expression(test);
        }
        self.maybe(|f| f.visit_statement(&it.body));
        // (after a `continue` anywhere in the body)
        self.maybe(|f| {
            if let Some(update) = &it.update {
                f.visit_expression(update);
            }
        });
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.visit_expression(&it.right);
        self.maybe(|f| {
            f.visit_for_statement_left(&it.left);
            f.each(&it.left);
            f.visit_statement(&it.body);
        });
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.visit_expression(&it.right);
        self.maybe(|f| {
            f.visit_for_statement_left(&it.left);
            f.each(&it.left);
            f.visit_statement(&it.body);
        });
    }

    fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
        self.visit_expression(&it.test);
        self.maybe(|f| f.visit_statement(&it.body));
    }

    fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
        self.maybe(|f| f.visit_statement(&it.body));
        self.maybe(|f| f.visit_expression(&it.test));
    }

    fn visit_labeled_statement(&mut self, it: &LabeledStatement<'a>) {
        self.maybe(|f| f.visit_statement(&it.body));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        self.visit_expression(&it.discriminant);
        for case in &it.cases {
            self.maybe(|f| f.visit_switch_case(case));
        }
    }

    fn visit_try_statement(&mut self, it: &TryStatement<'a>) {
        self.maybe(|f| f.visit_block_statement(&it.block));
        if let Some(h) = &it.handler {
            self.maybe(|f| f.visit_catch_clause(h));
        }
        if let Some(b) = &it.finalizer {
            self.maybe(|f| f.visit_block_statement(b));
        }
    }

    fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
        self.visit_expression(&it.object);
        self.maybe(|f| f.visit_statement(&it.body));
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.maybe(|f| {
            if it.is_declaration() {
                f.set.clear();
            }
            walk::walk_function(f, it, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.maybe(|f| walk::walk_arrow_function_expression(f, it));
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        self.maybe(|f| walk::walk_class(f, it));
    }
}

impl Flow<'_> {
    /// The loop variable of `for (x in o)`, assigned before the body.
    fn each(&mut self, left: &ForStatementLeft) {
        match left {
            ForStatementLeft::VariableDeclaration(d) => {
                if let Some(BindingPattern::BindingIdentifier(id)) = d.declarations.first().map(|x| &x.id) {
                    self.assigned(id.symbol_id.get(), id.span.start);
                }
            }
            ForStatementLeft::AssignmentTargetIdentifier(id) => self.assigned(self.symbol(id), id.span().start),
            _ => {}
        }
    }
}
