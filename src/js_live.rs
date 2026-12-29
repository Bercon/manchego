//! Which of the script's variables are never live together, so that the size search may give them one name
//! (js::script_names lifts their conflict).
//!
//! What is asked is what a compiler asks before it gives two variables one register: where one of them is
//! written, the other's value is never read again before the other is written. The functions of the script are
//! read into graphs of events (a variable read or written, a call, a function made) in the order they are
//! evaluated, and liveness runs backwards through them until nothing changes.
//!
//! Two kinds of variables are looked at, each only against its own kind:
//! - the locals of one function (`var`s and parameters) that no other function names;
//! - the globals: the script's `var`s outside functions and the undeclared ones it assigns.
//!
//! Script code may run in between: a call may run a function that was passed or stored, an event or a frame's
//! callback runs after the code that made it is done. So a function runs
//! - only where it is called, when it has no name or only one that nothing but calls use, or is what `map` and the
//!   like are given;
//! - and after the running code, when it is given to requestAnimationFrame, a timer or `then`;
//! - else at any call, any access of a property and any conversion, once it has been made.
//!
//! Between two script parts (page::PART) the browser may run what waits for the code to be done, so there and at
//! any call all of these run.
//!
//! What such a function reads stays live wherever it may still run, also after an exception.
//!
//! The search moves statements, so the liveness has to hold in every order: of two members of a found site that
//! trade places, a variable of one and a variable of the other may share a name only if both are used up within
//! their members.
//!
//! Whatever isn't understood here gives nothing: `eval`, `this`, `arguments`, the window under a name, `try`,
//! `switch`, labels, classes, generators, `await`, patterns, optional chains, the author's alternatives.

use crate::page::PART;
use oxc::ast::ast::*;
use oxc::ast_visit::{Visit, walk};
use oxc::semantic::{ScopeFlags, ScopeId, Scoping, SymbolId};
use oxc::span::{GetSpan, Span};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

/// What the analysis is told about the script.
pub struct Script<'s, 'a> {
    pub js: &'s str,
    pub program: &'s Program<'a>,
    pub scoping: &'s Scoping,
    /// the variables that may be renamed, by number
    pub symbols: &'s HashMap<SymbolId, usize>,
    pub globals: &'s HashMap<String, usize>,
    pub count: usize,
    /// names the page uses too (an event handler in the markup)
    pub page_names: &'s [String],
    /// the groups the build found, and the ones among them whose members trade places
    pub sites: &'s Sites,
}

/// The groups in a script: the build's own sites (js_sites::mark) and the author's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sites {
    pub found: Range<usize>,
    pub reorder: Vec<usize>,
    /// the author's groups whose members trade places
    pub theirs: Vec<usize>,
}

/// A set of variables or of functions.
#[derive(Clone, PartialEq, Default)]
struct Bits(Vec<u64>);

impl Bits {
    fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    fn has(&self, k: usize) -> bool {
        self.0[k / 64] >> (k % 64) & 1 == 1
    }
    fn add(&mut self, k: usize) {
        self.0[k / 64] |= 1 << (k % 64);
    }
    fn remove(&mut self, k: usize) {
        self.0[k / 64] &= !(1 << (k % 64));
    }
    fn join(&mut self, o: &Bits) {
        self.0.iter_mut().zip(&o.0).for_each(|(a, b)| *a |= b);
    }
    /// What both have.
    fn and(&self, o: &Bits) -> Bits {
        Bits(self.0.iter().zip(&o.0).map(|(a, b)| a & b).collect())
    }
    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.0.len() * 64).filter(|&k| self.has(k))
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Sym(SymbolId),
    Global(String),
}

/// What a call runs, besides what any call may run.
#[derive(Clone)]
enum Callee {
    Unknown,
    /// a function written here, by where it starts
    Literal(u32),
    /// a variable's
    Named(Key),
    /// a function written here that the call runs any number of times (`map`)
    Each(u32),
}

#[derive(Clone)]
enum Event {
    /// where branches meet
    Join,
    Read(usize),
    Write(usize),
    Call(Callee),
    Make(usize),
}

struct Node {
    event: Event,
    next: Vec<usize>,
    /// where in the script
    at: u32,
}

struct Func {
    span: Span,
    parent: Option<usize>,
    nodes: Vec<Node>,
    /// runs once at most: the script itself, what a `then` outside loops is given in such a function
    once: bool,
}

/// How a function written in the script is used.
#[derive(Clone, Default)]
struct Role {
    name: Option<Key>,
    called: bool,
    each: bool,
    /// run after the code that is running
    later: bool,
    /// given to `then`
    then: bool,
}

/// How a variable that holds a function is used.
#[derive(Default)]
struct Named {
    /// where the functions it is given start
    functions: Vec<u32>,
    later: bool,
    /// used in another way
    other: bool,
}

const LATER: [&str; 3] = ["requestAnimationFrame", "setTimeout", "setInterval"];
/// The methods that run what they are given before they return, and keep nothing.
const EACH: [&str; 10] = ["map", "forEach", "filter", "some", "every", "find", "findIndex", "reduce", "sort", "flatMap"];
/// Names under which the window's properties, or code in a string, may be reached.
/// (and the call an author's alternatives are)
const DYNAMIC: [&str; 10] =
    ["window", "self", "globalThis", "top", "parent", "frames", "eval", "Function", "arguments", crate::annotations::ALT_CALL];
const DYNAMIC_PROPERTIES: [&str; 6] = ["defaultView", "contentWindow", "view", "constructor", "__proto__", "execScript"];

/// Where a function written here starts.
fn literal(e: &Expression) -> Option<u32> {
    match e.without_parentheses() {
        Expression::ArrowFunctionExpression(f) => Some(f.span.start),
        Expression::FunctionExpression(f) => Some(f.span.start),
        _ => None,
    }
}

fn key(scoping: &Scoping, id: &IdentifierReference) -> Option<Key> {
    let r = scoping.get_reference(id.reference_id.get()?);
    Some(r.symbol_id().map_or_else(|| Key::Global(id.name.to_string()), Key::Sym))
}

/// How the script uses its functions, and whether it is one the analysis understands.
struct Roles<'s> {
    scoping: &'s Scoping,
    roles: HashMap<u32, Role>,
    named: HashMap<Key, Named>,
    /// the references that are accounted for
    seen: HashSet<u32>,
    /// the globals the script writes
    set: HashSet<String>,
    unknown: bool,
}

impl Roles<'_> {
    /// `name = function`, its value unused or used as the caller says: where the function starts.
    fn names(&mut self, e: &Expression) -> Option<u32> {
        let Expression::AssignmentExpression(a) = e.without_parentheses() else { return None };
        let (AssignmentOperator::Assign, AssignmentTarget::AssignmentTargetIdentifier(id)) = (a.operator, &a.left) else { return None };
        let at = literal(&a.right)?;
        self.name(key(self.scoping, id)?, at);
        self.seen.insert(id.span.start);
        Some(at)
    }

    fn name(&mut self, k: Key, at: u32) {
        self.named.entry(k.clone()).or_default().functions.push(at);
        self.roles.entry(at).or_default().name = Some(k);
    }

    /// An expression whose value nobody uses.
    fn unused(&mut self, e: &Expression) {
        match e.without_parentheses() {
            Expression::SequenceExpression(s) => s.expressions.iter().for_each(|x| self.unused(x)),
            e => {
                self.names(e);
            }
        }
    }

    /// A variable that something else than an assignment of a function sets.
    fn other(&mut self, p: &BindingPattern) {
        if let Some(s) = id_symbol(p) {
            self.named.entry(Key::Sym(s)).or_default().other = true;
        }
    }

    fn global<'e>(&self, e: &'e Expression) -> Option<&'e str> {
        match e.without_parentheses() {
            Expression::Identifier(id) if matches!(key(self.scoping, id), Some(Key::Global(_))) => Some(id.name.as_str()),
            _ => None,
        }
    }
}

impl<'a> Visit<'a> for Roles<'_> {
    fn visit_expression_statement(&mut self, it: &ExpressionStatement<'a>) {
        self.unused(&it.expression);
        walk::walk_expression_statement(self, it);
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        if let Some(e) = it.init.as_ref().and_then(|i| i.as_expression()) {
            self.unused(e);
        }
        walk::walk_for_statement(self, it);
    }

    fn visit_sequence_expression(&mut self, it: &SequenceExpression<'a>) {
        // (the last one's value is the sequence's; `unused` may have been here before)
        for e in &it.expressions[..it.expressions.len() - 1] {
            if let Expression::AssignmentExpression(a) = e.without_parentheses()
                && let Some(at) = literal(&a.right)
                && !self.roles.contains_key(&at)
            {
                self.names(e);
            }
        }
        walk::walk_sequence_expression(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(at)) = (&it.id, it.init.as_ref().and_then(literal))
            && let Some(s) = id.symbol_id.get()
        {
            self.name(Key::Sym(s), at);
        } else if it.init.is_some() {
            self.other(&it.id);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_for_statement_left(&mut self, it: &ForStatementLeft<'a>) {
        if let ForStatementLeft::VariableDeclaration(d) = it {
            d.declarations.iter().for_each(|v| self.other(&v.id));
        }
        walk::walk_for_statement_left(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        self.other(&it.pattern);
        walk::walk_formal_parameter(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.unknown |= it.generator || it.r#async;
        if let Some(s) = it.id.as_ref().and_then(|id| id.symbol_id.get()) {
            if it.is_declaration() {
                self.name(Key::Sym(s), it.span.start);
            } else {
                // a function expression's own name
                self.unknown = true;
            }
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.unknown |= it.r#async;
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some(at) = self.names(&it.callee).or_else(|| literal(&it.callee)) {
            self.roles.entry(at).or_default().called = true;
        }
        if let Expression::Identifier(id) = it.callee.without_parentheses() {
            self.seen.insert(id.span.start);
        }
        let later = self.global(&it.callee).is_some_and(|n| LATER.contains(&n));
        let method = match it.callee.without_parentheses() {
            Expression::StaticMemberExpression(m) => m.property.name.as_str(),
            _ => "",
        };
        for (k, a) in it.arguments.iter().enumerate() {
            let Some(e) = a.as_expression() else { continue };
            let then = method == "then";
            if then || later && k == 0 {
                if let Some(at) = self.names(e).or_else(|| literal(e)) {
                    let r = self.roles.entry(at).or_default();
                    r.later = true;
                    r.then = then;
                } else if let Expression::Identifier(id) = e.without_parentheses()
                    && let Some(k) = key(self.scoping, id)
                {
                    self.named.entry(k).or_default().later = true;
                    self.seen.insert(id.span.start);
                }
            } else if k == 0
                && EACH.contains(&method)
                && let Some(at) = literal(e)
            {
                self.roles.entry(at).or_default().each = true;
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(k) = key(self.scoping, it) else { return };
        if let Key::Global(n) = &k {
            self.unknown |= DYNAMIC.contains(&n.as_str());
            if it.reference_id.get().is_some_and(|r| self.scoping.get_reference(r).is_write()) {
                self.set.insert(n.clone());
            }
        }
        if !self.seen.contains(&it.span.start) {
            self.named.entry(k).or_default().other = true;
        }
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        self.unknown |= DYNAMIC_PROPERTIES.contains(&it.property.name.as_str());
        walk::walk_static_member_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        // the script's own `map` or `then`
        if let AssignmentTarget::StaticMemberExpression(m) = &it.left {
            self.unknown |= m.property.name == "then" || EACH.contains(&m.property.name.as_str());
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_property_key(&mut self, it: &PropertyKey<'a>) {
        self.unknown |= it.static_name().is_some_and(|n| n == "then" || EACH.iter().any(|m| n == *m));
        walk::walk_property_key(self, it);
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.unknown = true;
    }
    fn visit_directive(&mut self, _: &Directive<'a>) {
        self.unknown = true;
    }
}

fn id_symbol(p: &BindingPattern) -> Option<SymbolId> {
    match p {
        BindingPattern::BindingIdentifier(id) => id.symbol_id.get(),
        _ => None,
    }
}

/// The script as graphs of events; `ok` is false where it says something the analysis doesn't understand.
struct Builder<'s, 'a> {
    script: &'s Script<'s, 'a>,
    funcs: Vec<Func>,
    by_start: HashMap<u32, usize>,
    roles: &'s HashMap<u32, Role>,
    f: usize,
    /// the event the next one follows
    last: usize,
    /// per loop around, in this function: where `break` and `continue` go
    loops: Vec<(usize, usize)>,
    ok: bool,
}

impl<'a> Builder<'_, 'a> {
    fn node(&mut self, event: Event, at: u32) -> usize {
        let nodes = &mut self.funcs[self.f].nodes;
        nodes.push(Node { event, next: Vec::new(), at });
        nodes.len() - 1
    }

    /// An event after the last one.
    fn then(&mut self, event: Event, at: u32) {
        let n = self.node(event, at);
        self.edge(self.last, n);
        self.last = n;
    }

    fn edge(&mut self, from: usize, to: usize) {
        self.funcs[self.f].nodes[from].next.push(to);
    }

    fn call(&mut self, at: u32) {
        self.then(Event::Call(Callee::Unknown), at);
    }

    fn var(&self, id: &IdentifierReference) -> Option<usize> {
        match key(self.script.scoping, id)? {
            Key::Sym(s) => self.script.symbols.get(&s).copied(),
            Key::Global(n) => self.script.globals.get(&n).copied(),
        }
    }

    fn read(&mut self, id: &IdentifierReference) {
        if let Some(k) = self.var(id) {
            self.then(Event::Read(k), id.span.start);
        }
    }

    fn write(&mut self, id: &IdentifierReference) {
        match self.var(id) {
            Some(k) => self.then(Event::Write(k), id.span.start),
            // (a property of the window may be set by a function)
            None => self.call(id.span.start),
        }
    }

    /// Parameters and a body, as a function of its own.
    fn function(&mut self, span: Span, params: &FormalParameters<'a>, body: impl FnOnce(&mut Self)) -> usize {
        let role = self.roles.get(&span.start).cloned().unwrap_or_default();
        let once = self.funcs[self.f].once && self.loops.is_empty() && role.then && role.name.is_none();
        let g = self.funcs.len();
        self.funcs.push(Func { span, parent: Some(self.f), nodes: Vec::new(), once });
        self.by_start.insert(span.start, g);
        let outer = (self.f, self.last, std::mem::take(&mut self.loops));
        self.f = g;
        self.last = self.node(Event::Join, span.start);
        self.ok &= params.rest.is_none();
        for p in &params.items {
            self.ok &= p.initializer.is_none();
            match id_symbol(&p.pattern) {
                Some(s) => {
                    if let Some(&k) = self.script.symbols.get(&s) {
                        self.then(Event::Write(k), span.start);
                    }
                }
                None => self.ok = false,
            }
        }
        body(self);
        // (the last event is the function's end: `return` goes nowhere else either)
        (self.f, self.last, self.loops) = outer;
        g
    }

    fn body(&mut self, statements: &[Statement<'a>]) {
        // declared functions are there from the start
        for s in statements {
            if let Statement::FunctionDeclaration(f) = s {
                let g = self.declared(f);
                let start = self.funcs[self.f].span.start;
                self.then(Event::Make(g), start);
            }
        }
        let mut end = None;
        for s in statements {
            // the end of a script part: what waits for it runs
            if end.replace(s.span().end).is_some_and(|e| self.script.js[e as usize..s.span().start as usize].contains(PART)) {
                self.call(s.span().start);
            }
            if !matches!(s, Statement::FunctionDeclaration(_)) {
                self.statement(s);
            }
        }
    }

    fn declared(&mut self, f: &Function<'a>) -> usize {
        self.function(f.span, &f.params, |b| match &f.body {
            Some(body) => b.body(&body.statements),
            None => b.ok = false,
        })
    }

    fn make(&mut self, g: usize, at: u32) {
        self.then(Event::Make(g), at);
    }

    /// Two ways from here that meet again; the second may be empty.
    fn branch(&mut self, at: u32, first: impl FnOnce(&mut Self), second: impl FnOnce(&mut Self)) {
        let from = self.last;
        first(self);
        let one = std::mem::replace(&mut self.last, from);
        second(self);
        let two = self.last;
        let end = self.node(Event::Join, at);
        self.edge(one, end);
        self.edge(two, end);
        self.last = end;
    }

    /// The loop's body: `test` runs before it, `after` between two rounds.
    fn around(
        &mut self,
        at: u32,
        test: impl FnOnce(&mut Self),
        body: &Statement<'a>,
        after: impl FnOnce(&mut Self),
        ends: bool,
        first: bool,
    ) {
        self.then(Event::Join, at);
        let head = self.last;
        // (`out` and `again` are made after everything in the loop, so that the loop's last event is its end)
        let (out, again) = (self.node(Event::Join, at), self.node(Event::Join, at));
        if first {
            test(self);
            if ends {
                self.edge(self.last, out);
            }
            self.then(Event::Join, at);
            self.loops.push((out, again));
            self.statement(body);
            self.loops.pop();
            self.edge(self.last, again);
            self.last = again;
            after(self);
            self.edge(self.last, head);
        } else {
            self.loops.push((out, again));
            self.statement(body);
            self.loops.pop();
            self.edge(self.last, again);
            self.last = again;
            test(self);
            self.edge(self.last, out);
            self.edge(self.last, head);
        }
        self.last = out;
        self.then(Event::Join, at);
    }

    fn statement(&mut self, s: &Statement<'a>) {
        let at = s.span().start;
        match s {
            Statement::EmptyStatement(_) | Statement::DebuggerStatement(_) => {}
            Statement::BlockStatement(b) => {
                self.ok &= !b.body.iter().any(|s| matches!(s, Statement::FunctionDeclaration(_)));
                b.body.iter().for_each(|s| self.statement(s));
            }
            Statement::ExpressionStatement(e) => self.expr(&e.expression),
            Statement::VariableDeclaration(d) => self.declaration(d),
            Statement::IfStatement(i) => {
                self.expr(&i.test);
                self.branch(
                    at,
                    |b| b.statement(&i.consequent),
                    |b| {
                        if let Some(e) = &i.alternate {
                            b.statement(e);
                        }
                    },
                );
            }
            Statement::ForStatement(f) => {
                match &f.init {
                    Some(ForStatementInit::VariableDeclaration(d)) => self.declaration(d),
                    Some(i) => self.expr(i.to_expression()),
                    None => {}
                }
                let update = |b: &mut Self| f.update.iter().for_each(|e| b.expr(e));
                self.around(at, |b| f.test.iter().for_each(|e| b.expr(e)), &f.body, update, f.test.is_some(), true);
            }
            Statement::WhileStatement(w) => self.around(at, |b| b.expr(&w.test), &w.body, |_| {}, true, true),
            Statement::DoWhileStatement(w) => self.around(at, |b| b.expr(&w.test), &w.body, |_| {}, true, false),
            Statement::ForInStatement(f) => self.each(at, &f.left, &f.right, &f.body),
            Statement::ForOfStatement(f) => {
                self.ok &= !f.r#await;
                self.each(at, &f.left, &f.right, &f.body);
            }
            Statement::WithStatement(w) => {
                self.expr(&w.object);
                self.statement(&w.body);
            }
            Statement::ReturnStatement(r) => {
                r.argument.iter().for_each(|e| self.expr(e));
                self.leave(at);
            }
            Statement::ThrowStatement(t) => {
                self.expr(&t.argument);
                self.call(at);
                self.leave(at);
            }
            Statement::BreakStatement(b) if b.label.is_none() => self.jump(at, |l| l.0),
            Statement::ContinueStatement(c) if c.label.is_none() => self.jump(at, |l| l.1),
            _ => self.ok = false,
        }
    }

    /// The event before has no other after it: what comes next isn't reached from here.
    fn leave(&mut self, at: u32) {
        self.then(Event::Join, at);
        self.last = self.node(Event::Join, at);
    }

    fn jump(&mut self, at: u32, to: impl Fn(&(usize, usize)) -> usize) {
        match self.loops.last().map(to) {
            Some(to) => self.edge(self.last, to),
            None => self.ok = false,
        }
        self.last = self.node(Event::Join, at);
    }

    fn each(&mut self, at: u32, left: &ForStatementLeft<'a>, right: &Expression<'a>, body: &Statement<'a>) {
        self.expr(right);
        let next = |b: &mut Self| b.call(at);
        self.then(Event::Join, at);
        let head = self.last;
        let (out, again) = (self.node(Event::Join, at), self.node(Event::Join, at));
        next(self);
        self.edge(self.last, out);
        match left {
            ForStatementLeft::VariableDeclaration(d) => match (&d.declarations[..], id_symbol(&d.declarations[0].id)) {
                ([one], Some(s)) if one.init.is_none() => {
                    if let Some(&k) = self.script.symbols.get(&s) {
                        self.then(Event::Write(k), at);
                    }
                }
                _ => self.ok = false,
            },
            ForStatementLeft::AssignmentTargetIdentifier(id) => self.write(id),
            _ => self.ok = false,
        }
        self.loops.push((out, again));
        self.statement(body);
        self.loops.pop();
        self.edge(self.last, again);
        self.edge(again, head);
        self.last = out;
        self.then(Event::Join, at);
    }

    fn declaration(&mut self, d: &VariableDeclaration<'a>) {
        for v in &d.declarations {
            let Some(s) = id_symbol(&v.id) else {
                self.ok = false;
                return;
            };
            if let Some(e) = &v.init {
                self.expr(e);
                if let Some(&k) = self.script.symbols.get(&s) {
                    self.then(Event::Write(k), v.span.start);
                }
            }
        }
    }

    fn args(&mut self, args: &[Argument<'a>]) {
        for a in args {
            match a {
                Argument::SpreadElement(s) => {
                    self.expr(&s.argument);
                    self.call(s.span.start);
                }
                a => self.expr(a.to_expression()),
            }
        }
    }

    /// The object and the index of a member expression, not yet read or written.
    fn member(&mut self, m: &MemberExpression<'a>) {
        match m {
            MemberExpression::ComputedMemberExpression(m) if !m.optional => {
                self.expr(&m.object);
                self.expr(&m.expression);
            }
            MemberExpression::StaticMemberExpression(m) if !m.optional => self.expr(&m.object),
            _ => self.ok = false,
        }
    }

    fn expr(&mut self, e: &Expression<'a>) {
        let at = e.span().start;
        match e {
            Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_)
            | Expression::StringLiteral(_) => {}
            Expression::TemplateLiteral(t) => {
                for x in &t.expressions {
                    self.expr(x);
                    self.call(at);
                }
            }
            Expression::Identifier(id) => self.read(id),
            Expression::ParenthesizedExpression(p) => self.expr(&p.expression),
            Expression::SequenceExpression(s) => s.expressions.iter().for_each(|x| self.expr(x)),
            Expression::ArrayExpression(a) => {
                for x in &a.elements {
                    match x {
                        ArrayExpressionElement::Elision(_) => {}
                        ArrayExpressionElement::SpreadElement(s) => {
                            self.expr(&s.argument);
                            self.call(at);
                        }
                        x => self.expr(x.to_expression()),
                    }
                }
            }
            Expression::ObjectExpression(o) => {
                for p in &o.properties {
                    match p {
                        ObjectPropertyKind::ObjectProperty(p) => {
                            if let Some(k) = p.key.as_expression() {
                                self.expr(k);
                                self.call(p.span.start);
                            }
                            self.expr(&p.value);
                        }
                        ObjectPropertyKind::MethodProperty(p) => {
                            if let Some(k) = p.key.as_expression() {
                                self.expr(k);
                                self.call(p.span.start);
                            }
                            let g = self.declared(&p.value);
                            self.make(g, p.span.start);
                        }
                        ObjectPropertyKind::SpreadProperty(s) => {
                            self.expr(&s.argument);
                            self.call(s.span.start);
                        }
                    }
                }
            }
            Expression::ArrowFunctionExpression(f) => {
                let g = self.function(f.span, &f.params, |b| match &f.body {
                    ArrowFunctionBody::FunctionBody(body) => b.body(&body.statements),
                    body => b.expr(body.to_expression()),
                });
                self.make(g, at);
            }
            Expression::FunctionExpression(f) => {
                let g = self.declared(f);
                self.make(g, at);
            }
            Expression::UnaryExpression(u) => {
                self.ok &= u.operator != UnaryOperator::Delete || u.argument.as_member_expression().is_some();
                self.expr(&u.argument);
                self.call(at);
            }
            Expression::BinaryExpression(b) => {
                self.expr(&b.left);
                self.expr(&b.right);
                self.call(at);
            }
            Expression::LogicalExpression(l) => {
                self.expr(&l.left);
                self.branch(at, |b| b.expr(&l.right), |_| {});
            }
            Expression::ConditionalExpression(c) => {
                self.expr(&c.test);
                self.branch(at, |b| b.expr(&c.consequent), |b| b.expr(&c.alternate));
            }
            Expression::UpdateExpression(u) => match &u.argument {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                    self.read(id);
                    self.call(at);
                    self.write(id);
                }
                t => match t.as_member_expression() {
                    Some(m) => {
                        self.member(m);
                        self.call(at);
                    }
                    None => self.ok = false,
                },
            },
            Expression::AssignmentExpression(a) => self.assignment(a),
            Expression::NewExpression(n) => {
                self.expr(&n.callee);
                self.args(&n.arguments);
                self.call(at);
            }
            Expression::CallExpression(c) if !c.optional => {
                let scoping = self.script.scoping;
                let mut callee = Callee::Unknown;
                match c.callee.without_parentheses() {
                    Expression::Identifier(id) => {
                        self.read(id);
                        callee = key(scoping, id).map_or(Callee::Unknown, Callee::Named);
                    }
                    e => {
                        self.expr(e);
                        let made = match e {
                            Expression::AssignmentExpression(a) if a.operator == AssignmentOperator::Assign => literal(&a.right),
                            e => literal(e),
                        };
                        callee = made.map_or(callee, Callee::Literal);
                    }
                }
                self.args(&c.arguments);
                if let Some(f) = c.arguments.first().and_then(|a| a.as_expression()).and_then(literal)
                    && self.roles.get(&f).is_some_and(|r| r.each)
                {
                    callee = Callee::Each(f);
                }
                self.then(Event::Call(callee), at);
            }
            e => match e.as_member_expression() {
                Some(m) => {
                    self.member(m);
                    self.call(at);
                }
                None => self.ok = false,
            },
        }
    }

    fn assignment(&mut self, a: &AssignmentExpression<'a>) {
        let at = a.span.start;
        let plain = a.operator == AssignmentOperator::Assign;
        match &a.left {
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                if !plain {
                    self.read(id);
                }
                if a.operator.is_logical() {
                    self.branch(
                        at,
                        |b| {
                            b.expr(&a.right);
                            b.write(id);
                        },
                        |_| {},
                    );
                    return;
                }
                self.expr(&a.right);
                if !plain {
                    self.call(at);
                }
                self.write(id);
            }
            t => match t.as_member_expression() {
                Some(m) => {
                    self.member(m);
                    if !plain {
                        self.call(at);
                    }
                    if a.operator.is_logical() {
                        self.branch(at, |b| b.expr(&a.right), |_| {});
                    } else {
                        self.expr(&a.right);
                    }
                    self.call(at);
                }
                None => self.ok = false,
            },
        }
    }
}

/// When a function runs, besides where it is called.
#[derive(Clone, Copy, PartialEq)]
struct Runs {
    any_call: bool,
    later: bool,
}

/// What the calls of a script run, and what is live around them.
struct Flow<'b> {
    funcs: &'b [Func],
    runs: Vec<Runs>,
    /// per function and event: the functions the call runs itself, and whether any number of times
    calls: Vec<HashMap<usize, (Option<usize>, bool)>>,
    globals: Bits,
    /// per function: the functions running it may make
    makes: Vec<Bits>,
    /// per function: the globals it may read as they were before it ran, itself, by what it calls and by what it
    /// makes for later
    needs: Vec<Bits>,
    /// per function and event: the functions there may be when it is done
    made: Vec<Vec<Bits>>,
    /// per function and event: what is live before it
    before: Vec<Vec<Bits>>,
    /// per function: what is live when it returns
    after: Vec<Bits>,
}

impl Flow<'_> {
    /// What the functions running later need, of those that are made.
    fn later(&self, made: impl Fn(usize) -> bool) -> Bits {
        let mut out = Bits(vec![0; self.globals.0.len()]);
        (0..self.funcs.len()).filter(|&g| self.runs[g].later && made(g)).for_each(|g| out.join(&self.needs[g]));
        out
    }

    /// What is live after an event.
    fn out(&self, f: usize, n: usize) -> Bits {
        let node = &self.funcs[f].nodes[n];
        let mut out = if node.next.is_empty() { self.after[f].clone() } else { Bits(vec![0; self.globals.0.len()]) };
        node.next.iter().for_each(|&s| out.join(&self.before[f][s]));
        out
    }

    /// Before an event, by what is live after it.
    fn through(&self, f: usize, n: usize, mut live: Bits) -> Bits {
        match &self.funcs[f].nodes[n].event {
            Event::Join | Event::Make(_) => {}
            Event::Read(k) => live.add(*k),
            Event::Write(k) => live.remove(*k),
            Event::Call(_) => {
                let made = &self.made[f][n];
                let callee = self.calls[f][&n].0;
                // (what the callee surely writes stays live before it, too: that is on the safe side)
                for g in (0..self.funcs.len()).filter(|&g| Some(g) == callee || self.runs[g].any_call && made.has(g)) {
                    live.join(&self.needs[g]);
                }
                // an exception ends the code that runs, not the script
                live.join(&self.later(|g| made.has(g)));
            }
        }
        live
    }

    /// Whether function g is written in function f.
    fn inside(&self, g: usize, f: usize) -> bool {
        std::iter::successors(self.funcs[g].parent, |&p| self.funcs[p].parent).any(|p| p == f)
    }

    /// What each function may make: the ones in it, and what the ones it calls make.
    fn find_makes(&mut self) {
        let n = self.funcs.len();
        for f in 0..n {
            for g in 0..n {
                if self.inside(g, f) {
                    self.makes[f].add(g);
                }
            }
        }
        loop {
            let mut next = self.makes.clone();
            for f in 0..n {
                self.calls[f].values().filter_map(|c| c.0).for_each(|g| next[f].join(&self.makes[g]));
                self.makes[f].iter().for_each(|g| next[f].join(&self.makes[g]));
            }
            if next == self.makes {
                return;
            }
            self.makes = next;
        }
    }

    /// The functions there may be after each event of a function, when there are those of `start` before it.
    fn made(&self, f: usize, start: Bits) -> Vec<Bits> {
        let nodes = &self.funcs[f].nodes;
        let mut made = vec![start; nodes.len()];
        let mut work: Vec<usize> = (0..nodes.len()).collect();
        while let Some(i) = work.pop() {
            match nodes[i].event {
                Event::Make(g) => made[i].add(g),
                Event::Call(_) => {
                    let mut b = made[i].clone();
                    if let Some(g) = self.calls[f][&i].0 {
                        b.join(&self.makes[g]);
                    }
                    loop {
                        let mut more = b.clone();
                        b.iter().filter(|&g| self.runs[g].any_call).for_each(|g| more.join(&self.makes[g]));
                        if more == b {
                            break;
                        }
                        b = more;
                    }
                    made[i] = b;
                }
                _ => {}
            }
            for &s in &nodes[i].next {
                let mut to = made[s].clone();
                to.join(&made[i]);
                if to != made[s] {
                    made[s] = to;
                    work.push(s);
                }
            }
        }
        made
    }

    /// Liveness in every function, until nothing changes; `after` says what is live when they return.
    fn settle(&mut self, mut returns: impl FnMut(&mut Self) -> bool) {
        loop {
            let mut changed = false;
            for f in 0..self.funcs.len() {
                for n in (0..self.funcs[f].nodes.len()).rev() {
                    let live = self.through(f, n, self.out(f, n));
                    if live != self.before[f][n] {
                        self.before[f][n] = live;
                        changed = true;
                    }
                }
            }
            if !returns(self) && !changed {
                return;
            }
        }
    }

    fn solve(&mut self) {
        let n = self.funcs.len();
        self.find_makes();
        // what each function needs: as if it ran alone, with the functions it makes itself (the others there may
        // be are looked at where it is called)
        self.made = (0..n).map(|f| self.made(f, Bits::new(n))).collect();
        self.settle(|s| {
            let after: Vec<Bits> = (0..n).map(|f| s.later(|g| s.makes[f].has(g))).collect();
            let needs: Vec<Bits> = (0..n).map(|f| s.before[f][0].and(&s.globals)).collect();
            let changed = after != s.after || needs != s.needs;
            (s.after, s.needs) = (after, needs);
            changed
        });
        // and what is live in each, wherever it runs
        self.made = (0..n)
            .map(|f| {
                let mut start = Bits::new(n);
                if f > 0 {
                    (0..n).filter(|&g| !self.funcs[f].once || !self.inside(g, f)).for_each(|g| start.add(g));
                }
                self.made(f, start)
            })
            .collect();
        self.settle(|s| {
            let later = s.later(|_| true);
            let none = Bits(vec![0; s.globals.0.len()]);
            let mut after: Vec<Bits> = (0..n).map(|f| if f == 0 || s.runs[f].later { later.clone() } else { none.clone() }).collect();
            for f in 0..n {
                for (&i, &(callee, many)) in &s.calls[f] {
                    let mut around = s.out(f, i);
                    if many || callee.is_none() {
                        around.join(&s.before[f][i]);
                    }
                    let around = around.and(&s.globals);
                    for (g, a) in after.iter_mut().enumerate() {
                        if Some(g) == callee || s.runs[g].any_call && s.made[f][i].has(g) {
                            a.join(&around);
                        }
                    }
                }
            }
            let changed = after != s.after;
            s.after = after;
            changed
        });
    }

    /// The variables an event of `f` names, itself and by the functions it makes or runs.
    fn names(&self, f: usize, n: usize, out: &mut Bits, funcs: &mut Bits) {
        let mut into = |g: usize, out: &mut Bits| {
            if !funcs.has(g) {
                funcs.add(g);
                (0..self.funcs[g].nodes.len()).for_each(|m| self.names(g, m, out, funcs));
            }
        };
        match &self.funcs[f].nodes[n].event {
            Event::Join => {}
            Event::Read(k) | Event::Write(k) => out.add(*k),
            Event::Make(g) => into(*g, out),
            Event::Call(_) => {
                for g in 0..self.funcs.len() {
                    if self.runs[g].any_call || self.calls[f][&n].0 == Some(g) {
                        into(g, out);
                    }
                }
            }
        }
    }
}

/// Per variable the ones that may have its name although their scopes meet, as they are never live together.
/// None where the script says something the analysis doesn't understand.
pub fn apart(s: &Script) -> Option<Vec<Vec<bool>>> {
    let mut roles = Roles {
        scoping: s.scoping,
        roles: HashMap::new(),
        named: HashMap::new(),
        seen: HashSet::new(),
        set: HashSet::new(),
        unknown: false,
    };
    roles.visit_program(s.program);
    if roles.unknown || LATER.iter().any(|n| roles.set.contains(*n)) {
        return None;
    }
    let main = Func { span: s.program.span, parent: None, nodes: Vec::new(), once: true };
    let mut b =
        Builder { script: s, funcs: vec![main], by_start: HashMap::new(), roles: &roles.roles, f: 0, last: 0, loops: Vec::new(), ok: true };
    b.node(Event::Join, 0);
    b.body(&s.program.body);
    if !b.ok {
        return None;
    }
    let (funcs, by_start) = (b.funcs, b.by_start);
    // a name's only function, where nothing but calls and what runs it later use the name
    let known = |k: &Key| -> Option<(u32, &Named)> {
        let named = roles.named.get(k)?;
        let name = match k {
            Key::Sym(x) => s.scoping.symbol_name(*x),
            Key::Global(n) => n.as_str(),
        };
        let page = s.page_names.iter().any(|p| p == name) || crate::js::window_property(name);
        (named.functions.len() == 1 && !named.other && !page).then(|| (named.functions[0], named))
    };
    let mut runs = vec![Runs { any_call: true, later: true }; funcs.len()];
    runs[0] = Runs { any_call: false, later: false };
    for (start, &g) in &by_start {
        let Some(r) = roles.roles.get(start) else { continue };
        let named = r.name.as_ref().map(known);
        runs[g] = match named {
            Some(None) => continue,
            Some(Some((_, n))) => Runs { any_call: false, later: r.later || n.later },
            None if r.called || r.each || r.later => Runs { any_call: false, later: r.later },
            None => continue,
        };
    }
    if s.js.contains(PART) {
        runs.iter_mut().for_each(|r| r.any_call |= r.later);
    }
    let calls = funcs
        .iter()
        .map(|f| {
            let calls = f.nodes.iter().enumerate().filter_map(|(n, x)| match &x.event {
                Event::Call(Callee::Unknown) => Some((n, (None, false))),
                Event::Call(Callee::Literal(at)) => Some((n, (Some(by_start[at]), false))),
                Event::Call(Callee::Each(at)) => Some((n, (Some(by_start[at]), true))),
                Event::Call(Callee::Named(k)) => Some((n, (known(k).map(|x| by_start[&x.0]), false))),
                _ => None,
            });
            calls.collect()
        })
        .collect();

    // each variable's kind: a global, a local of one function that no other names, or neither
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Global,
        Local(usize),
        Neither,
    }
    let mut kind = vec![Kind::Neither; s.count];
    s.globals.values().for_each(|&k| kind[k] = Kind::Global);
    let function_of =
        |sc: ScopeId| s.scoping.scope_ancestors(sc).find(|&c| s.scoping.scope_flags(c).is_function()).unwrap_or(s.scoping.root_scope_id());
    for (&symbol, &k) in s.symbols {
        let (scope, flags) = (s.scoping.symbol_scope_id(symbol), s.scoping.symbol_flags(symbol));
        if !flags.is_function_scoped_declaration() || flags.is_function() {
            continue;
        }
        if scope == s.scoping.root_scope_id() {
            kind[k] = Kind::Global;
        } else if function_of(scope) == scope && s.scoping.get_resolved_references(symbol).all(|r| function_of(r.scope_id()) == scope) {
            kind[k] = Kind::Local(scope.index());
        }
    }
    let mut globals = Bits::new(s.count);
    (0..s.count).filter(|&k| kind[k] == Kind::Global).for_each(|k| globals.add(k));

    let empty = |f: &Func| vec![Bits::new(s.count); f.nodes.len()];
    let mut flow = Flow {
        funcs: &funcs,
        runs,
        calls,
        makes: vec![Bits::new(funcs.len()); funcs.len()],
        needs: vec![Bits::new(s.count); funcs.len()],
        made: Vec::new(),
        before: funcs.iter().map(empty).collect(),
        after: vec![Bits::new(s.count); funcs.len()],
        globals,
    };
    flow.solve();

    // what is read before it is written keeps to itself: an element's id, a value from before
    let early = flow.before[0][0].clone();
    let mut may: Vec<Vec<bool>> = (0..s.count)
        .map(|i| (0..s.count).map(|j| i != j && kind[i] == kind[j] && kind[i] != Kind::Neither && !early.has(i) && !early.has(j)).collect())
        .collect();
    let mut keep = |i: usize, j: usize| {
        may[i][j] = false;
        may[j][i] = false;
    };
    for (f, func) in funcs.iter().enumerate() {
        let mut params: Vec<usize> = Vec::new();
        for (n, node) in func.nodes.iter().enumerate() {
            if let Event::Write(k) = node.event {
                flow.out(f, n).iter().for_each(|o| keep(k, o));
                // two parameters never have one name
                if f > 0 && node.at == func.span.start {
                    params.iter().for_each(|&p| keep(k, p));
                    params.push(k);
                }
            }
        }
    }
    let groups = groups(s)?;
    for (theirs, members) in groups {
        let mut found: Vec<(Bits, Bits)> = Vec::new();
        for (a, b) in members {
            let inside = |f: &Func| f.span.start as usize <= a && b <= f.span.end as usize && f.span.size() as usize > b - a;
            let f = (1..funcs.len()).filter(|&f| inside(&funcs[f])).min_by_key(|&f| funcs[f].span.size()).unwrap_or(0);
            let events: Vec<usize> = (1..funcs[f].nodes.len()).filter(|&n| (a..b).contains(&(funcs[f].nodes[n].at as usize))).collect();
            let (mut named, mut seen, mut within) = (Bits::new(s.count), Bits::new(funcs.len()), Bits::new(s.count));
            events.iter().for_each(|&n| flow.names(f, n, &mut named, &mut seen));
            if let (Some(&first), Some(&last)) = (events.first(), events.last()) {
                let (start, end) = (&flow.before[f][first], flow.out(f, last));
                named.iter().filter(|&k| !start.has(k) && !end.has(k)).for_each(|k| within.add(k));
            }
            found.push((named, within));
        }
        if theirs {
            // the author says that the order doesn't matter, so what the members do to each other isn't known
            found.iter().flat_map(|m| m.0.iter()).for_each(|k| (0..s.count).filter(|&o| o != k).for_each(|o| keep(k, o)));
        }
        for (i, (named, within)) in found.iter().enumerate() {
            for (others, their) in &found[..i] {
                for k in named.iter() {
                    others.iter().filter(|&o| !(within.has(k) && their.has(o))).for_each(|o| keep(k, o));
                }
            }
        }
    }
    Some(may)
}

/// The groups whose members trade places: whether one is the author's, and its members as ranges of the script. None
/// with alternatives of the author's.
fn groups(s: &Script) -> Option<Vec<(bool, Vec<(usize, usize)>)>> {
    let mut marks: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    let mut at = 0;
    while let Some(i) = s.js[at..].find("/*@") {
        let start = at + i;
        let end = start + s.js[start..].find("*/")? + 2;
        if s.js[start..end] == *PART {
            at = end;
            continue;
        }
        let (group, _) = s.js[start + 3..end].split_once('.')?;
        let group: usize = group.parse().ok()?;
        if !s.sites.found.contains(&group) && !s.sites.theirs.contains(&group) {
            return None;
        }
        marks.entry(group).or_default().push((start, end));
        at = end;
    }
    let trade = marks.into_iter().filter(|(g, _)| s.sites.reorder.contains(g) || s.sites.theirs.contains(g));
    Some(trade.map(|(g, m)| (s.sites.theirs.contains(&g), m.windows(2).map(|w| (w[0].1, w[1].0)).collect())).collect())
}

#[cfg(test)]
mod tests {
    use super::Sites;
    use crate::js::script_names;
    use crate::page::PART;

    /// Whether the variables a and b of a script may share a name as they are never live together. The markup
    /// names `go`.
    fn share(js: &str) -> bool {
        share_in(js, &Sites::default())
    }

    fn share_in(js: &str, sites: &Sites) -> bool {
        let n = script_names(js, true, &["go".to_string()], &[], true, "", sites).unwrap();
        let of = |name: &str| n.names.iter().position(|x| x == name).unwrap_or_else(|| panic!("no {name} in {js}"));
        let (a, b) = (of("a"), of("b"));
        let apart = n.apart[a].contains(&b);
        assert_eq!(apart, n.apart[b].contains(&a), "{js}");
        assert!(n.conflicts[a].contains(&b) != apart, "{js}");
        apart
    }

    #[test]
    fn values_used_up_leave_their_name() {
        for js in [
            "a=1;f(a);b=2;f(b)",
            "var a=1,b;f(a);b=2;f(b)",
            "a=1;b=a+1;f(b)",
            "function g(a){var b=a+1;return b}g(1)",
            "for(a=0;a<9;a++)f(a);for(b=0;b<9;b++)f(b)",
            "for(x of[1,2]){a=x;f(a);b=x;f(b)}",
            "if(x){a=1;f(a)}else{b=2;f(b)}",
            "for(a in x)f(a);b=1;f(b)",
            // a function read once more by what runs later, made when the other is done
            "a=1;f(a);b=2;onclick=()=>f(b)",
            "a=1;f(a);b=0;(c=()=>{f(b++);requestAnimationFrame(c)})()",
            // each call starts anew
            "(c=()=>{a=1;f(a);b=2;f(b);requestAnimationFrame(c)})()",
            "[1,2].map(x=>{a=x;f(a);b=x;f(b)})",
            // a function called by its name alone reads b only there
            "function g(){return b}b=1;f(g());a=2;f(a)",
        ] {
            assert!(share(js), "{js}");
        }
        // these could, but what any later function needs counts as needed from the start of the script on
        assert!(!share("x.then(d=>{a=d;f(a);b=1;onclick=()=>f(b)})"));
        // the WebGL context, needed only until `with` has it
        let n = script_names("a=f();with(a){b=1;f(b)}", true, &[], &[], true, "a", &Sites::default()).unwrap();
        assert_eq!(n.apart, [[1], [0]]);
    }

    #[test]
    fn values_still_needed_keep_their_name() {
        for js in [
            "a=1;b=2;f(a+b)",
            "a=1;b=2;f(b);f(a)",
            "b=1;if(x)a=2;else b=3;f(a);f(b)",
            // the next round reads it
            "a=0;for(i=0;i<3;i++){f(a);b=i;f(b)}",
            "a=0;while(x()){b=a;a=b+1;f(b);if(b)continue;f(a)}",
            "a=0;do{b=1;f(b)}while(a++<3)",
            // left out by `break`
            "for(;;){a=1;if(x())break;a=2;f(a)}b=3;f(a+b)",
            // read before it is written: undefined, or an element's id
            "var a,b;b=1;f(b);f(a)",
            "function g(){var a,b;b=1;f(b);if(x)a=2;return a}g()",
            "b=1;f(b);f(a);a=1",
            // the order of the operands
            "b=1;f(b+(a=2)+a+b)",
            "b=1;b+=(a=2)+a;f(b+a)",
            // two parameters
            "function g(a,b){return 1}g()",
            // the parameter's value, where the variable was undefined
            "function g(a){f(a);var b;return b}g(1)",
            // a write that nobody reads still writes
            "a=1;b=2;f(a)",
        ] {
            assert!(!share(js), "{js}");
        }
    }

    #[test]
    fn functions_that_may_still_run() {
        for js in [
            // later
            "a=1;onclick=()=>f(a);b=2;f(b)",
            "a=1;requestAnimationFrame(()=>f(a));b=2;f(b)",
            "a=1;setTimeout(()=>f(a),9);b=2;f(b)",
            "a=1;x.then(()=>f(a));b=2;f(b)",
            "a=1;x.addEventListener(`ended`,()=>f(a));b=2;f(b)",
            "a=0;c=()=>{b=1;f(b);f(a++);requestAnimationFrame(c)};c()",
            // from one frame to the next
            "a=b=0;c=()=>{f(a);b=1;f(b);requestAnimationFrame(c)};c()",
            // a call inside runs it: it writes b while a is needed
            "c=()=>{b=2;f(b)};a=1;c();f(a)",
            "function c(){b=2;f(b)}a=1;c();f(a)",
            "a=1;(()=>{b=2;f(b)})();f(a)",
            "a=1;[1].map(x=>{b=x;f(b)});f(a)",
            // stored, and run by any call, any property, any conversion
            "x.y=()=>{b=2;f(b)};a=1;f();f(a)",
            "x={get y(){b=2;f(b)}};a=1;x.y;f(a)",
            "x={valueOf(){b=2;f(b);return 1}};a=1;x+1;f(a)",
            "x={toString(){b=2;f(b);return 1}};a=1;`${x}`;f(a)",
            "x.onfocus=()=>{b=2;f(b)};a=1;x.y=1;f(a)",
            // under another name
            "c=()=>{b=2;f(b)};d=c;a=1;d();f(a)",
            "c=()=>{b=2;f(b)};d=[c];a=1;d[0]();f(a)",
            // in a function called in between
            "c=()=>{b=2;f(b)};function d(){c()}a=1;d();f(a)",
            // again, before the first call is done
            "c=x=>{a=x;if(x)c(x-1);f(a);b=x;f(b)};c(3)",
            // by the markup
            "a=1;function go(){f(a)}b=2;f(b)",
            // after an exception: b never comes to be written
            "b=0;onclick=()=>f(b);b=1;a=1;f(a);b=2",
            // `then` in a loop makes many of them
            "for(i=0;i<2;i++)x.then(()=>{a=1;f(a);b=1;x.then(()=>f(b))})",
            // its own map
            "x.map=g=>x.g=g;a=1;x.map(()=>f(a));b=2;f(b)",
            // the window's property is set by a function
            "x.y=()=>{b=2;f(b)};a=1;name=3;f(a)",
        ] {
            assert!(!share(js), "{js}");
        }
    }

    /// Between two parts of the script the browser may run what the first one left to it.
    #[test]
    fn parts_let_others_run() {
        for later in ["requestAnimationFrame(()=>{b=2;f(b)})", "x.then(()=>{b=2;f(b)})"] {
            assert!(share(&format!("{later};a=1;f(a)")), "{later}");
            assert!(share(&format!("{later};a=1;f(a);{PART};c=1")), "{later}");
            assert!(!share(&format!("{later};a=1;{PART};f(a)")), "{later}");
        }
        assert!(share(&format!("a=1;f(a);{PART}b=2;f(b)")));
    }

    #[test]
    fn whole_scripts_left_alone() {
        for js in [
            "a=1;f(window.a);b=2;f(b)",
            "a=1;f(a);b=2;f(self[x])",
            "a=1;f(a);b=2;f(this.a)",
            "a=1;f(a);b=2;f(document.defaultView.a)",
            "a=1;f(a);b=2;f(Function(`return a`))",
            "function g(a){var b=2;f(b);return arguments[0]}g(1)",
            "a=1;try{f(a);b=2;f(b)}catch(e){}",
            "a=1;switch(x){case 1:f(a)}b=2;f(b)",
            "x:for(;;){a=1;f(a);break x}b=2;f(b)",
            "a=1;f(a);b=2;f(b);class C{}",
            "a=1;f(a);b=2;f(b);async()=>{}",
            "a=1;f(a);b=2;f(b);function*g(){}",
            "[a]=x;f(a);b=2;f(b)",
            "function g(a=1){f(a);var b=2;f(b)}g()",
            "a=1;f(x?.y(a));b=2;f(b)",
            "a=1;f(a);b=2;f(b);({then(g){g()}})",
        ] {
            assert!(!share(js), "{js}");
        }
        // names looked up at run time: no variable is renamed at all
        assert!(script_names("a=1;f(a);b=2;eval(x)", true, &[], &[], true, "", &Sites::default()).unwrap().names.is_empty());
        assert!(script_names("a=1;f(a);b=2;with(x)f(b)", true, &[], &[], true, "", &Sites::default()).unwrap().names.is_empty());
    }

    /// Variables another function names, `let`, functions, variables of two functions.
    #[test]
    fn only_variables_of_one_kind() {
        for js in [
            "function g(){var a=1,c=()=>a;f(c);var b=2;f(b)}g()",
            "function g(){let a=1;f(a);let b=2;f(b)}g()",
            "function g(){let a=1;f(a);{let b=a;f(b)}}g()",
            "function a(){}a();b=1;f(b)",
        ] {
            assert!(!share(js), "{js}");
        }
    }

    /// Members that trade places: the order written isn't the only one.
    #[test]
    fn sites_in_any_order() {
        let found = Sites { found: 0..1, reorder: vec![0], theirs: Vec::new() };
        let theirs = Sites { found: 1..1, reorder: Vec::new(), theirs: vec![0] };
        let last = "/*@0.0@*/x=a;/*@0.1@*/b=1;/*@0.2@*/";
        let js = format!("a=1;f(a);{last}f(b,x)");
        assert!(share("a=1;f(a);x=a;b=1;f(b,x)"));
        assert!(!share_in(&js, &found), "b written before a is read");
        // both used up in their members
        let own = "f(0);/*@0.0@*/a=1,x=a;/*@0.1@*/b=1,y=b;/*@0.2@*/f(x,y)";
        assert!(share_in(own, &found));
        assert!(!share_in(own, &theirs), "what the author's members do to each other isn't known");
        // a function that one of them calls
        assert!(!share_in("c=()=>{b=2;x=b};/*@0.0@*/a=1;/*@0.1@*/c();/*@0.2@*/f(a)", &found));
        // alternatives of the author's
        assert!(!share_in(own, &Sites::default()));
    }
}
