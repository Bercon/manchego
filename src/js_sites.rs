//! The script's own sites: places in the (minified) script the size search may change, found by
//! the build, the script's counterpart of the shader tree's statement runs,
//! declaration order, choices, operands and comma bodies. They become annotation groups
//! (annotations::Group with `auto` and `found`) whose markers go into the script, so the page
//! template, the search, the merge and the polish treat them like the groups the author writes;
//! each moves with its own MoveKind.
//!
//! Sites are found on the release script after Oxc and before the WebGL methods are renamed, the
//! same text for every alias choice: where the alias loop goes, a script without the loop has a
//! barrier (`/*@B@*/`) instead, so the statement runs end there either way. Markers already in the
//! script (the author's groups, the barrier) are never inside a found site, and a statement that
//! holds one is never a member.
//!
//! The kinds:
//! - statements: runs of statements (and of a statement's comma-separated expressions, and of a
//!   declaration's declarators) that are pairwise independent: what each reads and writes, by
//!   variable, plus one location for everything else (the heap: properties, and the variables a
//!   function captures). A call writes the heap, except Math's and the calls that only create or
//!   look up (`create*`, `getUniformLocation`, ..., `js_pure_calls`), which read it; `await`,
//!   `yield`, control flow, function declarations and classes end a run. A variable that something
//!   else than its name may reach is on the heap too: a property of an object of a `with`, of
//!   `window` or of `arguments`, a global the page has and the script never sets (`Captures`).
//!   Making a number or a string of an object (`a*2`, `a+b`, `a<b`) reads the heap, as an array's has
//!   its elements; not of a variable that no write gives an object (`Objects`).
//! - decls: runs of function declarations (hoisted: any order).
//! - keys: an object literal's properties, when their values are independent and the script
//!   never lists an object's keys (`Object`, `JSON`, `Reflect`, `for in`).
//! - operands: `*`, `&`, `|`, `^`, `==`, `!=`, `===`, `!==` and comparisons (flipped), `+` of two
//!   numbers; both operands write nothing.
//! - commas: `a(),b()` / `a();b()`, and as the body of a loop or of an `if` without `else`
//!   `a(),b()` / `{a();b()}`.
//! - choices: a number with an exponent written without one (`1e3` / `1000`, literal_spellings),
//!   a string in the other quotes (`'a'` / `"a"` / `` `a` ``), the arguments of the
//!   WebGL calls that annotations stand for, and a WebGL call's booleans (webgl_arguments).

mod webgl_arguments;

pub use webgl_arguments::covers;

use crate::annotations::{AutoSite, Group, GroupKind, SiteKind, marker};
use crate::glsl::parse::Result;
use crate::page::ALIAS_SENTINELS;
use oxc::allocator::{Allocator, Vec as ArenaVec};
use oxc::ast::ast::*;
use oxc::ast_visit::{Visit, walk};
use oxc::parser::Parser;
use oxc::semantic::{ScopeFlags, ScopeId, Scoping, SemanticBuilder, SymbolId};
use oxc::span::{GetSpan, SourceType, Span};
use std::collections::HashSet;

/// Where the alias loop goes when there is none (page::aliases::expand_alias_marker).
pub const BARRIER: &str = "/*@B@*/";

/// What the finders look for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteOptions {
    pub kinds: Vec<SiteKind>,
    /// functions and methods that only read (js_pure_calls), like the built-in `create*`
    pub pure_calls: Vec<String>,
    /// numbers with an exponent may print without one (literal_spellings)
    pub literal_spellings: bool,
    /// the context is WebGL 2's, which has more usages of a buffer
    pub webgl2: bool,
    /// the variables that the markup's event handlers name
    pub html_names: Vec<String>,
}

/// A site: its members' byte ranges in the script (in source order), separated there by what
/// the AutoSite says (with only whitespace around it), and how it prints. With the AutoSite's
/// `alts`: one member, whose text is `alts[0]`, that prints as one of the alts.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub kind: GroupKind,
    pub site: AutoSite,
    pub members: Vec<(usize, usize)>,
}

impl Site {
    fn start(&self) -> usize {
        self.members[0].0
    }
    fn end(&self) -> usize {
        self.members.last().unwrap().1
    }
    fn reorder(members: Vec<(usize, usize)>, site: AutoSite) -> Site {
        Site { kind: GroupKind::Reorder, site, members }
    }
}

/// The script with the found sites' markers, and their groups (numbered from `base`).
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub text: String,
    pub groups: Vec<Group>,
}

/// The script's sites, marked (groups numbered from `base`), and the barrier gone.
pub fn mark(js: &str, base: usize, opts: &SiteOptions) -> Result<Found> {
    let sites = if opts.kinds.is_empty() { Vec::new() } else { find(js, opts)? };
    let found = mark_sites(js, base, sites);
    Ok(Found { text: drop_barriers(&found.text), groups: found.groups })
}

/// The script without its barriers, and without the empty statement a barrier leaves where the
/// minifier made it a statement of its own (`a();/*@B@*/;for(...)` becomes `a();for(...)`): after
/// `;` or `{`, or at the start, the `;` after a barrier goes with it. Elsewhere (after an
/// expression) that `;` ends a statement and stays.
pub fn drop_barriers(js: &str) -> String {
    let mut out = String::with_capacity(js.len());
    let mut rest = js;
    while let Some(i) = rest.find(BARRIER) {
        out.push_str(&rest[..i]);
        rest = &rest[i + BARRIER.len()..];
        let empty_before = matches!(out.trim_end().as_bytes().last(), None | Some(b';' | b'{'));
        if empty_before && rest.starts_with(';') {
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The sites of the kinds asked for.
pub fn find(js: &str, opts: &SiteOptions) -> Result<Vec<Site>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::script()).parse();
    if parsed.diagnostics.has_errors() {
        return Err(format!("the script's sites: the script doesn't parse: {:?}", parsed.diagnostics.first()));
    }
    let program = parsed.program;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.scoping();
    let mut cx = Cx {
        scoping,
        js,
        captured: HashSet::new(),
        window: Window::default(),
        reads_run: false,
        hidden: HashSet::new(),
        objects: HashSet::new(),
        object_calls: HashSet::new(),
        pure_calls: opts.pure_calls.iter().cloned().collect(),
    };
    let context = webgl_arguments::context(&program, &cx);
    let mut caps = Captures {
        cx: &cx,
        context,
        found: HashSet::new(),
        hidden: HashSet::new(),
        window: Window { handlers: opts.html_names.iter().cloned().collect(), ..Window::default() },
        lists_keys: false,
        reads_run: false,
        with: 0,
        any_with: 0,
    };
    caps.visit_program(&program);
    let (captured, hidden, window, lists_keys, reads_run) = (caps.found, caps.hidden, caps.window, caps.lists_keys, caps.reads_run);
    (cx.captured, cx.hidden, cx.window, cx.reads_run) = (captured, hidden, window, reads_run);
    // what is set to one of these may be one itself: until no more are
    loop {
        let mut o = Objects { cx: &cx, objects: cx.objects.clone(), object_calls: cx.object_calls.clone() };
        o.visit_program(&program);
        let (objects, object_calls) = (o.objects, o.object_calls);
        let done = objects.len() + object_calls.len() == cx.objects.len() + cx.object_calls.len();
        (cx.objects, cx.object_calls) = (objects, object_calls);
        if done {
            break;
        }
    }
    let mut f = Finder { cx: &cx, opts, sites: Vec::new(), keys: !lists_keys, taken: HashSet::new() };
    if f.on(SiteKind::Choices) {
        for (span, alts) in webgl_arguments::find(&program, &cx, opts.webgl2) {
            f.taken.insert(span);
            f.choice(span, alts);
        }
    }
    f.visit_program(&program);
    Ok(f.sites)
}

// ---- effects

/// A variable: declared (its symbol) or a global (its name).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Sym(SymbolId),
    Global(String),
}

/// What evaluating some code reads and writes. heap: properties, and the variables some function
/// captures (any call may touch them). barrier: code nothing moves across.
#[derive(Clone, Debug, Default)]
struct Fx {
    reads: HashSet<Key>,
    writes: HashSet<Key>,
    heap_r: bool,
    heap_w: bool,
    barrier: bool,
}

impl Fx {
    fn barrier() -> Fx {
        Fx { barrier: true, ..Fx::default() }
    }

    fn conflicts(&self, o: &Fx) -> bool {
        self.barrier
            || o.barrier
            || self.writes.iter().any(|k| o.reads.contains(k) || o.writes.contains(k))
            || o.writes.iter().any(|k| self.reads.contains(k))
            || (self.heap_w && (o.heap_r || o.heap_w))
            || (o.heap_w && self.heap_r)
    }

    /// Writes nothing (reads may move past each other).
    fn pure(&self) -> bool {
        !self.barrier && self.writes.is_empty() && !self.heap_w
    }
}

/// What the script does with the page's globals.
#[derive(Default)]
struct Window {
    /// every global is on the heap: the script has a `with` (inside one a global may be the object's
    /// property)
    globals: bool,
    /// and every variable declared with `var` outside functions: any may be reached as a property of `window`
    vars: bool,
    /// the names reached as `window.name`
    names: HashSet<String>,
    /// the globals the script sets
    set: HashSet<String>,
    /// the names that event handlers written as markup have, which `let` and `const` don't hide
    handlers: HashSet<String>,
    /// everything is on the heap (`eval`, `Function`, other code in a string)
    all: bool,
    /// the properties the script sets of any object, which may be `Math`, and whether it gives `Math`
    /// others that aren't known
    properties: HashSet<String>,
    any_property: bool,
}

/// The names of the global object.
const WINDOWS: [&str; 6] = ["window", "self", "globalThis", "top", "parent", "frames"];

/// The page's own globals that no call changes (besides those with a capital: classes, `Math`).
const FIXED_GLOBALS: [&str; 24] = [
    "document", "window", "self", "globalThis", "navigator", "performance", "screen", "crypto", "undefined", "arguments", "innerWidth",
    "innerHeight", "devicePixelRatio", "isNaN", "isFinite", "parseInt", "parseFloat", "requestAnimationFrame", "setTimeout", "setInterval",
    "fetch", "atob", "btoa", "alert",
];

/// The page's globals that are no objects.
const PRIMITIVE_GLOBALS: [&str; 6] = ["undefined", "NaN", "Infinity", "innerWidth", "innerHeight", "devicePixelRatio"];

struct Cx<'s> {
    scoping: &'s Scoping,
    js: &'s str,
    /// variables some function other than their own reads or writes, or an object has as a property
    captured: HashSet<Key>,
    window: Window,
    /// reading a property or converting an object may run the script's code (a getter, an iterator, a
    /// `toString`)
    reads_run: bool,
    /// variables that an object may have as a property (by `with` or `arguments`): their name may mean the
    /// property, or the property's writes them
    hidden: HashSet<Key>,
    /// variables that some write may give an object (`Objects`)
    objects: HashSet<Key>,
    /// variables that a call may get an object from: not only the script's functions that return none
    object_calls: HashSet<Key>,
    pure_calls: HashSet<String>,
}

impl Cx<'_> {
    /// The function (or the program) a scope belongs to.
    fn function_of(&self, mut sc: ScopeId) -> ScopeId {
        loop {
            if self.scoping.scope_flags(sc).is_function() {
                return sc;
            }
            match self.scoping.scope_parent_id(sc) {
                Some(p) => sc = p,
                None => return sc,
            }
        }
    }

    fn key(&self, it: &IdentifierReference) -> Option<(Key, ScopeId)> {
        let r = self.scoping.get_reference(it.reference_id.get()?);
        let key = match r.symbol_id() {
            Some(s) => Key::Sym(s),
            None => Key::Global(it.name.to_string()),
        };
        Some((key, r.scope_id()))
    }

    /// Whether a variable is on the heap: a call, or an object it is a property of, may reach it.
    fn on_heap(&self, key: &Key) -> bool {
        let global = matches!(key, Key::Global(n) if self.window.globals
            || (!self.window.set.contains(n) && !n.starts_with(char::is_uppercase) && !FIXED_GLOBALS.contains(&n.as_str())));
        global || self.captured.contains(key) || self.window_has(key)
    }

    /// Whether a variable may be reached as a property of `window`, or by any name (`eval`).
    fn window_has(&self, key: &Key) -> bool {
        let w = &self.window;
        let name = match key {
            _ if w.all => return true,
            Key::Global(n) => n.as_str(),
            // a `var` outside functions is a property of `window`; `let` and `const` aren't
            Key::Sym(s) if self.scoping.symbol_scope_id(*s) != self.scoping.root_scope_id() => return false,
            Key::Sym(s) if self.scoping.symbol_flags(*s).is_block_scoped() => return w.handlers.contains(self.scoping.symbol_name(*s)),
            Key::Sym(s) => self.scoping.symbol_name(*s),
        };
        // (an event's handler is called by the call that sends the event)
        w.vars || name.starts_with("on") || name == "location" || w.names.contains(name) || w.handlers.contains(name)
    }

    fn text(&self, span: Span) -> &str {
        &self.js[span.start as usize..span.end as usize]
    }

    fn is_global(&self, id: &IdentifierReference) -> bool {
        self.key(id).is_some_and(|(k, _)| matches!(k, Key::Global(_)))
    }

    /// What a call does to the heap: (reads, writes).
    fn call(&self, callee: &Expression) -> (bool, bool) {
        const PURE_FUNCTIONS: [&str; 7] = ["isNaN", "isFinite", "parseInt", "parseFloat", "Number", "String", "Boolean"];
        match callee.without_parentheses() {
            Expression::StaticMemberExpression(m) => {
                let prop = m.property.name.as_str();
                if let Expression::Identifier(o) = &m.object
                    && self.is_global(o)
                    && (o.name == "Math" || (o.name == "String" && prop == "fromCharCode"))
                {
                    // (the script's own `Math.random` may count its calls)
                    let own = self.window.any_property || self.window.properties.contains(prop);
                    return (own, own);
                }
                let reads = prop.starts_with("create")
                    || matches!(
                        prop,
                        "getUniformLocation"
                            | "getAttribLocation"
                            | "getBindGroupLayout"
                            | "getPreferredCanvasFormat"
                            | "getContext"
                            | "now"
                    )
                    || self.pure_calls.contains(prop);
                if reads { (true, false) } else { (true, true) }
            }
            Expression::Identifier(id) if self.is_global(id) && PURE_FUNCTIONS.contains(&id.name.as_str()) => (false, false),
            Expression::Identifier(id) if self.pure_calls.contains(id.name.as_str()) => (true, false),
            _ => (true, true),
        }
    }

    /// What `new callee(..)` does to the heap: typed arrays and the plain constructors create.
    fn new_call(&self, callee: &Expression) -> (bool, bool) {
        match callee.without_parentheses() {
            Expression::Identifier(id)
                if self.is_global(id) && (id.name.ends_with("Array") || matches!(id.name.as_str(), "Object" | "Map" | "Set")) =>
            {
                (false, false)
            }
            c => self.call(c),
        }
    }

    fn fx_of(&self, span: Span, f: impl FnOnce(&mut FxVisitor)) -> Fx {
        let mut v = FxVisitor { cx: self, fx: Fx::default() };
        f(&mut v);
        if self.marked(span) {
            v.fx.barrier = true;
        }
        v.fx.heap_w |= self.reads_run && v.fx.heap_r;
        v.fx
    }

    fn fx_expr(&self, e: &Expression) -> Fx {
        self.fx_of(e.span(), |v| v.visit_expression(e))
    }

    /// An expression whose value is no object: a number, a string, a boolean, null or undefined.
    fn primitive(&self, e: &Expression) -> bool {
        match e.without_parentheses() {
            Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::BinaryExpression(_)
            | Expression::UnaryExpression(_)
            | Expression::UpdateExpression(_) => true,
            Expression::Identifier(id) => self.primitive_variable(id),
            Expression::AssignmentExpression(a) => arithmetic(a) || (a.operator.is_assign() && self.primitive(&a.right)),
            Expression::ConditionalExpression(c) => self.primitive(&c.consequent) && self.primitive(&c.alternate),
            // (`a&&b` is `a` only where that is 0, an empty string, null, ...)
            Expression::LogicalExpression(l) => self.primitive(&l.right) && (l.operator == LogicalOperator::And || self.primitive(&l.left)),
            Expression::SequenceExpression(s) => s.expressions.last().is_some_and(|x| self.primitive(x)),
            // `Math.PI`
            Expression::StaticMemberExpression(m) => {
                matches!(&m.object, Expression::Identifier(o) if o.name == "Math" && self.is_global(o))
                    && m.property.name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            }
            // those that read nothing (Math's, `parseInt`, ...), and the script's own functions
            Expression::CallExpression(c) => {
                self.call(&c.callee) == (false, false)
                    || matches!(&c.callee, Expression::Identifier(id)
                        if self.only_written(id).is_some_and(|k| self.script_sets(&k) && !self.object_calls.contains(&k)))
            }
            _ => false,
        }
    }

    /// Whether a variable never holds an object: no write gives it one.
    fn primitive_variable(&self, id: &IdentifierReference) -> bool {
        let page = matches!(self.key(id), Some((Key::Global(n), _)) if PRIMITIVE_GLOBALS.contains(&n.as_str()));
        self.only_written(id).is_some_and(|k| (page || self.script_sets(&k)) && !self.objects.contains(&k))
    }

    /// (A global the script never sets is an element or anything else of the page's.)
    fn script_sets(&self, key: &Key) -> bool {
        matches!(key, Key::Sym(_)) || matches!(key, Key::Global(n) if self.window.set.contains(n))
    }

    /// The variable, if nothing but the writes of its name gives it a value.
    fn only_written(&self, id: &IdentifierReference) -> Option<Key> {
        let (key, _) = self.key(id)?;
        (!self.hidden.contains(&key) && !self.window_has(&key)).then_some(key)
    }

    /// Whether every return of a function gives a primitive.
    fn returns_primitive(&self, e: &Expression) -> bool {
        match e.without_parentheses() {
            Expression::FunctionExpression(f) => self.function_returns_primitive(f),
            Expression::ArrowFunctionExpression(f) if f.r#async => false,
            Expression::ArrowFunctionExpression(f) => match f.get_function_body() {
                Some(body) => Returns::primitive(self, body),
                None => f.get_expression().is_some_and(|value| self.primitive(value)),
            },
            _ => false,
        }
    }

    fn function_returns_primitive(&self, f: &Function) -> bool {
        !f.r#async && !f.generator && f.body.as_ref().is_some_and(|b| Returns::primitive(self, b))
    }

    /// A primitive, or an array written here of such: nothing the heap has is read to convert it or to go
    /// through it.
    fn plain(&self, e: &Expression) -> bool {
        match e.without_parentheses() {
            Expression::ArrayExpression(a) => a
                .elements
                .iter()
                .all(|x| matches!(x, ArrayExpressionElement::Elision(_)) || x.as_expression().is_some_and(|x| self.plain(x))),
            e => self.primitive(e),
        }
    }

    /// Text that stays where it is: a marker, the alias loop, the context's `with`.
    fn marked(&self, span: Span) -> bool {
        let t = self.text(span);
        t.contains("/*@") || t.contains(crate::page::WEBGL_WITH) || ALIAS_SENTINELS.iter().any(|s| t.contains(s))
    }
}

struct FxVisitor<'c, 's> {
    cx: &'c Cx<'s>,
    fx: Fx,
}

impl FxVisitor<'_, '_> {
    fn access(&mut self, key: Key, read: bool, write: bool) {
        let heap = self.cx.on_heap(&key);
        if read {
            self.fx.heap_r |= heap;
            self.fx.reads.insert(key.clone());
        }
        if write {
            self.fx.heap_w |= heap;
            self.fx.writes.insert(key);
        }
    }
}

/// Whether an operator makes numbers or strings of its operands. (`==` compares an object with null as it is.)
fn converts(it: &BinaryExpression) -> bool {
    use BinaryOperator as B;
    match it.operator {
        B::StrictEquality | B::StrictInequality | B::In | B::Instanceof => false,
        B::Equality | B::Inequality => ![&it.left, &it.right].iter().any(|e| matches!(e, Expression::NullLiteral(_))),
        _ => true,
    }
}

/// Whether an assignment computes with what the variable had (`+=`): it gives a number or a string.
fn arithmetic(it: &AssignmentExpression) -> bool {
    !it.operator.is_assign() && !it.operator.is_logical()
}

impl FxVisitor<'_, '_> {
    /// A value made a number, a string or a property's name: of an object that reads what it has (the
    /// number or the text of an array is its elements').
    fn convert(&mut self, e: &Expression) {
        self.fx.heap_r |= !self.cx.plain(e);
    }

    /// Arguments a built-in function converts or goes through.
    fn converted(&mut self, args: &[Argument]) {
        args.iter().filter_map(|a| a.as_expression()).for_each(|e| self.convert(e));
    }

    fn convert_variable(&mut self, id: &IdentifierReference) {
        self.fx.heap_r |= !self.cx.primitive_variable(id);
    }
}

impl<'a> Visit<'a> for FxVisitor<'_, '_> {
    // a function made here runs later: making it reads and writes nothing
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_class(&mut self, _: &Class<'a>) {
        self.fx.barrier = true;
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(r) = it.reference_id.get() else { return };
        let r = self.cx.scoping.get_reference(r);
        let (read, write) = (r.is_read(), r.is_write());
        if let Some((key, _)) = self.cx.key(it) {
            self.access(key, read, write);
        }
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if let Some(s) = it.symbol_id.get() {
            self.access(Key::Sym(s), false, true);
        }
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        self.fx.heap_r = true;
        walk::walk_static_member_expression(self, it);
    }
    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        self.fx.heap_r = true;
        walk::walk_computed_member_expression(self, it);
    }
    fn visit_private_field_expression(&mut self, it: &PrivateFieldExpression<'a>) {
        self.fx.heap_r = true;
        walk::walk_private_field_expression(self, it);
    }

    // going through an object reads it, and may move an iterator on
    fn visit_spread_element(&mut self, it: &SpreadElement<'a>) {
        self.fx.heap_r = true;
        self.fx.heap_w |= !self.cx.plain(&it.argument);
        walk::walk_spread_element(self, it);
    }
    fn visit_array_pattern(&mut self, it: &ArrayPattern<'a>) {
        self.fx.heap_r = true;
        self.fx.heap_w = true;
        walk::walk_array_pattern(self, it);
    }
    fn visit_object_pattern(&mut self, it: &ObjectPattern<'a>) {
        self.fx.heap_r = true;
        walk::walk_object_pattern(self, it);
    }

    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        it.expressions.iter().for_each(|e| self.convert(e));
        walk::walk_template_literal(self, it);
    }
    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        if converts(it) {
            self.convert(&it.left);
            self.convert(&it.right);
        }
        self.fx.heap_r |= matches!(it.operator, BinaryOperator::In | BinaryOperator::Instanceof);
        walk::walk_binary_expression(self, it);
    }
    fn visit_property_key(&mut self, it: &PropertyKey<'a>) {
        if let Some(computed) = it.as_expression() {
            self.convert(computed);
        }
        walk::walk_property_key(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left {
            if arithmetic(it) {
                self.convert_variable(id);
                self.convert(&it.right);
            }
        } else {
            self.fx.heap_w = true;
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &it.argument {
            self.convert_variable(id);
        } else {
            self.fx.heap_w = true;
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        match it.operator {
            UnaryOperator::Delete => self.fx.heap_w = true,
            UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus | UnaryOperator::BitwiseNot => self.convert(&it.argument),
            _ => {}
        }
        walk::walk_unary_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let (r, w) = self.cx.call(&it.callee);
        self.fx.heap_r |= r;
        self.fx.heap_w |= w;
        if !r {
            self.converted(&it.arguments);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        let (r, w) = self.cx.new_call(&it.callee);
        self.fx.heap_r |= r;
        self.fx.heap_w |= w;
        self.converted(&it.arguments);
        walk::walk_new_expression(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
        self.fx.heap_r = true;
        self.fx.heap_w = true;
        walk::walk_tagged_template_expression(self, it);
    }

    fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
        self.fx.barrier = true;
    }
    fn visit_yield_expression(&mut self, _: &YieldExpression<'a>) {
        self.fx.barrier = true;
    }
    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.fx.barrier = true;
    }
}

/// Whether all of a function's own returns give a primitive.
struct Returns<'c, 's> {
    cx: &'c Cx<'s>,
    primitive: bool,
}

impl Returns<'_, '_> {
    fn primitive(cx: &Cx, body: &FunctionBody) -> bool {
        let mut r = Returns { cx, primitive: true };
        r.visit_function_body(body);
        r.primitive
    }
}

impl<'a> Visit<'a> for Returns<'_, '_> {
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
        self.primitive &= it.argument.as_ref().is_none_or(|e| self.cx.primitive(e));
    }
}

/// `Cx::objects` and `Cx::object_calls`, as far as is known yet: parameters, what a pattern or a loop sets,
/// and what is set to what may be one.
struct Objects<'c, 's> {
    cx: &'c Cx<'s>,
    objects: HashSet<Key>,
    object_calls: HashSet<Key>,
}

impl Objects<'_, '_> {
    /// A variable set to a value, or to something unknown.
    fn set(&mut self, key: Option<Key>, value: Option<&Expression>) {
        if !value.is_some_and(|e| self.cx.primitive(e)) {
            self.objects.extend(key.clone());
        }
        if !value.is_some_and(|e| self.cx.returns_primitive(e)) {
            self.object_calls.extend(key);
        }
    }
}

impl<'a> Visit<'a> for Objects<'_, '_> {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.set(it.symbol_id.get().map(Key::Sym), None);
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if it.reference_id.get().is_some_and(|r| self.cx.scoping.get_reference(r).is_write()) {
            self.set(self.cx.key(it).map(|k| k.0), None);
        }
    }
    fn visit_for_statement_left(&mut self, it: &ForStatementLeft<'a>) {
        if let ForStatementLeft::VariableDeclaration(d) = it {
            d.declarations.iter().for_each(|d| self.visit_binding_pattern(&d.id));
        }
        walk::walk_for_statement_left(self, it);
    }
    fn visit_function(&mut self, it: &Function<'a>, _: ScopeFlags) {
        let key = it.id.as_ref().and_then(|id| id.symbol_id.get()).map(Key::Sym);
        self.objects.extend(key.clone());
        if !self.cx.function_returns_primitive(it) {
            self.object_calls.extend(key);
        }
        // (one declared in a block also sets the variable of its name outside)
        if let Some(id) = it.id.as_ref().filter(|_| it.is_declaration()) {
            let scoping = self.cx.scoping;
            let block = id.symbol_id.get().map(|s| scoping.symbol_scope_id(s)).filter(|&s| scoping.scope_flags(s).is_block());
            for scope in block.into_iter().flat_map(|s| scoping.scope_ancestors(s).skip(1)) {
                self.set(scoping.get_binding(scope, id.name).map(Key::Sym), None);
            }
            if block.is_some() {
                self.set(Some(Key::Global(id.name.to_string())), None);
            }
        }
        self.visit_formal_parameters(&it.params);
        it.body.iter().for_each(|b| self.visit_function_body(b));
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        match (&it.id, &it.init) {
            (BindingPattern::BindingIdentifier(id), Some(value)) => self.set(id.symbol_id.get().map(Key::Sym), Some(value)),
            // (`var a;` sets nothing)
            (BindingPattern::BindingIdentifier(_), None) => {}
            (pattern, _) => self.visit_binding_pattern(pattern),
        }
        it.init.iter().for_each(|e| self.visit_expression(e));
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        match &it.left {
            AssignmentTarget::AssignmentTargetIdentifier(_) if arithmetic(it) => {}
            AssignmentTarget::AssignmentTargetIdentifier(id) => self.set(self.cx.key(id).map(|k| k.0), Some(&it.right)),
            target => self.visit_assignment_target(target),
        }
        self.visit_expression(&it.right);
    }
    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        // (`a++` gives a number)
        if !matches!(it.argument, SimpleAssignmentTarget::AssignmentTargetIdentifier(_)) {
            walk::walk_update_expression(self, it);
        }
    }
}

/// The variables that something else than their own function's code may reach, and what else the
/// script does that its statements' order may matter to: whether it lists an object's keys anywhere.
struct Captures<'c, 's> {
    cx: &'c Cx<'s>,
    /// the WebGL context (webgl_arguments::context), which has no property with a declared variable's
    /// name (page::reserve_loop_keys)
    context: Option<Key>,
    found: HashSet<Key>,
    /// `Cx::hidden`
    hidden: HashSet<Key>,
    window: Window,
    lists_keys: bool,
    reads_run: bool,
    /// how many `with`s on other objects this is in, and on any
    with: usize,
    any_with: usize,
}

impl Captures<'_, '_> {
    fn is_window(&self, e: &Expression) -> bool {
        match e.without_parentheses() {
            Expression::ThisExpression(_) => true,
            Expression::Identifier(id) => WINDOWS.contains(&id.name.as_str()) && self.cx.is_global(id),
            _ => false,
        }
    }

    /// `Math`, or `String`, whose functions `Cx::call` knows.
    fn is_built_in(&self, e: &Expression) -> bool {
        matches!(e.without_parentheses(), Expression::Identifier(id) if matches!(id.name.as_str(), "Math" | "String") && self.cx.is_global(id))
    }

    /// The names in the event handlers of markup the script writes.
    fn markup(&mut self, text: &str) {
        if text.contains('<') {
            self.window.handlers.extend(crate::page::handler_names(text));
        }
    }

    /// A property that is set or made: one that runs when an object is read or converted.
    fn made(&mut self, name: &str) {
        self.reads_run |= matches!(name, "toString" | "valueOf" | "join");
    }

    fn key_made(&mut self, key: &PropertyKey) {
        if let Some(name) = key.static_name().and_then(|n| n.as_js_str().as_str().map(str::to_string)) {
            self.made(&name);
        }
    }
}

impl<'a> Visit<'a> for Captures<'_, '_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some((key, scope)) = self.cx.key(it) else { return };
        let here = self.cx.function_of(scope);
        let captured = match &key {
            Key::Sym(s) => self.cx.function_of(self.cx.scoping.symbol_scope_id(*s)) != here,
            // a global some function names
            Key::Global(_) => self.cx.scoping.scope_parent_id(here).is_some(),
        };
        if let Key::Global(n) = &key {
            match n.as_str() {
                "Object" | "JSON" | "Reflect" => self.lists_keys = true,
                "eval" | "Function" => self.window.all = true,
                "Proxy" => self.reads_run = true,
                // its elements are the parameters
                "arguments" => {
                    let mut scope = Some(here);
                    while let Some(s) = scope {
                        let names: Vec<Key> = self.cx.scoping.iter_bindings_in(s).map(Key::Sym).collect();
                        self.found.extend(names.iter().cloned());
                        self.hidden.extend(names);
                        scope = self.cx.scoping.scope_parent_id(s);
                    }
                }
                n if WINDOWS.contains(&n) => self.any_global(),
                _ => {}
            }
            if it.reference_id.get().is_some_and(|r| self.cx.scoping.get_reference(r).is_write()) {
                self.window.set.insert(n.clone());
            }
        }
        // inside `with` it may be the object's property
        if self.with > 0 || (self.any_with > 0 && matches!(key, Key::Global(_))) {
            self.hidden.insert(key.clone());
        }
        if captured || self.with > 0 {
            self.found.insert(key);
        }
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        // (`with(o)var a=1` sets o.a)
        if self.with > 0 {
            let key = it.symbol_id.get().map(Key::Sym);
            self.found.extend(key.clone());
            self.hidden.extend(key);
        }
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.any_global();
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        let name = it.property.name.as_str();
        self.reads_run |= matches!(name, "defineProperty" | "defineProperties" | "__defineGetter__" | "iterator" | "toPrimitive");
        if self.is_window(&it.object) {
            self.window.names.insert(name.to_string());
            if WINDOWS.contains(&name) {
                self.any_global();
            }
        } else {
            walk::walk_static_member_expression(self, it);
        }
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        match &it.left {
            AssignmentTarget::StaticMemberExpression(m) => {
                self.made(m.property.name.as_str());
                self.window.properties.insert(m.property.name.to_string());
            }
            AssignmentTarget::ComputedMemberExpression(m) => self.window.any_property |= self.is_built_in(&m.object),
            _ => {}
        }
        walk::walk_assignment_expression(self, it);
    }
    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        self.markup(it.value.as_str().unwrap_or(self.cx.text(it.span)));
    }
    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        self.markup(self.cx.text(it.span));
        walk::walk_template_literal(self, it);
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let name = match it.callee.without_parentheses() {
            Expression::Identifier(id) => id.name.as_str(),
            Expression::StaticMemberExpression(m) => m.property.name.as_str(),
            _ => "",
        };
        let first = it.arguments.first().and_then(|a| a.as_expression()).map(|e| e.without_parentheses());
        // code in a string
        self.window.all |= match first {
            Some(Expression::StringLiteral(s)) if name == "setAttribute" => self.cx.text(s.span)[1..].starts_with("on"),
            Some(Expression::StringLiteral(_) | Expression::TemplateLiteral(_) | Expression::BinaryExpression(_)) => {
                matches!(name, "setTimeout" | "setInterval")
            }
            _ => false,
        };
        // (`Object.assign(Math,..)`)
        self.window.any_property |= it.arguments.iter().filter_map(|a| a.as_expression()).any(|e| self.is_built_in(e));
        walk::walk_call_expression(self, it);
    }
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        self.key_made(&it.key);
        walk::walk_object_property(self, it);
    }
    fn visit_object_method_property(&mut self, it: &ObjectMethodProperty<'a>) {
        self.reads_run |= it.kind != ObjectMethodKind::Method;
        self.key_made(&it.key);
        walk::walk_object_method_property(self, it);
    }
    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        self.reads_run |= it.kind.is_accessor();
        self.key_made(&it.key);
        walk::walk_method_definition(self, it);
    }
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.reads_run |= it.generator;
        walk::walk_function(self, it, flags);
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        // the alias loop lists the WebGL context's keys, no object literal's
        if !ALIAS_SENTINELS.iter().any(|s| self.cx.text(it.span).contains(s)) {
            self.lists_keys = true;
        }
        walk::walk_for_in_statement(self, it);
    }

    fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
        self.window.globals = true;
        let context = matches!(it.object.without_parentheses(), Expression::Identifier(id)
            if self.context.is_some() && self.cx.key(id).map(|k| k.0) == self.context);
        self.visit_expression(&it.object);
        self.with += usize::from(!context);
        self.any_with += 1;
        self.visit_statement(&it.body);
        self.any_with -= 1;
        self.with -= usize::from(!context);
    }
}

impl Captures<'_, '_> {
    /// The global object goes somewhere: any of its properties may be meant.
    fn any_global(&mut self) {
        self.window.globals = true;
        self.window.vars = true;
    }
}

// ---- the finders

struct Finder<'c, 's, 'o> {
    cx: &'c Cx<'s>,
    opts: &'o SiteOptions,
    sites: Vec<Site>,
    /// object key order may change (nothing lists keys)
    keys: bool,
    /// WebGL arguments that have their choices already
    taken: HashSet<Span>,
}

/// One statement of a run: its byte range (without a trailing `;`), its effects, whether it is an
/// expression (it may stand between commas).
struct Item {
    span: (usize, usize),
    fx: Fx,
    expr: bool,
}

fn span_of(s: Span) -> (usize, usize) {
    (s.start as usize, s.end as usize)
}

/// Code that, at the start of a statement, would read as something else.
fn bad_statement_start(t: &str) -> bool {
    t.starts_with('{') || ["function", "class", "async", "let"].iter().any(|w| t.starts_with(w))
}

impl Finder<'_, '_, '_> {
    fn on(&self, k: SiteKind) -> bool {
        self.opts.kinds.contains(&k)
    }

    fn gap(&self, a: (usize, usize), b: (usize, usize)) -> &str {
        self.cx.js[a.1..b.0].trim()
    }

    /// A statement without its trailing `;`.
    fn trimmed(&self, s: Span) -> (usize, usize) {
        let (a, mut b) = span_of(s);
        while b > a && matches!(self.cx.js.as_bytes()[b - 1], b';' | b' ' | b'\n' | b'\r' | b'\t') {
            b -= 1;
        }
        (a, b)
    }

    /// The pairwise independent runs of neighbouring items. A run's items are separated by `;`
    /// or `,` (only `,` when comma_only), and only expressions stand between commas.
    fn runs(&mut self, items: &[Item], comma_only: bool) {
        let mut run: Vec<usize> = Vec::new();
        let mut done: Vec<Vec<usize>> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            if let Some(&last) = run.last() {
                let g = self.gap(items[last].span, it.span);
                let commas = g == "," || run.windows(2).any(|w| self.gap(items[w[0]].span, items[w[1]].span) == ",");
                let fits = !it.fx.barrier
                    && (g == "," || (g == ";" && !comma_only))
                    && !run.iter().any(|&j| items[j].fx.conflicts(&it.fx))
                    && (!commas || (it.expr && run.iter().all(|&j| items[j].expr)));
                if !fits {
                    done.push(std::mem::take(&mut run));
                }
            }
            if !it.fx.barrier {
                run.push(i);
            }
        }
        done.push(run);
        for run in done.into_iter().filter(|r| r.len() >= 2) {
            let members: Vec<(usize, usize)> = run.iter().map(|&i| items[i].span).collect();
            let gaps: Vec<String> = members.windows(2).map(|w| self.gap(w[0], w[1]).to_string()).collect();
            let site = AutoSite { gaps, ..AutoSite::new(SiteKind::Statements, if comma_only { "," } else { ";" }) };
            self.sites.push(Site::reorder(members, site));
        }
    }

    /// A statement list's runs: its statements and the comma-separated expressions of its
    /// expression statements; its function declarations' runs (decls); its comma statements.
    fn statement_runs(&mut self, stmts: &[Statement]) {
        let mut items: Vec<Item> = Vec::new();
        let mut funcs: Vec<(usize, usize, String)> = Vec::new();
        let mut func_runs: Vec<Vec<(usize, usize, String)>> = Vec::new();
        for st in stmts {
            if let Statement::FunctionDeclaration(f) = st
                && !self.cx.marked(f.span)
                && let Some(id) = &f.id
            {
                funcs.push((f.span.start as usize, f.span.end as usize, id.name.to_string()));
                // hoisted: nothing moves past it, but the declarations trade places
                items.push(Item { span: span_of(f.span), fx: Fx::barrier(), expr: false });
                continue;
            }
            if !funcs.is_empty() {
                func_runs.push(std::mem::take(&mut funcs));
            }
            match st {
                Statement::ExpressionStatement(e) => match &e.expression {
                    Expression::SequenceExpression(seq) => {
                        for (n, x) in seq.expressions.iter().enumerate() {
                            let mut fx = self.cx.fx_expr(x);
                            fx.barrier |= n > 0 && bad_statement_start(self.cx.text(x.span()));
                            items.push(Item { span: span_of(x.span()), fx, expr: true });
                        }
                    }
                    x => items.push(Item { span: span_of(x.span()), fx: self.cx.fx_expr(x), expr: true }),
                },
                Statement::VariableDeclaration(d)
                    if matches!(d.kind, VariableDeclarationKind::Var | VariableDeclarationKind::Let | VariableDeclarationKind::Const) =>
                {
                    let fx = self.cx.fx_of(d.span, |v| v.visit_variable_declaration(d));
                    items.push(Item { span: self.trimmed(d.span), fx, expr: false });
                }
                _ => items.push(Item { span: self.trimmed(st.span()), fx: Fx::barrier(), expr: false }),
            }
        }
        if !funcs.is_empty() {
            func_runs.push(funcs);
        }
        if self.on(SiteKind::Statements) {
            self.runs(&items, false);
        }
        if self.on(SiteKind::Decls) {
            for run in func_runs {
                let names: HashSet<&String> = run.iter().map(|f| &f.2).collect();
                let members: Vec<(usize, usize)> = run.iter().map(|f| (f.0, f.1)).collect();
                if members.len() >= 2 && names.len() == members.len() && members.windows(2).all(|w| self.gap(w[0], w[1]).is_empty()) {
                    self.sites.push(Site::reorder(members, AutoSite::new(SiteKind::Decls, "")));
                }
            }
        }
        if self.on(SiteKind::Commas) {
            for st in stmts {
                if let Statement::ExpressionStatement(e) = st
                    && let Expression::SequenceExpression(seq) = &e.expression
                {
                    self.comma_form(seq, ("", ";", ""));
                }
            }
        }
    }

    /// A comma expression's other form (pre, sep, post): its expressions become statements.
    fn comma_form(&mut self, seq: &SequenceExpression, other: (&str, &str, &str)) {
        if self.cx.marked(seq.span) || seq.expressions.iter().skip(1).any(|x| bad_statement_start(self.cx.text(x.span()))) {
            return;
        }
        let members: Vec<(usize, usize)> = seq.expressions.iter().map(|x| span_of(x.span())).collect();
        let forms = vec![(String::new(), ",".to_string(), String::new()), (other.0.to_string(), other.1.to_string(), other.2.to_string())];
        let site = AutoSite { forms, ..AutoSite::new(SiteKind::Commas, ",") };
        self.sites.push(Site { kind: GroupKind::Alternative, site, members });
    }

    /// A loop's or an `if`'s body that is a comma expression: it may be a block. Not when an
    /// `else` follows the body's `;` (an outer `if`'s, as in `if(a)for(;;)b(),c();else d()`).
    fn body_form(&mut self, body: &Statement) {
        if !self.on(SiteKind::Commas) {
            return;
        }
        if let Statement::ExpressionStatement(e) = body
            && let Expression::SequenceExpression(seq) = &e.expression
        {
            let rest = self.cx.js[seq.span.end as usize..].trim_start();
            let rest = rest.strip_prefix(';').unwrap_or(rest).trim_start();
            if !rest.starts_with("else") {
                self.comma_form(seq, ("{", ";", "}"));
            }
        }
    }

    fn operands(&mut self, it: &BinaryExpression) {
        use BinaryOperator as B;
        let (sep, flipped) = match it.operator {
            B::Multiplication
            | B::BitwiseAnd
            | B::BitwiseOR
            | B::BitwiseXOR
            | B::Equality
            | B::Inequality
            | B::StrictEquality
            | B::StrictInequality => (it.operator.as_str(), None),
            B::Addition if numeric(&it.left) && numeric(&it.right) => ("+", None),
            B::LessThan => ("<", Some(">")),
            B::GreaterThan => (">", Some("<")),
            B::LessEqualThan => ("<=", Some(">=")),
            B::GreaterEqualThan => (">=", Some("<=")),
            _ => return,
        };
        // `a*b*c` is `(a*b)*c`: its left operand, moved right, would group the other way
        if let Expression::BinaryExpression(l) = &it.left
            && precedence(l.operator) == precedence(it.operator)
        {
            return;
        }
        if !self.cx.fx_expr(&it.left).pure() || !self.cx.fx_expr(&it.right).pure() {
            return;
        }
        // (the left operand is converted first)
        if self.cx.reads_run && converts(it) && !self.cx.plain(&it.left) && !self.cx.plain(&it.right) {
            return;
        }
        let site = AutoSite { flipped: flipped.map(str::to_string), ..AutoSite::new(SiteKind::Operands, sep) };
        self.sites.push(Site::reorder(vec![span_of(it.left.span()), span_of(it.right.span())], site));
    }

    fn keys(&mut self, it: &ObjectExpression) {
        if it.properties.len() < 2 || self.cx.marked(it.span) {
            return;
        }
        let mut names: HashSet<String> = HashSet::new();
        let mut members = Vec::new();
        let mut fxs: Vec<Fx> = Vec::new();
        for p in &it.properties {
            let (key, span, fx) = match p {
                ObjectPropertyKind::ObjectProperty(p) => (&p.key, p.span, self.cx.fx_expr(&p.value)),
                ObjectPropertyKind::MethodProperty(m) if m.kind == ObjectMethodKind::Method => (&m.key, m.span, Fx::default()),
                _ => return,
            };
            let name = match key {
                PropertyKey::StaticIdentifier(id) => id.name.to_string(),
                PropertyKey::StaticStringLiteral(s) => self.cx.text(s.span).trim_matches(['\'', '"']).to_string(),
                PropertyKey::StaticNumericLiteral(n) => n.value.to_string(),
                _ => return,
            };
            if name == "__proto__" || !names.insert(name) || fx.barrier || fxs.iter().any(|f| f.conflicts(&fx)) {
                return;
            }
            fxs.push(fx);
            members.push(span_of(span));
        }
        self.sites.push(Site::reorder(members, AutoSite::new(SiteKind::Keys, ",")));
    }

    fn literal(&mut self, e: &Expression) {
        let (span, alts) = match e {
            Expression::NumericLiteral(n) if self.opts.literal_spellings => {
                let raw = self.cx.text(n.span);
                // `1000.x` would read the dot as the number's
                let next = self.cx.js.as_bytes().get(n.span.end as usize).copied();
                match decimal_spelling(raw) {
                    Some(d) if next != Some(b'.') => (n.span, vec![raw.to_string(), d]),
                    _ => return,
                }
            }
            Expression::StringLiteral(s) => {
                let raw = self.cx.text(s.span);
                if raw.len() < 2 {
                    return;
                }
                let body = &raw[1..raw.len() - 1];
                if body.contains(['\'', '"', '`', '\\', '\n', '\r', '$']) {
                    return;
                }
                let q = raw.as_bytes()[0];
                // a template right after an expression (or a word) would be a tagged template
                let before = self.cx.js[..s.span.start as usize].trim_end().bytes().last();
                let tag = before
                    .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b')' | b']' | b'}' | b'\'' | b'"' | b'`'));
                let mut alts = vec![raw.to_string()];
                for o in *b"\"'`" {
                    if o != q && !(o == b'`' && tag) {
                        alts.push(format!("{}{body}{}", o as char, o as char));
                    }
                }
                (s.span, alts)
            }
            _ => return,
        };
        self.choice(span, alts);
    }

    /// A place that prints as one of these, the first as written.
    fn choice(&mut self, span: Span, alts: Vec<String>) {
        if alts.len() >= 2 {
            let site = AutoSite { alts, ..AutoSite::new(SiteKind::Choices, "") };
            self.sites.push(Site { kind: GroupKind::Alternative, site, members: vec![span_of(span)] });
        }
    }
}

impl<'a> Visit<'a> for Finder<'_, '_, '_> {
    fn visit_statements(&mut self, it: &ArenaVec<'a, Statement<'a>>) {
        self.statement_runs(it);
        walk::walk_statements(self, it);
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        if self.on(SiteKind::Statements) && it.declarations.len() >= 2 && !self.cx.marked(it.span) {
            let items: Vec<Item> = it
                .declarations
                .iter()
                .map(|d| Item { span: span_of(d.span), fx: self.cx.fx_of(d.span, |v| v.visit_variable_declarator(d)), expr: true })
                .collect();
            self.runs(&items, true);
        }
        walk::walk_variable_declaration(self, it);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        // `if(c)a(),b();else` can't take a block and its `;`
        if it.alternate.is_none() {
            self.body_form(&it.consequent);
        }
        walk::walk_if_statement(self, it);
    }
    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.body_form(&it.body);
        walk::walk_for_statement(self, it);
    }
    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.body_form(&it.body);
        walk::walk_for_in_statement(self, it);
    }
    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.body_form(&it.body);
        walk::walk_for_of_statement(self, it);
    }
    fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
        self.body_form(&it.body);
        walk::walk_while_statement(self, it);
    }

    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        if self.on(SiteKind::Operands) && !self.cx.marked(it.span) {
            self.operands(it);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
        if self.on(SiteKind::Keys) && self.keys {
            self.keys(it);
        }
        walk::walk_object_expression(self, it);
    }

    fn visit_expression(&mut self, it: &Expression<'a>) {
        if self.on(SiteKind::Choices) && !self.taken.contains(&it.span()) && !self.cx.marked(it.span()) {
            self.literal(it);
        }
        walk::walk_expression(self, it);
    }
}

/// A number's spelling without its exponent (`1e3` -> `1000`, `2.5e-4` -> `.00025`), when it has
/// one and the other is at most 6 characters longer.
fn decimal_spelling(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("0x") || lower.starts_with("0b") || lower.starts_with("0o") || raw.contains('_') || raw.ends_with('n') {
        return None;
    }
    let (mant, exp) = lower.split_once('e')?;
    let exp: i32 = exp.parse().ok()?;
    let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
    let digits = format!("{int}{frac}");
    // the decimal point after `point` digits
    let point = int.len() as i32 + exp;
    if !(-12..=24).contains(&point) {
        return None;
    }
    let s = if point <= 0 {
        format!(".{}{}", "0".repeat((-point) as usize), digits)
    } else if point as usize >= digits.len() {
        format!("{digits}{}", "0".repeat(point as usize - digits.len()))
    } else {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    };
    let s = s.trim_start_matches('0');
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s };
    let s = if s.is_empty() || s == "." { "0".to_string() } else { s.to_string() };
    (s.len() <= raw.len() + 6 && s.parse::<f64>().ok()? == raw.parse::<f64>().ok()?).then_some(s)
}

/// Whether an expression is always a number (or NaN): `+` of two of them is commutative.
fn numeric(e: &Expression) -> bool {
    use BinaryOperator as B;
    match e {
        Expression::NumericLiteral(_) => true,
        Expression::ParenthesizedExpression(p) => numeric(&p.expression),
        Expression::UnaryExpression(u) => {
            matches!(u.operator, UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus | UnaryOperator::BitwiseNot)
        }
        Expression::BinaryExpression(b) => match b.operator {
            B::Addition => numeric(&b.left) && numeric(&b.right),
            B::Subtraction
            | B::Multiplication
            | B::Division
            | B::Remainder
            | B::Exponential
            | B::BitwiseAnd
            | B::BitwiseOR
            | B::BitwiseXOR
            | B::ShiftLeft
            | B::ShiftRight
            | B::ShiftRightZeroFill => true,
            _ => false,
        },
        Expression::ConditionalExpression(c) => numeric(&c.consequent) && numeric(&c.alternate),
        Expression::StaticMemberExpression(m) => matches!(&m.object, Expression::Identifier(o) if o.name == "Math"),
        Expression::CallExpression(c) => {
            matches!(&c.callee, Expression::StaticMemberExpression(m) if matches!(&m.object, Expression::Identifier(o) if o.name == "Math"))
        }
        _ => false,
    }
}

/// The binary operators' precedence (higher binds tighter).
fn precedence(op: BinaryOperator) -> u8 {
    use BinaryOperator as B;
    match op {
        B::BitwiseOR => 1,
        B::BitwiseXOR => 2,
        B::BitwiseAnd => 3,
        B::Equality | B::Inequality | B::StrictEquality | B::StrictInequality => 4,
        B::LessThan | B::GreaterThan | B::LessEqualThan | B::GreaterEqualThan | B::In | B::Instanceof => 5,
        B::ShiftLeft | B::ShiftRight | B::ShiftRightZeroFill => 6,
        B::Addition | B::Subtraction => 7,
        B::Multiplication | B::Division | B::Remainder => 8,
        B::Exponential => 9,
    }
}

/// The markers already in the script: (start, end) of each `/*@...@*/` and the barrier.
fn existing_marks(js: &str) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let mut from = 0;
    while let Some(k) = js[from..].find("/*@") {
        let at = from + k;
        let Some(e) = js[at..].find("@*/") else { break };
        v.push((at, at + e + 3));
        from = at + e + 3;
    }
    v
}

/// The sites that fit (members in order, apart, separated by what the site says alone; no marker
/// inside; nested in one member of any site they overlap), marked. None right after a `/`: with its
/// marker that would be a line comment.
pub(crate) fn mark_sites(js: &str, base: usize, mut sites: Vec<Site>) -> Found {
    let marks = existing_marks(js);
    let fits = |s: &Site| -> bool {
        if s.members.is_empty() || s.members.iter().any(|&(a, b)| a >= b || b > js.len() || js[..a].ends_with('/')) {
            return false;
        }
        let alts = &s.site.alts;
        if alts.is_empty() {
            if s.members.len() < 2
                || s.members.windows(2).enumerate().any(|(i, w)| w[0].1 > w[1].0 || js[w[0].1..w[1].0].trim() != s.site.gap(i))
            {
                return false;
            }
        } else if s.members.len() != 1 || alts.len() < 2 || js[s.start()..s.end()] != alts[0] {
            return false;
        }
        !marks.iter().any(|&(a, b)| a < s.end() && b > s.start())
    };
    sites.retain(fits);
    // outer sites first, then in source order: the numbering doesn't depend on the finders' order
    sites.sort_by(|a, b| {
        (a.start(), std::cmp::Reverse(a.end())).cmp(&(b.start(), std::cmp::Reverse(b.end()))).then(format!("{a:?}").cmp(&format!("{b:?}")))
    });
    sites.dedup_by(|a, b| a.members == b.members);
    // properly nested: a site inside another lies within one of its members
    let mut kept: Vec<Site> = Vec::new();
    for s in sites {
        let ok = kept
            .iter()
            .all(|o| s.start() >= o.end() || s.end() <= o.start() || o.members.iter().any(|&(a, b)| s.start() >= a && s.end() <= b));
        if ok {
            kept.push(s);
        }
    }
    // the markers: (position, order, text). The text keeps what separates the members, at the end
    // of the member before (the marked script parses as the script did; resolve drops it). At one
    // position closes come first (the inner one first), then the boundaries, then the opens (the
    // outer one first).
    let mut events: Vec<(usize, (u8, usize), String)> = Vec::new();
    for (k, s) in kept.iter().enumerate() {
        let g = base + k;
        let n = s.members.len();
        events.push((s.start(), (2, k), marker(g, 0)));
        for (i, m) in s.members.iter().enumerate().skip(1) {
            events.push((m.0, (1, k), marker(g, i)));
        }
        events.push((s.end(), (0, usize::MAX - k), marker(g, n)));
    }
    events.sort_by_key(|e| (e.0, e.1));
    let mut text = String::with_capacity(js.len() + events.len() * 10);
    let mut at = 0;
    for (pos, _, m) in events {
        text.push_str(&js[at..pos]);
        text.push_str(&m);
        at = pos;
    }
    text.push_str(&js[at..]);
    let groups = kept.into_iter().map(|s| Group::auto(s.kind, s.members.len(), s.site)).collect();
    Found { text, groups }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::Annotations;

    fn site(kind: SiteKind, sep: &str, flipped: Option<&str>, members: &[(usize, usize)]) -> Site {
        Site::reorder(members.to_vec(), AutoSite { flipped: flipped.map(Into::into), ..AutoSite::new(kind, sep) })
    }

    #[test]
    fn barriers_leave_no_empty_statements() {
        let b = BARRIER;
        for (js, want) in [
            (format!("a=g();{b};for(j in g)g[j]=g[j];{b};with(g)f()"), "a=g();for(j in g)g[j]=g[j];with(g)f()"),
            (format!("{b};a()"), "a()"),
            (format!("{{{b};a()}}"), "{a()}"),
            // after an expression the `;` ends its statement
            (format!("x=function(){{}}{b};y()"), "x=function(){};y()"),
            (format!("a(){b};b()"), "a();b()"),
            (format!("a();{b}b()"), "a();b()"),
        ] {
            assert_eq!(drop_barriers(&js), want, "{js}");
        }
    }

    fn span(js: &str, part: &str) -> (usize, usize) {
        let a = js.find(part).unwrap();
        (a, a + part.len())
    }

    #[test]
    fn marks_nested_sites_and_resolves_them_as_chosen() {
        let js = "f(a*b);g(c<d)";
        let sites = vec![
            site(SiteKind::Operands, "*", None, &[span(js, "a"), span(js, "b")]),
            site(SiteKind::Statements, ";", None, &[span(js, "f(a*b)"), span(js, "g(c<d)")]),
            site(SiteKind::Operands, "<", Some(">"), &[span(js, "c"), span(js, "d")]),
        ];
        let found = mark_sites(js, 3, sites);
        assert_eq!(found.groups.len(), 3);
        let mut ann = Annotations::default();
        // three groups of the author's before them
        for _ in 0..3 {
            ann.groups.push(Group { kind: GroupKind::Reorder, members: 2, js: true, at: String::new(), auto: None, found: false });
        }
        ann.groups.extend(found.groups.clone());
        let mut choices = ann.identity();
        assert_eq!(ann.resolve(&found.text, &choices).unwrap(), js);
        // the statements trade places, both operand pairs too
        for c in &mut choices[3..6] {
            *c = vec![1, 0];
        }
        assert_eq!(ann.resolve(&found.text, &choices).unwrap(), "g(d>c);f(b*a)");
    }

    #[test]
    fn glues_words_and_operators_back() {
        // `return a+ +b` with the operands swapped: `return +b+a`; words kept apart
        let js = "return a+ +b";
        let found = mark_sites(js, 0, vec![site(SiteKind::Operands, "+", None, &[span(js, "a"), span(js, "+b")])]);
        let mut ann = Annotations::default();
        ann.groups.extend(found.groups);
        assert_eq!(ann.resolve(&found.text, &ann.identity()).unwrap(), "return a+ +b");
        assert_eq!(ann.resolve(&found.text, &[vec![1, 0]]).unwrap(), "return +b+a");
        let js = "typeof a*b";
        let found = mark_sites(js, 0, vec![site(SiteKind::Operands, "*", None, &[span(js, "a"), span(js, "b")])]);
        let mut ann = Annotations::default();
        ann.groups.extend(found.groups);
        assert_eq!(ann.resolve(&found.text, &[vec![1, 0]]).unwrap(), "typeof b*a");
    }

    #[test]
    fn drops_sites_that_cross_or_hold_markers() {
        let js = "a;/*@0.1@*/b;c";
        // across the author's marker
        let found = mark_sites(
            js,
            1,
            vec![site(SiteKind::Statements, ";", None, &[span(js, "a"), (js.find('b').unwrap(), js.find('b').unwrap() + 1)])],
        );
        assert!(found.groups.is_empty() && found.text == js);
        // a separator that isn't the site's
        let js = "a,b";
        let found = mark_sites(js, 0, vec![site(SiteKind::Operands, "*", None, &[(0, 1), (2, 3)])]);
        assert!(found.groups.is_empty());
        // overlapping without nesting: the outer one wins
        let js = "a*b*c";
        let found = mark_sites(
            js,
            0,
            vec![site(SiteKind::Operands, "*", None, &[(0, 3), (4, 5)]), site(SiteKind::Operands, "*", None, &[(2, 3), (4, 5)])],
        );
        assert_eq!(found.groups.len(), 1);
    }

    fn all() -> SiteOptions {
        SiteOptions {
            kinds: vec![SiteKind::Statements, SiteKind::Decls, SiteKind::Operands, SiteKind::Commas, SiteKind::Choices, SiteKind::Keys],
            pure_calls: Vec::new(),
            literal_spellings: true,
            webgl2: false,
            html_names: Vec::new(),
        }
    }

    /// Every print of the script's sites (each group's choices one by one, the others as written)
    /// and whether each parses.
    fn variants(js: &str, opts: &SiteOptions) -> (Found, Vec<String>) {
        let found = mark(js, 0, opts).unwrap();
        let mut ann = Annotations::default();
        ann.groups.extend(found.groups.clone());
        let mut out = Vec::new();
        for g in 0..ann.groups.len() {
            let n = ann.groups[g].options();
            let orders: Vec<Vec<usize>> = match ann.groups[g].kind {
                GroupKind::Reorder => vec![(0..n).rev().collect()],
                GroupKind::Alternative => (1..n).map(|k| vec![k]).collect(),
            };
            for o in orders {
                let mut c = ann.identity();
                c[g] = o;
                out.push(ann.resolve(&found.text, &c).unwrap());
            }
        }
        for v in out.iter().chain([&found.text]) {
            let allocator = Allocator::default();
            let p = Parser::new(&allocator, v, SourceType::script()).parse();
            assert!(!p.diagnostics.has_errors(), "doesn't parse: {v}");
        }
        assert_eq!(ann.resolve(&found.text, &ann.identity()).unwrap(), js);
        (found, out)
    }

    fn kinds(found: &Found) -> Vec<SiteKind> {
        found.groups.iter().map(|g| g.auto.as_ref().unwrap().kind).collect()
    }

    #[test]
    fn independent_statements_reorder() {
        let only = |k: SiteKind| SiteOptions { kinds: vec![k], ..all() };
        let (found, v) = variants("let a=1,b=2;c.x=a;d(b)", &only(SiteKind::Statements));
        // the declarators trade places; `c.x=a` and `d(b)` don't (d may read c.x), nor the
        // declaration and its readers
        assert_eq!(found.groups.len(), 1);
        assert_eq!(v, vec!["let b=2,a=1;c.x=a;d(b)"]);
        // reads move past each other; a `;` and a `,` keep their places
        let (_, v) = variants("x=Math.sin(t),y=Math.cos(t);z=t*2", &only(SiteKind::Statements));
        assert_eq!(v, vec!["z=t*2,y=Math.cos(t);x=Math.sin(t)"]);
        // creating is reading: buffers in any order; a call that may write stays
        let (_, v) = variants("a=g.createBuffer();b=g.createBuffer();g.bindBuffer(a)", &only(SiteKind::Statements));
        assert_eq!(v, vec!["b=g.createBuffer();a=g.createBuffer();g.bindBuffer(a)"]);
        // a variable a function reads is the heap's
        let (found, _) = variants("let a=1;function f(){return a}x=f();a=2", &only(SiteKind::Statements));
        assert!(found.groups.is_empty());
        // control flow ends a run
        let (found, _) = variants("a=1;if(q)b=2;c=3", &only(SiteKind::Statements));
        assert!(found.groups.is_empty());
    }

    #[test]
    fn functions_keys_operands_commas_choices() {
        let only = |k: SiteKind| SiteOptions { kinds: vec![k], ..all() };
        let (_, v) = variants("function a(){}function b(){}x()", &only(SiteKind::Decls));
        assert_eq!(v, vec!["function b(){}function a(){}x()"]);
        let (_, v) = variants("f({a:1,b:x,c(){}})", &only(SiteKind::Keys));
        assert_eq!(v, vec!["f({c(){},b:x,a:1})"]);
        // a script that lists keys keeps them in order
        let (found, _) = variants("f({a:1,b:2});Object.keys(o)", &only(SiteKind::Keys));
        assert!(found.groups.is_empty());
        let (_, v) = variants("x=a*b+(c<d)+(e+f)", &only(SiteKind::Operands));
        // `+` of what may be strings stays; `a*b` and `c<d` swap
        assert_eq!(v, vec!["x=b*a+(c<d)+(e+f)", "x=a*b+(d>c)+(e+f)"]);
        let (found, _) = variants("x=f()*b", &only(SiteKind::Operands));
        assert!(found.groups.is_empty());
        let (_, v) = variants("a(),b();for(;;)c(),d();if(q)for(;;)e(),f();else g()", &only(SiteKind::Commas));
        assert_eq!(v, vec!["a();b();for(;;)c(),d();if(q)for(;;)e(),f();else g()", "a(),b();for(;;){c();d()};if(q)for(;;)e(),f();else g()"]);
        let (found, v) = variants("x=1e3;y='a';z=f`b`+o[\"c\"]", &only(SiteKind::Choices));
        assert_eq!(kinds(&found).len(), 3);
        assert!(v.contains(&"x=1000;y='a';z=f`b`+o[\"c\"]".to_string()));
        assert!(v.contains(&"x=1e3;y=`a`;z=f`b`+o[\"c\"]".to_string()));
        assert!(v.contains(&"x=1e3;y='a';z=f`b`+o['c']".to_string()));
        // no marker makes a line comment of a division
        let (found, v) = variants("x=t/1e3;y=t*1e3", &only(SiteKind::Choices));
        assert_eq!((found.groups.len(), found.text.contains("//")), (1, false));
        assert_eq!(v, ["x=t/1e3;y=t*1000"]);
        // never a template after a tag
        assert!(!v.iter().any(|s| s.contains("f``")));
    }

    #[test]
    fn decimal_spellings() {
        assert_eq!(decimal_spelling("1e3").as_deref(), Some("1000"));
        assert_eq!(decimal_spelling("2.5e-4").as_deref(), Some(".00025"));
        assert_eq!(decimal_spelling("15e-1").as_deref(), Some("1.5"));
        assert_eq!(decimal_spelling("1e21"), None);
        assert_eq!(decimal_spelling("123"), None);
    }

    #[test]
    fn all_kinds_together_parse() {
        let js = "let a=1,b=2;function f(){}function g(){}c.x=a*b,d({p:1,q:'s'});for(;;)e(),h();y=1e3";
        let (found, _) = variants(js, &all());
        assert!(found.groups.len() >= 6, "{:?}", kinds(&found));
    }

    /// The runs of statements that may trade places in a script, as their members' texts.
    fn runs_of(js: &str) -> Vec<Vec<String>> {
        let sites = find(js, &SiteOptions { kinds: vec![SiteKind::Statements], ..all() }).unwrap();
        sites.iter().map(|s| s.members.iter().map(|&(a, b)| js[a..b].to_string()).collect()).collect()
    }

    #[test]
    fn what_another_statement_reaches_keeps_its_place() {
        for js in [
            // an object's property inside its `with`
            "var a;with(o){a=1;b=o.a}", "function f(o,a){with(o){a=1;x.y=o.a}}", "with(o){var a=1;b=o.a}",
            // a property of the global object
            "var a;a=1;b=window.a", "a=1;b=self[`a`]", "a=1;b=this.a", "w=window;a=1;b=w.a", "window.a=1;b=a",
            // a parameter through `arguments`
            "function f(a){a=1;x=arguments[0]}",
            // what a call reads by `eval`, or by an event's handler
            "function f(){let a;a=1;b=eval(`a`)}", "a=1;b=Function(`return a`)()", "onresize=f;dispatchEvent(e)",
            // an array's elements
            "a[0]=1;b=new Float32Array(a)", "a.push(1);b=[...a]", "a[0]=1;b=Math.max(...a)", "a[0]=1;let[x,y]=a", "a.x=1;let{x}=a",
            "a[0]=1;b=String(a)", "a[0]=1;b=a+``", "a[0]=1;b=`${a}`", "a[0]=1;b=0 in a",
            // elements and sizes of the page
            "document.write(`<canvas id=c>`);a=c", "scrollTo(0,9);a=scrollY",
            // code run by a read
            "let o={get x(){return n++}};a=o.x;b=o.x", "function*f(){}i=1;let[x]=g;let[y]=g",
            "Math.random=f;a=Math.random();b=Math.random()",
        ] {
            let runs = runs_of(js);
            let last_two = |r: &Vec<String>| r.len() >= 2 && js.trim_end_matches('}').ends_with(r.last().unwrap().trim_end_matches('}'));
            assert!(!runs.iter().any(last_two), "{js}: {runs:?}");
        }
    }

    #[test]
    fn what_a_statement_converts_keeps_its_place() {
        let moved: Vec<&str> = [
            // an array among the operands: the text or the number has its elements
            "a=[];c=1;a[0]=1;b=a+c",
            "a=[];c=1;a.push(1);b=c+a",
            "a=[];a[0]=5;b=a*2",
            "a=[];a[0]=5;b=a-1",
            "a=[];a[0]=5;b=2**a",
            "a=[];a[0]=5;b=a|0",
            "a=[];a[0]=5;b=-a",
            "a=[];a[0]=5;b=+a",
            "a=[];a[0]=5;b=~a",
            "a=[];a[0]=5;b=a<3",
            "a=[];a[0]=5;b=3>=a",
            "a=[];a[0]=5;b=a==5",
            "a=[];a[0]=5;b=5!=a",
            "a=[];b=1;a[0]=5;b+=a",
            "a=[];b=1;a[0]=5;b*=a",
            "c=a=[];c[0]=5;a+=1",
            "c=a=[];c[0]=5;a*=2",
            "c=a=[];c[0]=5;a++",
            "c=a=[];c[0]=5;--a",
            "a=[];a[0]=5;b=!-a",
            "a=[];a[0]=5;b=[a*2]",
            // among a built-in's arguments, or as a name
            "a=[];a[0]=5;b=Math.max(a)",
            "a=[];a[0]=5;b=Math.abs(a)",
            "a=[];a[0]=5;b=String.fromCharCode(a)",
            "a=[];o={};a[0]=5;b=o[a]",
            "a=[];a[0]=5;b={[a]:1}",
            // which variables may hold one: a parameter, one of a pattern or a loop, a caught one, a global the
            // script never sets, what a call or a property gives, another such variable
            "function f(a,b){a[0]=1;b=a*2}",
            "function f(b,a=1){o[0]=1;b=a*2}",
            "function f(b,...a){a[0]=1;b=a*2}",
            "let[a]=o;o[0][0]=1;b=a*2",
            "let{a}=o;o.a[0]=1;b=a*2",
            "let a=1;[a]=o;o[0][0]=1;b=a*2",
            "for(let a of o){o[0][0]=1;b=a*2}",
            "let a;for(a of o);o[0][0]=1;b=a*2",
            "try{}catch(a){a[0]=1;b=a*2}",
            "o[0]=1;b=a*2",
            "o[0]=1;b=C*2",
            "a=f();o[0]=1;b=a*2",
            "a=o.x;a[0]=1;b=a*2",
            "a=1;c=[];a=c;c[0]=1;b=a*2",
            "a=1;c=a;d=c;b=d*2;a=[];a[0]=1;b=d*2",
            "a=0;a||=[];a[0]=1;b=a*2",
            "a=c||[];a[0]=1;b=a*2",
            "a=c&&[];a[0]=1;b=a*2",
            "a=c?1:[];a[0]=1;b=a*2",
            "a=(1,[]);a[0]=1;b=a*2",
            "a=1;c=(a=[]);c[0]=1;b=a*2",
            // one set by another way than its name
            "var a=1;window.a=[];o[0]=1;b=a*2",
            "var a=1;f(window);o[0]=1;b=a*2",
            "function f(b){let a=1;eval(`a=[]`);o[0]=1;b=a*2}",
            "let a=1;with(o)a=[];o[0]=1;b=a*2",
            "function f(a,b,c){arguments[0]=[];c=a;c[0]=1;b=c*2}",
            "let g=c.getContext(`webgl`);with(g){a=1;c=a}o[0]=1;b=c*2",
            // the script's functions, by what they return
            "f=()=>o;a=f();o[0]=1;b=a*2",
            "function f(){if(q)return o;return 1}a=f();o[0]=1;b=a*2",
            "f=function(x){return x};a=f(o);o[0]=1;b=a*2",
            "f=()=>1;f=()=>o;a=f();o[0]=1;b=a*2",
            "function f(){return a}a=1;a=f();a=o;c=f();o[0]=1;b=c*2",
            "async function f(){}a=f();a.x=1;b=a*2",
            "var f=()=>1;{function f(){return o}}a=f();o[0]=1;b=a*2",
            "var f=1;{function f(){}}f.x=1;b=f*2",
            "f=()=>1;window.f=x;a=f();o[0]=1;b=a*2",
            "f=()=>1;a=new f;a.x=1;b=a*2",
            "f=g=()=>1;[g]=o;a=g();o[0]=1;b=a*2",
            "f=()=>1;a=f;a.x=1;b=a*2",
            // the script's own functions among Math's
            "Math.f=x=>n++;a=Math.f();b=Math.f()",
            "Math.f=x=>c;a=Math.f();c[0]=1;b=a*2",
        ]
        .into_iter()
        .filter(|js| {
            let last = js.trim_end_matches('}').rsplit(';').next().unwrap();
            runs_of(js).iter().any(|r| r.last().unwrap().trim_end_matches('}') == last)
        })
        .collect();
        assert!(moved.is_empty(), "{moved:#?}");
    }

    #[test]
    fn what_code_in_strings_and_markup_reaches_keeps_its_place() {
        let runs = |js: &str, name: &str| {
            let opts = SiteOptions { kinds: vec![SiteKind::Statements], html_names: vec![name.to_string()], ..all() };
            find(js, &opts).unwrap().len()
        };
        let moved: Vec<(&str, &str)> = [
            // the markup's handler, which `click` runs, reads or sets the variable
            ("a=1;c.click()", "a"),
            ("var a=1;c.click()", "a"),
            ("let a=1;if(q);a=2;c.click()", "a"),
            // or gives it an array
            ("a=1;if(q);o[0]=1;b=a*2", "a"),
            ("let a=1;if(q);o[0]=1;b=a*2", "a"),
            ("f=()=>1;a=f();if(q);o[0]=1;b=a*2", "f"),
            // a handler the script writes, and other code in a string
            ("d.innerHTML=`<a id=c onclick='b=a'>`;if(q);a=1;c.click()", ""),
            ("d.innerHTML='<a id=c onclick=a=[]>';a=1;if(q);o[0]=1;b=a*2", ""),
            ("setTimeout(`a=[]`);a=1;if(q);o[0]=1;b=a*2", ""),
            ("setInterval('a='+x,9);a=1;if(q);o[0]=1;b=a*2", ""),
            ("c.setAttribute('onclick','b=a');if(q);a=1;c.click()", ""),
            ("window.setTimeout('a=[]');a=1;if(q);o[0]=1;b=a*2", ""),
            // the script's own functions among Math's, set by other ways than `Math.f=`
            ("M=Math;M.f=x=>n++;if(q);a=Math.f();b=Math.f()", ""),
            ("Math['f']=x=>n++;if(q);a=Math.f();b=Math.f()", ""),
            ("Math.f = x=>n++;if(q);a=Math.f();b=Math.f()", ""),
            ("Object.assign(Math,{f(){return n++}});if(q);a=Math.f();b=Math.f()", ""),
        ]
        .into_iter()
        .filter(|(js, name)| runs(js, name) > 0)
        .collect();
        assert!(moved.is_empty(), "{moved:#?}");
        // nothing else than those names stays
        for js in ["a=1;b=2", "setTimeout(f,9);if(q);a=1;if(q);o[0]=1;b=a*2", "M=Math;a=M.sin(1);if(q);a=Math.sin(c);b=Math.cos(c)"] {
            assert_eq!(runs(js, "z"), 1, "{js}");
        }
        assert_eq!(runs("function f(){let a=1,b=2}", "a"), 1);
    }

    #[test]
    fn what_a_conversion_runs_keeps_its_order() {
        let sites = |k: SiteKind, js: &str| find(js, &SiteOptions { kinds: vec![k], ..all() }).unwrap().len();
        // which operand's code is first
        assert_eq!(sites(SiteKind::Operands, "c=a={valueOf(){return n++}};b=a*c"), 0);
        assert_eq!(sites(SiteKind::Operands, "c=a={valueOf(){return n++}};b=a<c"), 0);
        assert_eq!(sites(SiteKind::Operands, "a={valueOf(){return n++}};b=a*2"), 1);
        assert_eq!(sites(SiteKind::Operands, "c=a={valueOf(){return n++}};b=a===c"), 1);
        assert_eq!(sites(SiteKind::Operands, "c=a=[];b=a*c"), 1);
        assert_eq!(sites(SiteKind::Statements, "a={};a.join=x=>n++;if(q);b=a*2;c=a*3"), 0);
        // the values of an object's properties
        assert_eq!(sites(SiteKind::Keys, "a=[];b={x:a.push(1),y:a*2}"), 0);
        assert_eq!(sites(SiteKind::Keys, "a=1;b={x:c.push(1),y:a*2}"), 1);
    }

    #[test]
    fn arithmetic_on_primitives_moves() {
        for (before, value) in [
            // numbers and strings, by what every write of the variable gives
            ("let a=1", "a*2"),
            ("let a=1,c=a/2", "a+c"),
            ("let a;a=c.x*2", "-a"),
            ("let a=0;a++;a+=o;a*=o", "a<3"),
            ("let a=`x`;a+=o", "a+1"),
            ("let a=c<d", "a+1"),
            ("let a=c?1:2", "a|0"),
            ("let a=Math.max(c,d)||4", "a+1"),
            ("let a=c&&2", "a+1"),
            ("let a=parseInt(c)", "a==1"),
            ("let a=Math.PI*2,c;c=a", "c-1"),
            ("let a,c;a=c=1", "a+c"),
            ("a=1;c=a;a=c", "a+c"),
            ("a=typeof c", "a+1"),
            ("let a=(c,1)", "a+1"),
            ("let a=1;a||=2", "a+1"),
            ("", "innerWidth/2"),
            // one another function reads, one a function gives
            ("let a=1,c=()=>a,d;d=a", "d*2"),
            ("f=function(x){let r=0;r+=x;return r};let a=f(o)", "a*2"),
            ("f=x=>x*2;let a=f(o)", "a*2"),
            ("function f(x){if(x)return 1;return f(x-1)}let a=f(o)", "a*2"),
            ("f=()=>{};let a=f(o)", "a*2"),
            ("function f(x){let g=()=>o;return 1}let a=f(o)", "a*2"),
            ("a=[1]", "c=>a*2"),
            // what converts nothing
            ("a=c=[]", "a===c"),
            ("a=c=[]", "a!==c"),
            ("a=[]", "!a"),
            ("a=c=[]", "a&&c"),
            ("a=c=[]", "a||c"),
            ("a=[]", "a?1:2"),
            ("a=[]", "typeof a"),
            ("a=[]", "a==null"),
            ("a=[]", "[a]"),
            ("a=[]", "a"),
        ] {
            let js = format!("{before};if(q);o.x=1;b={value}");
            assert!(runs_of(&js).contains(&vec!["o.x=1".to_string(), format!("b={value}")]), "{js}: {:?}", runs_of(&js));
        }
        // two that only read
        assert_eq!(runs_of("a=c*d;b=c+d").len(), 1);
    }

    #[test]
    fn what_no_statement_reaches_moves() {
        for js in [
            "var a,b;with(o){let c=1,d=2}", "let g=c.getContext(`webgl`),a,b;with(g){a=1;b=2}", "var a,b;x=window.c;a=1;b=2",
            "let a=1,b=window.a", "a=new Float32Array([1,2]);b=new Uint8Array(4)", "a=1;b=innerWidth",
        ] {
            assert!(!runs_of(js).is_empty(), "{js}");
        }
    }
}
