//! The script minifier (opt.js.minify): Oxc compresses and mangles the script after
//! its DEBUG and DROP blocks are resolved, before the shader code and the uniform names go in.
//!
//! - Template literals without `${}` are kept exactly as written: they hold the `CODE_<PART>`
//!   markers and the uniform names, which are filled in later. They become placeholder strings
//!   for Oxc and go back afterwards. One whose text the script
//!   calculates with (js_values), or that Oxc puts into another string (it folds two joined literals), is a
//!   name to it instead, which it leaves alone.
//! - `ctx.CONSTANT` (ctx: the WebGL context variable) becomes the constant's value.
//! - Top-level names are mangled too (an intro is one script). The WebGL context variable may be
//!   renamed; its new name is returned for the method aliases.
//!
//! script_names() finds the script's variables for the size search, which picks their names
//! together with the shader's: each variable's uses become a hole (`$MJ<k>$`) in the page.

use crate::glsl::parse::Result;
pub use crate::js_live::Sites;
use crate::js_live::{self, Script};
use crate::js_values::calculated_templates;
use crate::webgl_constants::webgl_constant;
use oxc::allocator::Allocator;
use oxc::ast::ast::{
    AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern, BindingProperty, CallExpression, Expression,
    IdentifierReference, ObjectProperty, Program, StaticMemberExpression, TaggedTemplateExpression, TemplateLiteral, WithStatement,
};
use oxc::ast_visit::{Visit, walk};
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::mangler::{MangleOptions, Mangler};
use oxc::minifier::{CompressOptions, Compressor};
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::semantic::{ScopeId, Scoping, SymbolId};
use oxc::span::SourceType;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

const HOLE: &str = "__MANCHEGO_";

/// What gets replaced before Oxc runs: (start, end, replacement) in source bytes.
struct Edits<'s> {
    source: &'s str,
    context: &'s str,
    edits: Vec<(u32, u32, String)>,
    templates: Vec<String>,
    /// the templates whose placeholder is a name, not a string
    named: &'s HashSet<usize>,
    /// where each template starts
    starts: Vec<u32>,
    error: Option<String>,
}

impl<'a> Visit<'a> for Edits<'_> {
    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        if it.expressions.is_empty() {
            let k = self.templates.len();
            self.starts.push(it.span.start);
            self.templates.push(self.source[it.span.start as usize..it.span.end as usize].to_string());
            let quote = if self.named.contains(&k) { "" } else { "\"" };
            self.edits.push((it.span.start, it.span.end, format!("{quote}{HOLE}{k}__{quote}")));
        }
        walk::walk_template_literal(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
        // a tagged template must stay a template: only its tag and expressions are visited
        self.visit_expression(&it.tag);
        for e in &it.quasi.expressions {
            self.visit_expression(e);
        }
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if let Expression::Identifier(obj) = &it.object
            && let Some(table) = crate::webgpu_constants::flags(&obj.name)
        {
            match table.iter().find(|(n, _)| *n == it.property.name) {
                Some((_, v)) => self.edits.push((it.span.start, it.span.end, format!("({v})"))),
                None => self.error = Some(format!("JS minify: {}.{} is not a WebGPU constant", obj.name, it.property.name)),
            }
            return;
        }
        if let Expression::Identifier(obj) = &it.object
            && obj.name == self.context
            && it.property.name.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && it.property.name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            match webgl_constant(&it.property.name) {
                Some(v) => self.edits.push((it.span.start, it.span.end, format!("({v})"))),
                None => self.error = Some(format!("JS minify: {}.{} is not a WebGL constant", self.context, it.property.name)),
            }
            return;
        }
        walk::walk_static_member_expression(self, it);
    }
}

fn parse_error(what: &str, diagnostics: &oxc::diagnostics::Diagnostics, source: &str) -> String {
    let first = diagnostics.errors().next().map_or(String::new(), |e| {
        let at = e.labels.first().map_or(0, |l| l.offset() as usize);
        let line = source[..at.min(source.len())].matches('\n').count() + 1;
        format!("line {line}: {e}")
    });
    format!("JS minify: {what} doesn't parse: {first}")
}

/// The script parsed; `what` names it in the error.
fn parse<'a>(allocator: &'a Allocator, js: &'a str, what: &str) -> Result<Program<'a>> {
    let parsed = Parser::new(allocator, js, SourceType::script()).parse();
    if parsed.diagnostics.has_errors() {
        return Err(parse_error(what, &parsed.diagnostics, js));
    }
    Ok(parsed.program)
}

/// Whether the script parses (the final script, checked once).
pub fn check_parses(js: &str) -> Result<()> {
    parse(&Allocator::default(), js, "the script").map(|_| ())
}

/// The names of a script's functions, those declared at its top level.
pub fn declared_functions(js: &str) -> Result<Vec<String>> {
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let name = |s: &oxc::ast::ast::Statement| match s {
        oxc::ast::ast::Statement::FunctionDeclaration(f) => f.id.as_ref().map(|id| id.name.to_string()),
        _ => None,
    };
    Ok(program.body.iter().filter_map(name).collect())
}

/// Whether two scripts are the same but for how they are written: as printed from what is parsed.
pub fn same_script(a: &str, b: &str) -> bool {
    let print = |js: &str| {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, js, SourceType::script()).parse();
        (!parsed.diagnostics.has_errors()).then(|| Codegen::new().with_options(CodegenOptions::minify()).build(&parsed.program).code)
    };
    a == b || print(a).is_some_and(|x| Some(x) == print(b))
}

/// The compressor's option sets the build picks from (opt.js.compress_variants): name, join_vars,
/// sequences. Oxc's smallest first. They differ in how statements join: `var a=1,b=2` or two
/// declarations, `a(),b()` or `a();b()`, which Brotli may like either way.
pub const VARIANTS: [(&str, bool, bool); 4] =
    [("smallest", true, true), ("without join_vars", false, true), ("without sequences", true, false), ("without either", false, false)];

/// The minified script and the WebGL context variable's name in it.
/// keep: names the mangler leaves alone, and gives no other variable (`/*@KEEP*/` in the script,
/// and with keep_short_names its one-letter names). variant: an index into VARIANTS.
pub fn minify(js: &str, context: &str, keep: &[String], variant: usize) -> Result<(String, String)> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String, Vec<String>, usize), (String, String)>>> = OnceLock::new();
    let key = (js.to_string(), context.to_string(), keep.to_vec(), variant);
    if let Some(hit) = CACHE.get_or_init(Default::default).lock().unwrap().get(&key) {
        return Ok(hit.clone());
    }
    let out = minify_uncached(js, context, true, keep, variant)?;
    CACHE.get().unwrap().lock().unwrap().insert(key, out.clone());
    Ok(out)
}

/// minify() without renaming: the same compressed script with the source's names (for the
/// report, which pairs its names with minify()'s).
pub fn minify_readable(js: &str, context: &str, variant: usize) -> Result<String> {
    Ok(minify_uncached(js, context, false, &[], variant)?.0)
}

fn minify_uncached(js: &str, context: &str, mangle: bool, keep: &[String], variant: usize) -> Result<(String, String)> {
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let mut numbers =
        Edits { source: js, context, edits: Vec::new(), templates: Vec::new(), named: &HashSet::new(), starts: Vec::new(), error: None };
    numbers.visit_program(&program);
    let calculated = calculated_templates(&program);
    let mut named: HashSet<usize> = (0..numbers.starts.len()).filter(|&k| calculated.contains(&numbers.starts[k])).collect();
    loop {
        let (out, new_context, lost) = minify_with(js, context, mangle, keep, variant, &named)?;
        if lost.is_empty() {
            return Ok((out, new_context));
        }
        named.extend(lost);
    }
}

/// minify_uncached with some of the templates as names; also those it couldn't put back.
fn minify_with(
    js: &str,
    context: &str,
    mangle: bool,
    keep: &[String],
    variant: usize,
    named: &HashSet<usize>,
) -> Result<(String, String, Vec<usize>)> {
    if js.contains(HOLE) {
        return Err(format!("JS minify: the script contains {HOLE}, which the minifier uses itself"));
    }
    // 1. template literals to placeholders, WebGL constants to values
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let mut edits = Edits { source: js, context, edits: Vec::new(), templates: Vec::new(), named, starts: Vec::new(), error: None };
    edits.visit_program(&program);
    if let Some(e) = edits.error {
        return Err(e);
    }
    let mut prepared = js.to_string();
    edits.edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (start, end, text) in &edits.edits {
        prepared.replace_range(*start as usize..*end as usize, text);
    }

    // 2. compress, then mangle (top level too), reading the context variable's new name. The
    // script goes in a block: Oxc keeps a script's top-level let and const (other scripts could
    // see them), in a block it inlines constants like `const rowLen = 12027` and drops them. var,
    // functions and undeclared globals mean the same in the block; it comes off again in 3.
    let wrapped = format!(
        "{{
{prepared}
}}"
    );
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::script()).parse();
    if parsed.diagnostics.has_errors() {
        return Err(parse_error("the prepared script", &parsed.diagnostics, &prepared));
    }
    let mut program = parsed.program;
    // debugger statements are the annotations' markers (annotations/script.rs); the script has none of its own
    let (_, join_vars, sequences) = VARIANTS[variant];
    let options = CompressOptions { drop_debugger: false, join_vars, sequences, ..CompressOptions::smallest() };
    Compressor::new(&allocator).build(&mut program, options);
    let mut semantic = SemanticBuilder::new().with_build_nodes(true).with_class_table(true).build(&program).semantic;
    // the context variable: a var (the root scope) or a let in the block
    let scoping = semantic.scoping();
    let root = scoping.root_scope_id();
    let ctx_symbol = scoping.get_root_binding(context.into()).or_else(|| {
        scoping.symbol_ids().find(|&s| {
            let scope = scoping.symbol_scope_id(s);
            scoping.symbol_name(s) == context && scoping.scope_parent_id(scope) == Some(root)
        })
    });
    // a variable named in a shorthand property (`configure({device})`) keeps its name: the
    // mangler would write `{device:d}`, undoing what the author named it for
    let kept: Vec<(SymbolId, String)> = {
        let scoping = semantic.scoping();
        let mut v = Uses::new(scoping);
        v.visit_program(&program);
        v.keep.iter().map(|&s| (s, scoping.symbol_name(s).to_string())).collect()
    };
    if mangle {
        let reserved = keep.iter().map(|k| k.as_str().into()).collect();
        let options = MangleOptions { top_level: Some(true), reserved, ..MangleOptions::default() };
        Mangler::default().with_options(options).build_with_semantic(&mut semantic, &program);
    }
    let mut scoping = semantic.into_scoping();
    for (s, name) in &kept {
        // only where no other variable got the name (a short one could clash)
        if !scoping.symbol_ids().any(|o| o != *s && scoping.symbol_name(o) == name.as_str()) {
            scoping.set_symbol_name(*s, name.as_str().into());
        }
    }
    let new_context = ctx_symbol.map_or(context.to_string(), |s| scoping.symbol_name(s).to_string());
    let code = Codegen::new().with_options(CodegenOptions::minify()).with_scoping(Some(scoping)).build(&program).code;

    // 3. the block off (when the compressor kept it: it drops it when nothing is block scoped),
    // then the template literals back
    let code = unwrap_block(&code)?;
    let mut out = code.trim_end().trim_end_matches(';').to_string();
    let mut lost = Vec::new();
    for (k, text) in edits.templates.iter().enumerate().rev() {
        let hole = format!("{HOLE}{k}__");
        for q in ['"', '\'', '`'] {
            out = out.replace(&format!("{q}{hole}{q}"), text);
        }
        if named.contains(&k) {
            out = out.replace(&hole, text);
        } else if out.contains(&hole) {
            lost.push(k);
        }
    }
    Ok((out, new_context, lost))
}

/// A script minified for size alone (report.html's viewer): compressed, local names mangled,
/// top-level names kept.
pub fn minify_plain(js: &str) -> Result<String> {
    let allocator = Allocator::default();
    let mut program = parse(&allocator, js, "the script")?;
    Compressor::new(&allocator).build(&mut program, CompressOptions::default());
    let mut semantic = SemanticBuilder::new().with_build_nodes(true).with_class_table(true).build(&program).semantic;
    Mangler::default().with_options(MangleOptions::default()).build_with_semantic(&mut semantic, &program);
    Ok(Codegen::new().with_options(CodegenOptions::minify()).with_scoping(Some(semantic.into_scoping())).build(&program).code)
}

/// The statements of a script that is one block statement, `{a;b}` -> `a;b`; any other script as
/// it is. (Top-level let and const then belong to the script, where the mangler kept their names
/// apart from every global the script uses.)
fn unwrap_block(code: &str) -> Result<String> {
    let allocator = Allocator::default();
    let program = parse(&allocator, code, "the minified script")?;
    match program.body.as_slice() {
        [oxc::ast::ast::Statement::BlockStatement(b)] => Ok(code[b.span.start as usize + 1..b.span.end as usize - 1].to_string()),
        _ => Ok(code.to_string()),
    }
}

// ---------------------------------------------------------------- the script's names

/// The script's variables, for the size search.
#[derive(Clone, Debug, Default)]
pub struct ScriptNames {
    /// the script with every use of variable k replaced by name_hole(k)
    pub template: String,
    /// each variable's name in the script
    pub names: Vec<String>,
    /// per variable: the variables that must not share its name (their scopes nest, and they may be live
    /// together)
    pub conflicts: Vec<Vec<usize>>,
    /// per variable: the variables whose scopes meet its own and that may share its name all the same, as the two
    /// are never live together (js_live)
    pub apart: Vec<Vec<usize>>,
    /// names no variable may take: globals the script uses, keywords, variables kept as they are
    pub reserved: HashSet<String>,
    /// per variable: one letter as written, with keep_short_names: the search leaves its name
    /// unless the state releases it
    pub fixed: Vec<bool>,
}

pub fn name_hole(k: usize) -> String {
    format!("$MJ{k}$")
}

pub const JS_KEYWORDS: &[&str] = &[
    "do", "if", "in", "for", "let", "new", "try", "var", "case", "else", "enum", "eval", "null", "this", "true", "void", "with", "NaN",
    "top",
];

/// Short JavaScript names, in the order the search hands them out: a-z, A-Z, then two letters.
pub fn js_short_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let first: Vec<char> = ('a'..='z').chain('A'..='Z').collect();
        let rest: Vec<char> = first.iter().copied().chain('0'..='9').collect();
        let mut out: Vec<String> = first.iter().map(|c| c.to_string()).collect();
        for &a in &first {
            for &b in &rest {
                out.push([a, b].iter().collect());
            }
        }
        out.retain(|n| !JS_KEYWORDS.contains(&n.as_str()));
        out
    })
}

/// Every identifier the semantic analysis tied to a variable, and why a variable must keep its
/// name.
struct Uses<'s> {
    scoping: &'s Scoping,
    uses: Vec<(u32, u32, SymbolId)>,
    keep: HashSet<SymbolId>,
    dynamic: bool,
    /// every identifier no variable declares (a global): (start, end, name, its scope)
    global_uses: Vec<(u32, u32, String, ScopeId)>,
    /// the globals named in a shorthand property (`{layout}`)
    global_keep: HashSet<String>,
    /// the WebGL context's variable: `with (context)` doesn't make the script dynamic, because
    /// its properties are known (the build keeps the names off them)
    context: String,
}

impl<'s> Uses<'s> {
    fn new(scoping: &'s Scoping) -> Uses<'s> {
        Uses::with_context(scoping, "")
    }

    fn with_context(scoping: &'s Scoping, context: &str) -> Uses<'s> {
        Uses {
            scoping,
            uses: Vec::new(),
            keep: HashSet::new(),
            dynamic: false,
            global_uses: Vec::new(),
            global_keep: HashSet::new(),
            context: context.to_string(),
        }
    }

    fn symbol_of(&self, it: &IdentifierReference) -> Option<SymbolId> {
        it.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id())
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if let Some(s) = self.symbol_of(it) {
            self.uses.push((it.span.start, it.span.end, s));
        } else if let Some(r) = it.reference_id.get() {
            self.global_uses.push((it.span.start, it.span.end, it.name.to_string(), self.scoping.get_reference(r).scope_id()));
        }
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if let Some(s) = it.symbol_id.get() {
            self.uses.push((it.span.start, it.span.end, s));
        }
    }

    // `{a}` names a property after the variable: renaming the variable would rename the property
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if it.shorthand
            && let Expression::Identifier(id) = &it.value
        {
            match self.symbol_of(id) {
                Some(s) => {
                    self.keep.insert(s);
                }
                None => {
                    self.global_keep.insert(id.name.to_string());
                }
            }
        }
        walk::walk_object_property(self, it);
    }

    fn visit_binding_property(&mut self, it: &BindingProperty<'a>) {
        if it.shorthand
            && let BindingPattern::BindingIdentifier(id) = &it.value
            && let Some(s) = id.symbol_id.get()
        {
            self.keep.insert(s);
        }
        walk::walk_binding_property(self, it);
    }

    fn visit_assignment_target_property_identifier(&mut self, it: &AssignmentTargetPropertyIdentifier<'a>) {
        match self.symbol_of(&it.binding) {
            Some(s) => {
                self.keep.insert(s);
            }
            None => {
                self.global_keep.insert(it.binding.name.to_string());
            }
        }
        walk::walk_assignment_target_property_identifier(self, it);
    }

    // `with` and `eval` look names up at run time; `with (context)` on the WebGL context is
    // the exception: the build keeps the names off its properties (page::reserve_loop_keys)
    fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
        if !matches!(&it.object, Expression::Identifier(id) if !self.context.is_empty() && id.name == self.context.as_str()) {
            self.dynamic = true;
        }
        walk::walk_with_statement(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if matches!(&it.callee, Expression::Identifier(id) if id.name == "eval") {
            self.dynamic = true;
        }
        walk::walk_call_expression(self, it);
    }
}

/// The script's variables (cached). A script with `with` or `eval` has none: its names stay.
/// top_level: top-level variables too (a hand-written page may name them in its HTML, say in an
/// `onclick=` attribute; the minifier renames them anyway).
/// keep: variables kept as they are (`/*@KEEP*/`, the globals the markup's event handlers name);
/// short: the script's one-letter names as written (keep_short_names), which the search leaves
/// (ScriptNames::fixed) unless released; globals: the undeclared globals the script assigns are
/// variables too (opt.js.rename_globals).
pub fn script_names(
    js: &str,
    top_level: bool,
    keep: &[String],
    short: &[String],
    globals: bool,
    context: &str,
    sites: &Sites,
) -> Result<Arc<ScriptNames>> {
    type Key = (String, bool, Vec<String>, Vec<String>, bool, String, Sites);
    static CACHE: OnceLock<Mutex<HashMap<Key, Arc<ScriptNames>>>> = OnceLock::new();
    let key = (js.to_string(), top_level, keep.to_vec(), short.to_vec(), globals, context.to_string(), sites.clone());
    if let Some(hit) = CACHE.get_or_init(Default::default).lock().unwrap().get(&key) {
        return Ok(hit.clone());
    }
    let out = Arc::new(script_names_uncached(js, top_level, keep, short, globals, context, sites)?);
    CACHE.get().unwrap().lock().unwrap().insert(key, out.clone());
    Ok(out)
}

fn script_names_uncached(
    js: &str,
    top_level: bool,
    keep: &[String],
    short: &[String],
    rename_globals: bool,
    context: &str,
    sites: &Sites,
) -> Result<ScriptNames> {
    if js.contains("$MJ") {
        return Err("the script contains $MJ, which the name search uses itself".into());
    }
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.scoping();
    let mut v = Uses::with_context(scoping, context);
    v.visit_program(&program);
    let mut reserved: HashSet<String> = JS_KEYWORDS.iter().map(|s| s.to_string()).collect();
    reserved.extend(scoping.root_unresolved_references().keys().map(|k| k.to_string()));
    if v.dynamic {
        return Ok(ScriptNames { template: js.to_string(), reserved, ..Default::default() });
    }
    // the variables in declaration order; kept ones reserve their names
    let mut index: HashMap<SymbolId, usize> = HashMap::new();
    let mut symbols: Vec<SymbolId> = Vec::new();
    for s in scoping.symbol_ids() {
        let top = scoping.scope_parent_id(scoping.symbol_scope_id(s)).is_none();
        if v.keep.contains(&s) || (top && !top_level) || keep.iter().any(|k| k == scoping.symbol_name(s)) {
            reserved.insert(scoping.symbol_name(s).to_string());
        } else if v.uses.iter().any(|u| u.2 == s) {
            index.insert(s, symbols.len());
            symbols.push(s);
        }
    }
    // each variable's reach: the innermost scope holding its declaration and every use of it
    let ancestors = |sc: ScopeId| -> Vec<ScopeId> { scoping.scope_ancestors(sc).collect() };
    let reach: Vec<ScopeId> = symbols
        .iter()
        .map(|&s| {
            let mut common = ancestors(scoping.symbol_scope_id(s));
            for r in scoping.get_resolved_references(s) {
                let theirs = ancestors(r.scope_id());
                common.retain(|c| theirs.contains(c));
            }
            common[0]
        })
        .collect();
    let chains: Vec<Vec<ScopeId>> = reach.iter().map(|&r| ancestors(r)).collect();
    // a function's own variable may hide one from outside that no use in its reach means (within one
    // function `var` and `let` of a name may not meet at all)
    let hides = |inner: usize, outer: usize| {
        chains[inner].iter().take_while(|&&c| c != reach[outer]).any(|&c| scoping.scope_flags(c).is_function())
            && !scoping.get_resolved_references(symbols[outer]).any(|r| ancestors(r.scope_id()).contains(&reach[inner]))
    };
    let mut conflicts: Vec<Vec<usize>> = (0..symbols.len())
        .map(|i| {
            let meets = |j: usize| chains[i].contains(&reach[j]) && !hides(i, j) || chains[j].contains(&reach[i]) && !hides(j, i);
            (0..symbols.len()).filter(|&j| j != i && meets(j)).collect()
        })
        .collect();
    let mut names: Vec<String> = symbols.iter().map(|&s| scoping.symbol_name(s).to_string()).collect();
    // the globals the script assigns, after the variables: every global is visible everywhere, so
    // two of them never share a name, and a variable may share a global's name only where no use
    // of the global falls in its reach
    let mut global_index: HashMap<String, usize> = HashMap::new();
    if rename_globals {
        let mut globals: Vec<String> = assigned_globals(scoping)
            .into_iter()
            .filter(|g| !keep.contains(g) && !v.global_keep.contains(g) && !JS_KEYWORDS.contains(&g.as_str()))
            .collect();
        globals.sort();
        let n_vars = symbols.len();
        for (gi, g) in globals.iter().enumerate() {
            let k = n_vars + gi;
            global_index.insert(g.clone(), k);
            reserved.remove(g);
            let scopes: Vec<Vec<ScopeId>> = v.global_uses.iter().filter(|u| &u.2 == g).map(|u| ancestors(u.3)).collect();
            let mut mine: Vec<usize> = (0..n_vars).filter(|&j| scopes.iter().any(|anc| anc.contains(&reach[j]))).collect();
            mine.extend((n_vars..n_vars + globals.len()).filter(|&o| o != k));
            for &j in mine.iter().filter(|&&j| j < n_vars) {
                conflicts[j].push(k);
            }
            conflicts.push(mine);
            names.push(g.clone());
        }
    }
    // two that are never live together may have one name though their scopes meet
    let live =
        Script { js, program: &program, scoping, symbols: &index, globals: &global_index, count: names.len(), page_names: keep, sites };
    let mut apart = vec![Vec::new(); names.len()];
    if let Some(may) = js_live::apart(&live) {
        for (k, c) in conflicts.iter_mut().enumerate() {
            (apart[k], *c) = c.iter().partition(|&&o| may[k][o]);
        }
    }
    let mut holes: Vec<(u32, u32, usize)> = v.uses.iter().filter_map(|&(a, b, s)| index.get(&s).map(|&k| (a, b, k))).collect();
    holes.extend(v.global_uses.iter().filter_map(|(a, b, g, _)| global_index.get(g).map(|&k| (*a, *b, k))));
    holes.sort_by_key(|h| std::cmp::Reverse(h.0));
    let mut template = js.to_string();
    for (start, end, k) in holes {
        template.replace_range(start as usize..end as usize, &name_hole(k));
    }
    let fixed = names.iter().map(|n| short.contains(n)).collect();
    Ok(ScriptNames { template, names, conflicts, apart, reserved, fixed })
}

/// Whether the script with the names `got` in its holes has its variables where they were: a script
/// with the same holes. Variables that share a name as they are never live together are looked at one by one,
/// the others of them under names of their own.
#[cfg(test)]
pub fn check_names(script: &ScriptNames, got: &[usize]) -> Result<()> {
    let shares = |v: usize, o: usize| got[v] == got[o] && script.apart[v].contains(&o);
    let all: Vec<usize> = (0..got.len()).collect();
    check_named(script, &ScriptNames::names_of(got), !all.iter().any(|&v| all.iter().any(|&o| shares(v, o))))?;
    for &v in all.iter().filter(|&&v| all.iter().any(|&o| shares(v, o))) {
        let mut kept = vec![v];
        for &o in all.iter().filter(|&&o| o != v) {
            if !kept.iter().any(|&k| shares(k, o)) {
                kept.push(o);
            }
        }
        let names: Vec<String> = ScriptNames::names_of(got)
            .into_iter()
            .enumerate()
            .map(|(k, name)| if kept.contains(&k) { name } else { format!("own{k}") })
            .collect();
        check_named(script, &names, true)?;
    }
    Ok(())
}

/// check_names for these names; `meaning` false: only whether it is a script.
#[cfg(test)]
fn check_named(script: &ScriptNames, names: &[String], meaning: bool) -> Result<()> {
    let filled = script.fill(names);
    let allocator = Allocator::default();
    let program = parse(&allocator, &filled, "the renamed script")?;
    let built = SemanticBuilder::new().with_check_syntax_error(true).build(&program);
    if built.diagnostics.has_errors() {
        return Err(parse_error("the renamed script", &built.diagnostics, &filled));
    }
    if !meaning {
        return Ok(());
    }
    // the WebGL context is what the script says `with` of, whatever its name is now
    let read = |js: &str| {
        let after = js.split("with").skip(1).filter_map(|s| s.trim_start().strip_prefix('(')).last().unwrap_or("");
        let context: String = after.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        script_names_uncached(js, true, &[], &[], true, &context, &Sites::default())
    };
    let again = read(&filled)?;
    // each hole as the number of the first one with its variable
    let shape = |template: &str| {
        let mut seen: Vec<String> = Vec::new();
        let mut out = String::new();
        let mut rest = template;
        while let Some(at) = rest.find("$MJ") {
            let end = at + 4 + rest[at + 3..].find('$').unwrap();
            let k = seen.iter().position(|x| x == &rest[at..end]).unwrap_or_else(|| {
                seen.push(rest[at..end].to_string());
                seen.len() - 1
            });
            out += &format!("{}<{k}>", &rest[..at]);
            rest = &rest[end..];
        }
        out + rest
    };
    // (a variable this one keeps is a hole there)
    let first = read(&script.fill(&ScriptNames::names_of(&script.strict().initial())))?;
    if shape(&again.template) != shape(&first.template) {
        return Err(format!(
            "a name of the script means another variable:\n{}\n--- as written\n{}",
            shape(&again.template),
            shape(&first.template)
        ));
    }
    Ok(())
}

impl ScriptNames {
    /// Each variable's place among js_short_names(): the script's own names where they are short
    /// names, the others the first free one (in declaration order).
    pub fn initial(&self) -> Vec<usize> {
        let all = js_short_names();
        let mut got: Vec<usize> = self.names.iter().map(|n| all.iter().position(|x| x == n).unwrap_or(usize::MAX)).collect();
        for s in 0..got.len() {
            if got[s] == usize::MAX {
                got[s] = (0..).find(|&n| self.free(&got, s, n)).unwrap();
            }
        }
        got
    }

    /// The same variables, none of whose scopes meet sharing a name.
    pub fn strict(&self) -> ScriptNames {
        let mut out = self.clone();
        for (c, a) in out.conflicts.iter_mut().zip(&mut out.apart) {
            c.append(a);
        }
        out
    }

    /// Whether variable s may take short name n, the others named `got`.
    pub fn free(&self, got: &[usize], s: usize, n: usize) -> bool {
        !self.reserved.contains(&js_short_names()[n]) && self.conflicts[s].iter().all(|&o| got[o] != n)
    }

    /// Gives variable s short name n in `got` by a chain (search/given.rs): the variables in its way that
    /// have it take the old name, those in the way of these the new one, and so on. False, and nothing
    /// changed, where a name is reserved or a variable among them is `held`.
    pub fn give(&self, got: &mut [usize], s: usize, n: usize, held: impl Fn(usize) -> bool) -> bool {
        let (old, all) = (got[s], js_short_names());
        if old == n || self.reserved.contains(&all[n]) {
            return false;
        }
        let mut chain = vec![s];
        let mut k = 0;
        while let Some(&v) = chain.get(k) {
            let other = if got[v] == old { n } else { old };
            if held(v) || other == old && self.reserved.contains(&all[old]) {
                return false;
            }
            for &o in &self.conflicts[v] {
                if got[o] == other && !chain.contains(&o) {
                    chain.push(o);
                }
            }
            k += 1;
        }
        for v in chain {
            got[v] = if got[v] == old { n } else { old };
        }
        true
    }

    /// The names of the places `got`.
    pub fn names_of(got: &[usize]) -> Vec<String> {
        got.iter().map(|&n| js_short_names()[n].clone()).collect()
    }

    /// The script with these names in its holes.
    pub fn fill(&self, names: &[String]) -> String {
        fill_holes(&self.template, names)
    }
}

/// The script with its variables renamed as `/*@NAME to*/` picks them: every variable written
/// `from` becomes `to` (pins: (from, to)). An error where `to` is taken (another variable or a
/// global the script uses) or where `from` names a shorthand property (`{from}`). An undeclared
/// global the script assigns (`u = ...`) is renamed too.
pub fn rename_variables(js: &str, pins: &[(String, String)], context: &str) -> Result<String> {
    if pins.is_empty() {
        return Ok(js.to_string());
    }
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.scoping();
    let mut v = Uses::with_context(scoping, context);
    v.visit_program(&program);
    let globals: HashSet<String> = scoping.root_unresolved_references().keys().map(|k| k.to_string()).collect();
    let assigned = assigned_globals(scoping);
    let mut renamed: HashMap<SymbolId, &str> = HashMap::new();
    let mut renamed_globals: HashMap<&str, &str> = HashMap::new();
    for (k, (from, to)) in pins.iter().enumerate() {
        if let Some((other, _)) = pins[..k].iter().find(|(f, t)| t == to && f != from) {
            return Err(format!("/*@NAME {to}*/ on both '{other}' and '{from}' in the script"));
        }
        let symbols: Vec<SymbolId> = scoping.symbol_ids().filter(|&s| scoping.symbol_name(s) == from).collect();
        if assigned.contains(from) {
            renamed_globals.insert(from, to);
        }
        if symbols.is_empty() && globals.contains(from) && !assigned.contains(from) {
            return Err(format!(
                "/*@NAME {to}*/ on '{from}': '{from}' is the browser's (a global it reads, or a property of window), not the script's"
            ));
        }
        if symbols.is_empty() && !assigned.contains(from) {
            return Err(format!("/*@NAME {to}*/ on '{from}': the script has no variable '{from}'"));
        }
        if scoping.symbol_ids().any(|s| scoping.symbol_name(s) == to) || globals.contains(to) || JS_KEYWORDS.contains(&to.as_str()) {
            return Err(format!("/*@NAME {to}*/ on '{from}': the script uses '{to}' already"));
        }
        for s in symbols {
            if v.keep.contains(&s) || v.dynamic {
                return Err(format!("/*@NAME {to}*/ on '{from}': the script needs that name ({{{from}}}, with or eval)"));
            }
            renamed.insert(s, to);
        }
    }
    // the spans to rename: the variables' uses, and the undeclared globals' references
    let mut spans: Vec<(u32, u32, &str)> = v.uses.iter().filter_map(|&(a, b, s)| renamed.get(&s).map(|to| (a, b, *to))).collect();
    if !renamed_globals.is_empty() {
        struct Globals<'s, 'p> {
            scoping: &'s Scoping,
            names: &'p HashMap<&'p str, &'p str>,
            spans: Vec<(u32, u32, &'p str)>,
            shorthand: Option<String>,
        }
        impl<'a> Visit<'a> for Globals<'_, '_> {
            fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
                let unresolved = it.reference_id.get().is_none_or(|r| self.scoping.get_reference(r).symbol_id().is_none());
                if unresolved && let Some(to) = self.names.get(it.name.as_str()) {
                    self.spans.push((it.span.start, it.span.end, to));
                }
            }

            fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
                if it.shorthand
                    && let Expression::Identifier(id) = &it.value
                    && self.names.contains_key(id.name.as_str())
                {
                    self.shorthand = Some(id.name.to_string());
                }
                walk::walk_object_property(self, it);
            }
        }
        let mut g = Globals { scoping, names: &renamed_globals, spans: Vec::new(), shorthand: None };
        g.visit_program(&program);
        if let Some(from) = g.shorthand {
            return Err(format!("/*@NAME*/ on '{from}': the script needs that name ({{{from}}})"));
        }
        spans.extend(g.spans);
    }
    spans.sort_by_key(|s| std::cmp::Reverse(s.0));
    let mut out = js.to_string();
    for (start, end, to) in spans {
        out.replace_range(start as usize..end as usize, to);
    }
    Ok(out)
}

/// Properties of window a script may assign: the browser reads them by name (`onclick = start`
/// is the click-to-start handler), so they are never renamed. Besides these, every `on...` name
/// (an event handler).
const WINDOW_PROPERTIES: &[&str] = &[
    "name", "status", "location", "opener", "origin", "closed", "frames", "length", "parent", "self", "top", "window", "document",
    "navigator", "screen", "history", "localStorage", "sessionStorage", "performance", "crypto", "console", "event", "external", "menubar",
    "toolbar", "scrollbars", "statusbar", "personalbar", "locationbar", "defaultStatus", "innerWidth", "innerHeight", "outerWidth",
    "outerHeight", "screenX", "screenY", "screenLeft", "screenTop", "scrollX", "scrollY", "pageXOffset", "pageYOffset", "devicePixelRatio",
    "customElements", "visualViewport", "caches", "indexedDB", "speechSynthesis", "isSecureContext", "crossOriginIsolated", "globalThis",
    "frameElement", "clientInformation", "styleMedia", "trustedTypes",
];

/// Whether a global is the browser's own property of window (WINDOW_PROPERTIES, `on...`).
pub(crate) fn window_property(name: &str) -> bool {
    WINDOW_PROPERTIES.contains(&name) || (name.len() > 2 && name.starts_with("on") && name[2..].bytes().all(|b| b.is_ascii_lowercase()))
}

/// The undeclared globals the script assigns (`u = ...`, `u++`): its own variables, where the
/// other undeclared names (`Math`, `navigator`) are the browser's, and so are the properties of
/// window it assigns (`onclick = ...`, window_property).
fn assigned_globals(scoping: &Scoping) -> HashSet<String> {
    scoping
        .root_unresolved_references()
        .iter()
        .filter(|(k, refs)| !window_property(k) && refs.iter().any(|&r| scoping.get_reference(r).is_write()))
        .map(|(k, _)| k.to_string())
        .collect()
}

/// The names `names:` and `/*@NAME*/` may rename in the script: its variables and the undeclared
/// globals it assigns. The script must parse (DEBUG and DROP blocks resolved).
pub fn script_variables(js: &str) -> Result<HashSet<String>> {
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.scoping();
    let mut out = assigned_globals(scoping);
    out.extend(scoping.symbol_ids().map(|s| scoping.symbol_name(s).to_string()));
    Ok(out)
}

/// Every name the script declares or refers to (globals too).
pub fn identifiers(js: &str) -> Result<HashSet<String>> {
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.scoping();
    let mut out: HashSet<String> = scoping.symbol_ids().map(|s| scoping.symbol_name(s).to_string()).collect();
    out.extend(scoping.root_unresolved_references().keys().map(|k| k.to_string()));
    Ok(out)
}

/// The script with its top-level declarations' keywords dropped (opt.js.drop_top_level_vars): `var a=1,
/// b=2` becomes `a=1,b=2`, so a and b are globals (properties of window) the search can rename,
/// and the keyword's bytes are saved.
/// - Only top-level statements: a function's locals stay locals (globals are slower in hot code).
/// - var, let and const with plain names; destructuring stays as written.
/// - A name without a value goes where every read of it comes after an assignment (js_assigned.rs). Where
///   one may not, it stays declared (reading an undeclared global throws): `var a=1,b` becomes `var b;a=1`.
/// - Loops: `for(var i=0;...)` and `for(var k in o)` lose the var; `let` in a loop header (a new
///   binding per iteration) stays.
pub fn drop_top_level_declarations(js: &str) -> Result<String> {
    use oxc::ast::ast::{ForStatementInit, ForStatementLeft, Statement, VariableDeclaration, VariableDeclarationKind, VariableDeclarator};
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let plain = |d: &VariableDeclaration| {
        matches!(d.kind, VariableDeclarationKind::Var | VariableDeclarationKind::Let | VariableDeclarationKind::Const)
            && d.declarations.iter().all(|x| matches!(x.id, BindingPattern::BindingIdentifier(_)))
    };
    let src = |a: u32, b: u32| &js[a as usize..b as usize];
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let groups = crate::annotations::group_spans(js);
    let asked = program
        .body
        .iter()
        .filter_map(|s| if let Statement::VariableDeclaration(d) = s { Some(d) } else { None })
        .filter(|d| plain(d) && !groups.iter().any(|g| g.0 <= d.span.start && d.span.start < g.1))
        .flat_map(|d| d.declarations.iter().filter(|x| x.init.is_none()))
        .filter_map(|x| if let BindingPattern::BindingIdentifier(id) = &x.id { Some(id) } else { None })
        .filter(|id| !window_property(&id.name))
        .filter_map(|id| id.symbol_id.get())
        .collect();
    let assigned = crate::js_assigned::always_assigned(&program, semantic.scoping(), asked, groups);
    let needless = |x: &VariableDeclarator| matches!(&x.id, BindingPattern::BindingIdentifier(id) if id.symbol_id.get().is_some_and(|s| assigned.contains(&s)));
    // (start, end, replacement)
    let mut edits: Vec<(u32, u32, String)> = Vec::new();
    let keyword_off = |d: &VariableDeclaration, edits: &mut Vec<(u32, u32, String)>| {
        edits.push((d.span.start, d.declarations[0].span.start, String::new()))
    };
    for stmt in &program.body {
        match stmt {
            Statement::VariableDeclaration(d) if plain(d) => {
                let (set, unset): (Vec<_>, Vec<_>) = d.declarations.iter().partition(|x| x.init.is_some());
                let kept: Vec<_> = unset.iter().filter(|x| !needless(x)).collect();
                if unset.is_empty() {
                    keyword_off(d, &mut edits);
                    continue;
                }
                if set.is_empty() && kept.len() == unset.len() {
                    continue;
                }
                let text = src(d.span.start, d.span.end);
                let semi = if text.trim_end().ends_with(';') { ";" } else { "" };
                let names: Vec<&str> = kept.iter().map(|x| src(x.span.start, x.span.end)).collect();
                let values: Vec<&str> = set.iter().map(|x| src(x.span.start, x.span.end)).collect();
                let declared = if names.is_empty() { String::new() } else { format!("var {};", names.join(",")) };
                let assigned = if values.is_empty() { String::new() } else { values.join(",") + semi };
                edits.push((d.span.start, d.span.end, declared + &assigned));
            }
            Statement::ForStatement(f) => {
                if let Some(ForStatementInit::VariableDeclaration(d)) = &f.init
                    && plain(d)
                    && d.kind == VariableDeclarationKind::Var
                    && d.declarations.iter().all(|x| x.init.is_some())
                {
                    keyword_off(d, &mut edits);
                }
            }
            Statement::ForInStatement(f) => {
                if let ForStatementLeft::VariableDeclaration(d) = &f.left
                    && plain(d)
                    && d.kind == VariableDeclarationKind::Var
                {
                    keyword_off(d, &mut edits);
                }
            }
            Statement::ForOfStatement(f) => {
                if let ForStatementLeft::VariableDeclaration(d) = &f.left
                    && plain(d)
                    && d.kind == VariableDeclarationKind::Var
                {
                    keyword_off(d, &mut edits);
                }
            }
            _ => {}
        }
    }
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = js.to_string();
    for (a, b, text) in edits {
        out.replace_range(a as usize..b as usize, &text);
    }
    Ok(out)
}

/// The script's one-letter variable names as written, sorted (keep_short_names). The script
/// must parse (DEBUG and DROP blocks resolved, annotation markers as `debugger;`).
pub fn short_bindings(js: &str) -> Result<Vec<String>> {
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.scoping();
    let mut out: Vec<String> = scoping
        .symbol_ids()
        .map(|s| scoping.symbol_name(s).to_string())
        .chain(assigned_globals(scoping))
        .filter(|n| n.chars().count() == 1)
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// `$MJ<k>$` -> names[k].
fn fill_holes(text: &str, names: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("$MJ") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 3..];
        let end = after.find('$').expect("hole end");
        let k: usize = after[..end].parse().expect("hole number");
        out.push_str(&names[k]);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `GPUShaderStage.COMPUTE` and the other WebGPU flag constants replaced by their numbers in a
/// script that isn't minified; nothing else changes. A number followed by `.` gets parentheses.
pub fn fold_webgpu_constants(js: &str) -> Result<String> {
    struct Flags {
        edits: Vec<(u32, u32, i64)>,
        error: Option<String>,
    }
    impl<'a> Visit<'a> for Flags {
        fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
            if let Expression::Identifier(obj) = &it.object
                && let Some(table) = crate::webgpu_constants::flags(&obj.name)
            {
                match table.iter().find(|(n, _)| *n == it.property.name) {
                    Some((_, v)) => self.edits.push((it.span.start, it.span.end, *v)),
                    None => self.error = Some(format!("{}.{} is not a WebGPU constant", obj.name, it.property.name)),
                }
                return;
            }
            walk::walk_static_member_expression(self, it);
        }
    }
    let allocator = Allocator::default();
    let program = parse(&allocator, js, "the script")?;
    let mut flags = Flags { edits: Vec::new(), error: None };
    flags.visit_program(&program);
    if let Some(e) = flags.error {
        return Err(e);
    }
    let mut out = js.to_string();
    flags.edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (start, end, v) in flags.edits {
        let dot = js[end as usize..].trim_start().starts_with('.');
        let text = if dot { format!("({v})") } else { v.to_string() };
        out.replace_range(start as usize..end as usize, &text);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Sites, minify};

    #[test]
    fn keeps_templates_and_folds_constants() {
        let js = "var gl = c.getContext('webgl');\nvar program = gl.createProgram();\n\
                  gl.bindTexture(gl.TEXTURE_2D, null);\ngl.shaderSource(s, `CODE_SCENE`);\n\
                  gl.uniform1f(gl.getUniformLocation(program, `u_time`), 1);";
        let (out, ctx) = minify(js, "gl", &[], 0).unwrap();
        assert!(out.contains("`CODE_SCENE`") && out.contains("`u_time`"), "{out}");
        assert!(out.contains("bindTexture(3553,"), "{out}");
        assert!(!out.contains("program") && ctx.len() == 1, "{out} / {ctx}");
        assert!(out.contains(&format!("{ctx}.createProgram()")), "{out}");
    }

    /// Oxc folds joined literals into one string, which has no place for a template: those stay apart.
    #[test]
    fn joined_templates_stay_templates() {
        for (js, want) in [
            ("f(s,`CODE_COMMON`+`CODE_SCENE`)", "f(s,`CODE_COMMON`+`CODE_SCENE`)"),
            ("f(`CODE_COMMON`+'x'+`CODE_SCENE`+y,`z`)", "f(`CODE_COMMON`+`x`+`CODE_SCENE`+y,`z`)"),
            ("const a=`CODE_COMMON`;f(a+`CODE_SCENE`)", "let e=`CODE_COMMON`;f(e+`CODE_SCENE`)"),
            ("f(`CODE_COMMON`+y)", "f(`CODE_COMMON`+y)"),
        ] {
            assert_eq!(minify(js, "gl", &[], 0).unwrap().0, want);
        }
    }

    /// What the script calculates from a template's text isn't worked out from its placeholder's.
    #[test]
    fn templates_keep_their_values() {
        for (js, want) in [
            ("f(`abc`.length)", "f(`abc`.length)"),
            ("f(+`12`,`12`*2)", "f(+`12`,`12`*2)"),
            ("f(``||g)", "f(``||g)"),
            ("f(`a`==`a`)", "f(`a`==`a`)"),
            ("f(`b`<`a`?1:2)", "f(`b`<`a`?1:2)"),
            ("f(`abc`[1],`abc`.charCodeAt(1))", "f(`abc`[1],`abc`.charCodeAt(1))"),
            ("f(parseInt(`12`),Math.max(`3`,2))", "f(parseInt(`12`),Math.max(`3`,2))"),
            ("f('xay'.indexOf(`a`))", "f(`xay`.indexOf(`a`))"),
            ("if(``)f();else g()", "``?f():g()"),
            ("const s=`abc`,n=s;f(n.length)", "let e=`abc`;f(e.length)"),
            ("let s;s=`12`;f(s*2)", "let e;e=`12`,f(e*2)"),
            ("const a=[`12`,`x`];f(a[0]*2)", "let e=[`12`,`x`];f(e[0]*2)"),
            ("const n=s=>s.length;f(n(`abc`))", "f((e=>e.length)(`abc`))"),
            ("f((s=>s.length)(`abc`))", "f((e=>e.length)(`abc`))"),
            ("function n(s){return s.length}f(n(`abc`))", "function e(e){return e.length}f(e(`abc`))"),
        ] {
            assert_eq!(minify(js, "gl", &[], 0).unwrap().0, want);
        }
    }

    #[test]
    fn script_names_keep_meaning() {
        let js = "var a=1,b=2;function c(d){var e=d+a;return e*b}(()=>{var f=3;onclick=c(f)})();x={a};";
        let n = super::script_names(js, true, &[], &[], false, "", &Sites::default()).unwrap();
        // a is kept (shorthand property), onclick and x are globals
        assert!(n.reserved.contains("a") && n.reserved.contains("onclick") && n.reserved.contains("x"));
        assert!(!n.names.contains(&"a".to_string()));
        assert_eq!(n.fill(&n.names), js, "own names give the script back");
        let start = n.initial();
        assert_eq!(super::ScriptNames::names_of(&start), n.names, "starts from the script's own names");
        // the first free short name for each variable in turn
        let mut got = vec![usize::MAX; n.names.len()];
        for s in 0..got.len() {
            got[s] = (0..).find(|&k| n.free(&got, s, k)).unwrap();
        }
        let names = super::ScriptNames::names_of(&got);
        let out = n.fill(&names);
        assert!(!names.iter().any(|x| x == "a" || x == "x"), "{names:?}");
        // d and e live in c, f in the arrow function: they may share names, b and c may not; d is used up when e is set
        let k = |s: &str| n.names.iter().position(|x| x == s).unwrap();
        assert!(n.apart[k("d")].contains(&k("e")) && !n.conflicts[k("d")].contains(&k("f")));
        assert!(n.conflicts[k("b")].contains(&k("c")) && n.conflicts[k("e")].contains(&k("b")));
        assert!(minify(&out, "zz", &[], 0).is_ok(), "{out}");
        // without top level, a, b and c keep their names
        let inner = super::script_names(js, false, &[], &[], false, "", &Sites::default()).unwrap();
        assert!(inner.reserved.contains("b") && inner.reserved.contains("c") && !inner.names.contains(&"b".to_string()));
        // with `with`, nothing is renamed
        assert!(super::script_names("var q=1;with(Math)q=PI", true, &[], &[], false, "", &Sites::default()).unwrap().names.is_empty());
        // `with` on the WebGL context: its names are known, so the variables still get names
        let n = super::script_names("var q=1;with(gl)q=dr(4,0,3)", true, &[], &[], false, "gl", &Sites::default()).unwrap();
        assert_eq!(n.names, ["q"]);
        assert!(super::script_names("var q=1;with(Math)q=PI", true, &[], &[], false, "gl", &Sites::default()).unwrap().names.is_empty());
    }

    #[test]
    fn rejects_unknown_constants() {
        assert!(minify("var gl=1;gl.NOT_A_CONSTANT", "gl", &[], 0).is_err());
    }

    #[test]
    fn kept_names_survive_the_mangler() {
        let js = "var device=navigator.gpu,counter=0;function step(){counter+=device.x;}step();onclick=step";
        let (out, _) = minify(js, "gl", &["device".to_string()], 0).unwrap();
        assert!(out.contains("device"), "{out}");
        assert!(!out.contains("counter"), "{out}");
    }

    #[test]
    fn script_names_keep_and_fix() {
        let js = "function f(a,longer,device){return a+longer+device}f(1,2,3)";
        let n = super::script_names(js, true, &["device".to_string()], &["a".to_string()], false, "", &Sites::default()).unwrap();
        assert!(!n.names.contains(&"device".to_string()), "{:?}", n.names);
        assert!(n.reserved.contains("device"));
        let a = n.names.iter().position(|x| x == "a").unwrap();
        let longer = n.names.iter().position(|x| x == "longer").unwrap();
        assert!(n.fixed[a] && !n.fixed[longer]);
        assert_eq!(super::short_bindings(js).unwrap(), vec!["a".to_string(), "f".to_string()]);
    }

    #[test]
    fn named_variables() {
        let pin = |f: &str, t: &str| vec![(f.to_string(), t.to_string())];
        let js = "var counter=0;function step(by){counter+=by;return counter}step(2)";
        assert_eq!(super::rename_variables(js, &pin("counter", "Q"), "").unwrap(), "var Q=0;function step(by){Q+=by;return Q}step(2)");
        // with the mangler: the given name stays
        let named = super::rename_variables(js, &pin("counter", "Q"), "").unwrap();
        let (out, _) = minify(&named, "gl", &["Q".to_string()], 0).unwrap();
        assert!(out.contains("Q+="), "{out}");
        for (pins, want) in [
            (pin("nothing", "Q"), "no variable 'nothing'"),
            (pin("counter", "step"), "uses 'step' already"),
            (pin("counter", "Math"), "uses 'Math' already"),
        ] {
            let js = "var counter=Math.PI;function step(){return counter}step()";
            let e = super::rename_variables(js, &pins, "").unwrap_err();
            assert!(e.contains(want), "{e}");
        }
        // an undeclared global: every reference
        assert_eq!(super::rename_variables("u=1;function f(){u+=2}f()", &pin("u", "W"), "").unwrap(), "W=1;function f(){W+=2}f()");
        let e = super::rename_variables("x=performance.now()", &pin("performance", "P"), "").unwrap_err();
        assert!(e.contains("browser"), "{e}");
        let e = super::rename_variables("onclick=()=>1", &pin("onclick", "c"), "").unwrap_err();
        assert!(e.contains("browser"), "{e}");
        let e = super::rename_variables("layout=1;f({layout})", &pin("layout", "L"), "").unwrap_err();
        assert!(e.contains("{layout}"), "{e}");
        let e = super::rename_variables("var device=1;f({device})", &pin("device", "d"), "").unwrap_err();
        assert!(e.contains("{device}"), "{e}");
    }

    /// The mangler renames a declared top-level variable; an undeclared one is a global (a
    /// property of window), which neither it nor the search renames.
    #[test]
    fn declared_and_undeclared_top_level() {
        let (out, _) = minify("var TEST=1;console.log(TEST,TEST)", "gl", &[], 0).unwrap();
        assert!(!out.contains("TEST"), "{out}");
        let (out, _) = minify("TEST=1;console.log(TEST,TEST)", "gl", &[], 0).unwrap();
        assert!(out.contains("TEST"), "{out}");
        let n = super::script_names("TEST=1;console.log(TEST)", true, &[], &[], false, "", &Sites::default()).unwrap();
        assert!(n.names.is_empty() && n.reserved.contains("TEST"));
        let v = super::script_variables("TEST=1;var k;console.log(TEST,Math.PI)").unwrap();
        assert!(v.contains("TEST") && v.contains("k") && !v.contains("Math") && !v.contains("console"));
    }

    #[test]
    fn top_level_declarations_drop_their_keyword() {
        let d = |js: &str| super::drop_top_level_declarations(js).unwrap();
        assert_eq!(
            d("var a=1,b=2;let c=3
const e=4;"),
            "a=1,b=2;c=3
e=4;"
        );
        assert_eq!(d("var a=1,b;f(b)"), "var b;a=1;f(b)");
        assert_eq!(d("var b;var {x}=o;f(b)"), "var b;var {x}=o;f(b)");
        assert_eq!(d("for(var i=0;i<2;i++);for(let j=0;j<2;j++);for(var k in o);"), "for(i=0;i<2;i++);for(let j=0;j<2;j++);for(k in o);");
        // a function's locals stay
        assert_eq!(d("function f(){var x=1;return x}var y=f()"), "function f(){var x=1;return x}y=f()");
    }

    /// A top-level variable without a value loses its declaration where nothing can read it before it has one.
    #[test]
    fn declarations_without_a_value() {
        let gone = |js: &str| {
            let out = super::drop_top_level_declarations(&format!("var x;{js}")).unwrap();
            assert!(out == js || out == format!("var x;{js}"), "{out}");
            out == js
        };
        for js in [
            "", "x=1;f(x)", "x=1,x++,x+=x", "f(x=1,x)", "for(x=0;x<4;x++)f(x);f(x)", "for(x in o)f(x)", "for(x of o){f(x)}",
            "q?x=1:x=2;f(x)", "if(q)x=1;else x=2;f(x)", "q&&(x=1,f(x))",
            // the arrow is made after the assignment, or assigns by itself
            "x=1;g=()=>f(x)", "g=()=>{x=0;f(x)}", "with(o){x=1;g=()=>f(x)}", "function g(){x=1;f(x)}", "typeof x;",
            // another x
            "function g(x){f(x)}",
        ] {
            assert!(gone(js), "{js}");
        }
        for js in [
            "f(x)", "x+=1", "x++", "x||=1", "x=x", "y=x,x=1", "f(x,x=1)", "g=()=>f(x);x=1", "x=1;function g(){f(x)}", "g=()=>{x=1};f(x)",
            "if(q)x=1;f(x)", "q&&(x=1);f(x)", "q||=x=1;f(x)", "for(x in o);f(x)", "for(;q;)x=1;f(x)", "for(;q;f(x)){if(p)continue;x=1}",
            "while(q){x=1}f(x)", "do{if(q)break;x=1}while(f(x))", "a:{if(q)break a;x=1}f(x)", "switch(q){case 1:x=1;case 2:f(x)}",
            "try{f();x=1}catch(e){}f(x)", "try{f();x=1}catch(e){f(x)}", "o?.[x=1];f(x)", "((a=x=1)=>f(x))(2)", "[a=x=1]=o;f(x)",
            "var [a=x=1]=o;f(x)", // x may be a property of o
            "with(o)x=1;f(x)",    // strict code can't assign a variable that isn't declared
            "class C{m(){x=1}}", "function g(){'use strict';x=1}", "x=1;delete x;f(x)", "x=1;eval(s)",
            // the search may leave a member of a group out, or put it later
            "/*@0.0@*/x=1;/*@0.1@*/y=2;/*@0.2@*/f(x)", "y=__MGALT__(0,(x=1),(2));f(x)",
        ] {
            assert!(!gone(js), "{js}");
        }
        // a function's own variables stay its own, with a value or without: as globals they would be slow
        for js in [
            "function g(){var x;x=1;f(x)}",
            "g=()=>{var x,y=2;for(x=0;x<y;x++)f(x)}",
            "g=function(){let x;x=1;f(x);{const y=x;f(y)}}",
            "onclick=()=>{for(var x=0;x<4;x++){var y;y=x;f(y)}}",
        ] {
            assert_eq!(super::drop_top_level_declarations(js).unwrap(), js);
        }
        // what the browser itself calls so stays as it was
        assert_eq!(super::drop_top_level_declarations("let status,b=1,c;status=c=2").unwrap(), "var status;b=1;status=c=2");
    }

    #[test]
    fn assigned_globals_are_searched() {
        let js = "a=1;b=performance.now();function f(x){return a+x}f(b);c={a};onclick=f;onresize=()=>f(1);name=2";
        let n = super::script_names(js, true, &[], &[], true, "", &Sites::default()).unwrap();
        // a is in a shorthand property: kept; b is searched; performance is the browser's
        assert!(n.names.contains(&"b".to_string()) && !n.names.contains(&"a".to_string()), "{:?}", n.names);
        assert!(!n.names.contains(&"performance".to_string()) && n.reserved.contains("performance"));
        // window's own properties keep their names: the browser reads them
        for w in ["onclick", "onresize", "name"] {
            assert!(!n.names.contains(&w.to_string()) && n.reserved.contains(w), "{w}");
        }
        let b = n.names.iter().position(|x| x == "b").unwrap();
        let x = n.names.iter().position(|x| x == "x").unwrap();
        // x's function doesn't use b: they may share a name
        assert!(!n.conflicts[x].contains(&b) && !n.conflicts[b].contains(&x));
        let named: Vec<String> = n.names.iter().map(|s| if s == "b" { "Q".to_string() } else { s.clone() }).collect();
        assert_eq!(n.fill(&named), "a=1;Q=performance.now();function f(x){return a+x}f(Q);c={a};onclick=f;onresize=()=>f(1);name=2");
        // off: globals stay
        assert!(!super::script_names(js, true, &[], &[], false, "", &Sites::default()).unwrap().names.contains(&"b".to_string()));
    }

    #[test]
    fn webgpu_constants_fold_without_minifying() {
        let js = "x={visibility: GPUShaderStage.COMPUTE, usage: GPUBufferUsage.STORAGE|GPUBufferUsage.COPY_DST}; // GPUMapMode.READ\ny=GPUColorWrite.ALL.toString()";
        assert_eq!(super::fold_webgpu_constants(js).unwrap(), "x={visibility: 4, usage: 128|8}; // GPUMapMode.READ\ny=(15).toString()");
        assert!(super::fold_webgpu_constants("GPUShaderStage.NOPE").is_err());
    }
}
