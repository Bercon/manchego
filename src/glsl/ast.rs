//! The shader tree (GLSL and WGSL) as an arena: every node lives in
//! `Module::nodes` and refers to its children by `Id`, so passes and the size search can hold
//! handles to nodes (operands, choices, symbol occurrences) while they rewrite the tree.

use crate::glsl::dec::Dec;
use std::collections::HashMap;
use std::ops::{Index, IndexMut};
use std::sync::Arc;

pub type Id = u32;

/// The shading language of a module: the same tree serves GLSL and WGSL. In WGSL, the type names
/// are written as in the source (`vec3f`, `array<f32,4>`, `ptr<storage,array<f32>,read_write>`,
/// "" for a declaration without a type), declarations keep their attributes and address space in
/// their kind (`@group(0)@binding(1)var<storage,read_write>`; a plain `var` is ""), parameters
/// and struct members in qual, a return type in its Type's precision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Lang {
    #[default]
    Glsl,
    Wgsl,
}

/// A static copy of a string made at run time (WGSL attributes and address spaces, interpolation
/// qualifiers: the tree's qualifier fields are &'static str). Each distinct string is leaked once.
pub fn intern_dyn(s: &str) -> &'static str {
    static ALL: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut all = ALL.lock().unwrap();
    if let Some(k) = all.iter().find(|k| **k == s) {
        return k;
    }
    let k: &'static str = Box::leak(s.to_string().into_boxed_str());
    all.push(k);
    k
}

/// The part of the intro a module declaration belongs to: 0 is common (in front of every
/// program), 1.. are the programs (fragment shaders) in project order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Section(pub u8);

impl Section {
    pub fn is_common(self) -> bool {
        self.0 == 0
    }
    /// The program index (0-based) of a program part.
    pub fn program(self) -> usize {
        self.0 as usize - 1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Literal {
    /// Exact value, never negative (a minus is a Unary).
    pub value: Dec,
    pub is_float: bool,
    /// Kept as written, and never folded: hex ints (`0x1F`) and uint literals (`1u`, `0x1Fu`;
    /// their type is uint).
    pub hex_text: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Node {
    // -- expressions
    /// Also the callee of a Call and the type of declarations.
    Type {
        name: String,
        precision: &'static str,
    },
    Ident {
        name: String,
    },
    Literal(Literal),
    Unary {
        op: &'static str,
        expr: Id,
    },
    Binary {
        op: &'static str,
        left: Id,
        right: Id,
    },
    Ternary {
        cond: Id,
        a: Id,
        b: Id,
    },
    /// callee: a Type node (function, builtin, constructor or struct constructor)
    Call {
        callee: Id,
        args: Vec<Id>,
    },
    /// Alternative expressions; `options[0]` is the active one. hidden: made by the packer (print
    /// choices), the pretty print shows only the active one.
    /// Also a statement: a statement ALTERNATIVE, its options Blocks (is_stmt_choice), printed
    /// inline without braces (the names an option declares are its own, and the code around it
    /// may not declare them).
    Choice {
        options: Vec<Id>,
        hidden: bool,
    },
    Index {
        expr: Id,
        index: Id,
    },
    Member {
        expr: Id,
        name: String,
    },
    /// The comma operator `left, right` (an expression; a statement `a=1,b++;` is a comma Block).
    Comma {
        left: Id,
        right: Id,
    },
    // -- statements (Assign and IncDec are expressions too: `a=b=c`, `sin(s+=.7)`, `x[i++]`)
    /// One declarator (statement or module scope). kind: "", "const", "uniform", ... (a uniform
    /// block's member may have a layout in front of it, its instance is an INSTANCE).
    /// gone: not printed, as all its uses print its value (search::inlines)
    VarDecl {
        kind: &'static str,
        name: String,
        ty: Id,
        init: Option<Id>,
        section: Option<Section>,
        gone: bool,
    },
    Assign {
        lhs: Id,
        op: &'static str,
        rhs: Id,
    },
    /// prefix: `++i` (the new value) rather than `i++`; a statement is always postfix.
    IncDec {
        lhs: Id,
        op: &'static str,
        prefix: bool,
    },
    /// An expression statement: a call, or any other expression with a side effect (`c?a=1:b++;`,
    /// a for update `i++,j++`).
    CallStmt {
        call: Id,
    },
    Return {
        expr: Option<Id>,
    },
    /// break / continue / discard
    Keyword {
        word: &'static str,
    },
    /// comma: a body of expression statements printed as one: if(c)a=1,b++;
    Block {
        stmts: Vec<Id>,
        comma: bool,
    },
    /// then: a Block; other: an If, a Block or None
    If {
        cond: Id,
        then: Id,
        other: Option<Id>,
    },
    /// init: nothing, one Assign / IncDec / CallStmt, or the VarDecls of one declaration
    /// (`for (float a = 0., b = 1.; ...)`: same type, printed with the type once)
    For {
        init: Vec<Id>,
        cond: Option<Id>,
        update: Option<Id>,
        body: Id,
    },
    While {
        cond: Id,
        body: Id,
    },
    /// do body while (cond); body: a Block
    DoWhile {
        body: Id,
        cond: Id,
    },
    /// switch (expr) body; body: a Block whose statements include Case labels
    Switch {
        expr: Id,
        body: Id,
    },
    /// A label in a switch body: `case value:`, or `default:` (value None). WGSL: a clause's
    /// selectors are its labels, followed by its body (one Block).
    Case {
        value: Option<Id>,
    },
    /// WGSL `loop { body continuing { ... } }`; continuing: a Block, which may end in a BreakIf
    Loop {
        body: Id,
        continuing: Option<Id>,
    },
    /// WGSL `break if cond;` (the last statement of a continuing block)
    BreakIf {
        cond: Id,
    },
    /// A shader annotation (`/*@REORDER*/`, `/*@AND*/`, `/*@END_REORDER*/`): boundary index of
    /// reorder group `group`. Prints nothing; the search state turns the groups into statement
    /// runs and takes the marks out.
    Mark {
        group: u32,
        index: u32,
    },
    // -- declarations
    /// qual: "", "in", "out", "inout", "const", "const in" (struct members: "")
    Param {
        qual: &'static str,
        name: String,
        ty: Id,
    },
    Struct {
        name: String,
        members: Vec<Id>,
        section: Option<Section>,
    },
    /// GLSL ES 3.00 `layout(std140)uniform Name{members}instance;` layout: as printed, "" for
    /// none. Without an instance the members are names of the module, VarDecls of a uniform kind;
    /// with one they are its fields, Params, and the instance is a VarDecl whose type is the block.
    /// Members keep their order, and blocks theirs (their buffers are laid out by it).
    UniformBlock {
        layout: &'static str,
        name: String,
        members: Vec<Id>,
        instance: Option<Id>,
        section: Option<Section>,
    },
    /// attrs: WGSL attributes (`@compute@workgroup_size(8,8)`), "" in GLSL
    Function {
        ret: Id,
        name: String,
        params: Vec<Id>,
        body: Id,
        section: Option<Section>,
        attrs: &'static str,
    },
    Precision {
        precision: &'static str,
        ty: Id,
        section: Option<Section>,
    },
}

/// The kind of the VarDecl that is a uniform block's instance: the script doesn't see its name.
pub const INSTANCE: &str = "instance";

/// Whether a VarDecl's kind is a uniform's, a member of a block without an instance included.
pub fn is_uniform(kind: &str) -> bool {
    kind.ends_with("uniform")
}

/// A type name without its array size: `S[4]` -> `S`.
pub fn element_name(name: &str) -> &str {
    name.find('[').map_or(name, |k| &name[..k])
}

/// The arena: the nodes in chunks that the copies of a module share until one of them writes. A
/// copy costs one reference count, the first write to it the list of chunks and the chunk it
/// falls in, so the size search copies its state for every candidate at next to nothing.
#[derive(Clone, Debug, Default)]
pub struct Nodes {
    chunks: Arc<Vec<Arc<Vec<Node>>>>,
}

impl Nodes {
    /// Nodes per chunk.
    pub const CHUNK: usize = 64;

    pub fn len(&self) -> usize {
        self.chunks.last().map_or(0, |c| (self.chunks.len() - 1) * Nodes::CHUNK + c.len())
    }
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }
    pub fn push(&mut self, n: Node) {
        let chunks = Arc::make_mut(&mut self.chunks);
        match chunks.last_mut().filter(|c| c.len() < Nodes::CHUNK) {
            Some(c) => Arc::make_mut(c).push(n),
            None => {
                let mut c = Vec::with_capacity(Nodes::CHUNK);
                c.push(n);
                chunks.push(Arc::new(c));
            }
        }
    }
    /// The chunk a node is in (changed_chunks).
    pub fn chunk_of(id: Id) -> usize {
        id as usize / Nodes::CHUNK
    }
    /// Whether nothing was written to either since one was copied from the other.
    pub fn same(&self, other: &Nodes) -> bool {
        Arc::ptr_eq(&self.chunks, &other.chunks)
    }
    /// The chunks written to since one arena was copied from the other: as long as both exist, a
    /// write to a chunk they share makes a copy of it.
    pub fn changed_chunks<'a>(&'a self, other: &'a Nodes) -> impl Iterator<Item = usize> + 'a {
        (0..self.chunks.len()).filter(|&k| !other.chunks.get(k).is_some_and(|c| Arc::ptr_eq(c, &self.chunks[k])))
    }
}

impl Index<usize> for Nodes {
    type Output = Node;
    fn index(&self, i: usize) -> &Node {
        &self.chunks[i / Nodes::CHUNK][i % Nodes::CHUNK]
    }
}

impl IndexMut<usize> for Nodes {
    fn index_mut(&mut self, i: usize) -> &mut Node {
        &mut Arc::make_mut(&mut Arc::make_mut(&mut self.chunks)[i / Nodes::CHUNK])[i % Nodes::CHUNK]
    }
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub nodes: Nodes,
    pub decls: Vec<Id>,
    pub info: Arc<ModuleInfo>,
    pub lang: Lang,
    /// WGSL: print `if(c)`, `while(c)`, `switch(c)` with the optional parentheses
    pub cond_parens: bool,
    /// float literals with an exponent may print without one, a choice for the search
    /// (manchego.yaml "opt.literal_spellings", default on)
    pub literal_spellings: bool,
    /// GLSL ES 3.00 (api: webgl2): bitwise operators, and loop conditions not limited to
    /// `index op constant` (GLSL ES 1.00 Appendix A)
    pub glsl_es3: bool,
}

/// What a module has besides its tree, shared by its copies (Arc::make_mut to change it).
#[derive(Clone, Debug, Default)]
pub struct ModuleInfo {
    /// The part names, indexed by Section (parse_program; empty for a module without parts).
    pub parts: Vec<String>,
    /// WGSL directives (`enable f16;`), as written, with their part: printed first.
    pub directives: Vec<(Section, String)>,
    /// Letters the script replaces in the shader text at run time (project "source.substituted_letters"):
    /// each is a name of unknown type no declaration has, and no generated name contains them.
    pub substituted_letters: String,
    /// Module-scope names the script refers to as `$name` (kept by dce, renamed with the
    /// script), entry points as written.
    pub script_names: Vec<String>,
    /// WGSL's entry points, in source order.
    pub entries: Vec<EntryPoint>,
    /// annotated `REORDER` groups of terms (`a + b - c`, from annotations::shader_marks): per group the
    /// Binary nodes of a left-leaning chain, innermost first; each member is its node's operator
    /// and right operand, and the search swaps them
    pub term_groups: Vec<Vec<Id>>,
    /// the shaders' name annotations (`x /*@keep*/`, `x /*@name q*/`)
    pub pins: Vec<crate::annotations::Pin>,
}

/// A WGSL entry point: its part, its name in the module (`main`, `main_<part>`, ...; is_entry) and in
/// the source.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryPoint {
    pub section: Section,
    pub name: String,
    pub written: String,
}

impl Module {
    pub fn add(&mut self, n: Node) -> Id {
        self.nodes.push(n);
        (self.nodes.len() - 1) as Id
    }
    pub fn node(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }
    pub fn node_mut(&mut self, id: Id) -> &mut Node {
        &mut self.nodes[id as usize]
    }
    /// The name of a named node (Type, Ident, VarDecl, Param, Struct, UniformBlock, Function), else
    /// None. An array type's is its element's (`S[4]` -> S); in WGSL a template type's is its one
    /// user word (`array<S,4>` -> S), else the whole text.
    pub fn name(&self, id: Id) -> Option<&str> {
        match self.node(id) {
            Node::Type { name, .. } if self.lang == Lang::Wgsl && name.contains('<') => Some(match crate::wgsl::names::user_word(name) {
                Some((a, b)) => &name[a..b],
                None => name,
            }),
            Node::Type { name, .. } if self.lang == Lang::Glsl => Some(element_name(name)),
            Node::Type { name, .. }
            | Node::Ident { name }
            | Node::VarDecl { name, .. }
            | Node::Param { name, .. }
            | Node::Struct { name, .. }
            | Node::UniformBlock { name, .. }
            | Node::Function { name, .. } => Some(name),
            _ => None,
        }
    }
    pub fn set_name(&mut self, id: Id, new: &str) {
        let wgsl = self.lang == Lang::Wgsl;
        match self.node_mut(id) {
            Node::Type { name, .. } if wgsl && name.contains('<') => {
                if let Some((a, b)) = crate::wgsl::names::user_word(name) {
                    name.replace_range(a..b, new);
                }
            }
            Node::Type { name, .. } if !wgsl => {
                let end = element_name(name).len();
                name.replace_range(..end, new);
            }
            Node::Type { name, .. }
            | Node::Ident { name }
            | Node::VarDecl { name, .. }
            | Node::Param { name, .. }
            | Node::Struct { name, .. }
            | Node::UniformBlock { name, .. }
            | Node::Function { name, .. } => {
                name.clear();
                name.push_str(new)
            }
            n => panic!("set_name on {n:?}"),
        }
    }
    pub fn section(&self, id: Id) -> Option<Section> {
        match self.node(id) {
            Node::VarDecl { section, .. }
            | Node::Struct { section, .. }
            | Node::UniformBlock { section, .. }
            | Node::Function { section, .. }
            | Node::Precision { section, .. } => *section,
            _ => None,
        }
    }
    pub fn set_section(&mut self, id: Id, s: Section) {
        for v in self.declared(id) {
            if v != id {
                self.set_section(v, s);
            }
        }
        match self.node_mut(id) {
            Node::VarDecl { section, .. }
            | Node::Struct { section, .. }
            | Node::UniformBlock { section, .. }
            | Node::Function { section, .. }
            | Node::Precision { section, .. } => *section = Some(s),
            n => panic!("set_section on {n:?}"),
        }
    }
    /// The nodes whose names a module declaration declares: itself, and a uniform block's instance
    /// or else its members. None for a default precision.
    pub fn declared(&self, id: Id) -> Vec<Id> {
        match self.node(id) {
            Node::Precision { .. } => vec![],
            Node::UniformBlock { instance: Some(i), .. } => vec![id, *i],
            Node::UniformBlock { members, .. } => std::iter::once(id).chain(members.iter().copied()).collect(),
            _ => vec![id],
        }
    }
    /// The nodes whose names the module's declarations declare.
    pub fn module_names(&self) -> impl Iterator<Item = Id> + '_ {
        self.decls.iter().flat_map(|&d| self.declared(d))
    }
    /// The members of a struct, or the fields of a uniform block's instance.
    pub fn fields(&self, id: Id) -> Option<&[Id]> {
        match self.node(id) {
            Node::Struct { members, .. } | Node::UniformBlock { members, instance: Some(_), .. } => Some(members),
            _ => None,
        }
    }
    /// The type name of a Type node.
    pub fn type_name(&self, id: Id) -> &str {
        match self.node(id) {
            Node::Type { name, .. } => name,
            n => panic!("not a type: {n:?}"),
        }
    }
    /// A Type node's (name, precision), for comparing types.
    pub fn type_key(&self, id: Id) -> (&str, &'static str) {
        match self.node(id) {
            Node::Type { name, precision } => (name, precision),
            n => panic!("not a type: {n:?}"),
        }
    }
    /// The active expression: Choices followed through `options[0]`.
    pub fn active(&self, mut id: Id) -> Id {
        while let Node::Choice { options, .. } = self.node(id) {
            id = options[0];
        }
        id
    }
    /// Whether a statement is a declaration that isn't printed.
    pub fn gone(&self, id: Id) -> bool {
        matches!(self.node(id), Node::VarDecl { gone: true, .. })
    }
    pub fn set_gone(&mut self, id: Id, on: bool) {
        if self.gone(id) != on
            && let Node::VarDecl { gone, .. } = self.node_mut(id)
        {
            *gone = on;
        }
    }
    /// Copy the subtree at `id` (from `src`) into this module; returns the new root.
    pub fn import(&mut self, src: &Module, id: Id) -> Id {
        let mut n = src.node(id).clone();
        map_children(&mut n, |c| self.import(src, c));
        self.add(n)
    }
    /// import, recording each node's new id.
    fn import_mapped(&mut self, src: &Module, id: Id, map: &mut HashMap<Id, Id>) -> Id {
        let mut n = src.node(id).clone();
        map_children(&mut n, |c| self.import_mapped(src, c, map));
        let new = self.add(n);
        map.insert(id, new);
        new
    }
    /// A deep copy of the subtree at `id` within this module.
    pub fn deep_copy(&mut self, id: Id) -> Id {
        let mut n = self.node(id).clone();
        let kids: Vec<Id> = children(&n);
        let mut copies = Vec::with_capacity(kids.len());
        for k in kids {
            copies.push(self.deep_copy(k));
        }
        let mut it = copies.into_iter();
        map_children(&mut n, |_| it.next().unwrap());
        self.add(n)
    }
    /// A module holding only the subtrees reachable from the declarations (drops garbage nodes
    /// left behind by rewrites; ids change).
    pub fn compact(&self) -> Module {
        let mut m = Module::default();
        let mut map = HashMap::new();
        let decls: Vec<Id> = self.decls.iter().map(|&d| m.import_mapped(self, d, &mut map)).collect();
        m.decls = decls;
        m.info = self.info.clone();
        if !self.info.term_groups.is_empty() {
            // a group whose nodes the rewrites dropped is dropped
            Arc::make_mut(&mut m.info).term_groups =
                self.info.term_groups.iter().filter_map(|g| g.iter().map(|b| map.get(b).copied()).collect::<Option<Vec<Id>>>()).collect();
        }
        m.lang = self.lang;
        m.cond_parens = self.cond_parens;
        m.literal_spellings = self.literal_spellings;
        m.glsl_es3 = self.glsl_es3;
        m
    }
}

/// A statement ALTERNATIVE: a Choice whose options are Blocks.
pub fn is_stmt_choice(m: &Module, id: Id) -> bool {
    matches!(m.node(id), Node::Choice { options, .. } if matches!(m.node(options[0]), Node::Block { .. }))
}

/// The statements as printed: each statement ALTERNATIVE replaced by its active option's
/// statements (recursively), the declarations that are gone left out.
pub fn flat_stmts(m: &Module, stmts: &[Id]) -> Vec<Id> {
    let mut out = Vec::with_capacity(stmts.len());
    for &s in stmts {
        if is_stmt_choice(m, s) {
            let Node::Block { stmts: inner, .. } = m.node(m.active(s)) else { unreachable!() };
            out.extend(flat_stmts(m, inner));
        } else if !m.gone(s) {
            out.push(s);
        }
    }
    out
}

/// The child ids of a node, in source order.
pub fn children(n: &Node) -> Vec<Id> {
    let mut out = Vec::new();
    for_each_child(n, |c| out.push(c));
    out
}

fn for_each_child(n: &Node, mut f: impl FnMut(Id)) {
    match n {
        Node::Type { .. } | Node::Ident { .. } | Node::Literal(_) | Node::Keyword { .. } | Node::Mark { .. } => {}
        Node::Unary { expr, .. } => f(*expr),
        Node::Binary { left, right, .. } => {
            f(*left);
            f(*right)
        }
        Node::Ternary { cond, a, b } => {
            f(*cond);
            f(*a);
            f(*b)
        }
        Node::Call { callee, args } => {
            f(*callee);
            args.iter().for_each(|&a| f(a))
        }
        Node::Choice { options, .. } => options.iter().for_each(|&a| f(a)),
        Node::Index { expr, index } => {
            f(*expr);
            f(*index)
        }
        Node::Member { expr, .. } => f(*expr),
        Node::Comma { left, right } => {
            f(*left);
            f(*right)
        }
        Node::VarDecl { ty, init, .. } => {
            f(*ty);
            if let Some(i) = init {
                f(*i)
            }
        }
        Node::Assign { lhs, rhs, .. } => {
            f(*lhs);
            f(*rhs)
        }
        Node::IncDec { lhs, .. } => f(*lhs),
        Node::CallStmt { call } => f(*call),
        Node::Return { expr } => {
            if let Some(e) = expr {
                f(*e)
            }
        }
        Node::Block { stmts, .. } => stmts.iter().for_each(|&a| f(a)),
        Node::If { cond, then, other } => {
            f(*cond);
            f(*then);
            if let Some(o) = other {
                f(*o)
            }
        }
        Node::For { init, cond, update, body } => {
            init.iter().for_each(|&a| f(a));
            for x in [cond, update].into_iter().flatten() {
                f(*x)
            }
            f(*body)
        }
        Node::While { cond, body } => {
            f(*cond);
            f(*body)
        }
        Node::DoWhile { body, cond } => {
            f(*body);
            f(*cond)
        }
        Node::Switch { expr, body } => {
            f(*expr);
            f(*body)
        }
        Node::Case { value } => {
            if let Some(v) = value {
                f(*v)
            }
        }
        Node::Loop { body, continuing } => {
            f(*body);
            if let Some(c) = continuing {
                f(*c)
            }
        }
        Node::BreakIf { cond } => f(*cond),
        Node::Param { ty, .. } => f(*ty),
        Node::Struct { members, .. } => members.iter().for_each(|&a| f(a)),
        Node::UniformBlock { members, instance, .. } => members.iter().chain(instance).for_each(|&a| f(a)),
        Node::Function { ret, params, body, .. } => {
            f(*ret);
            params.iter().for_each(|&a| f(a));
            f(*body)
        }
        Node::Precision { ty, .. } => f(*ty),
    }
}

/// Replace every child id of a node by f(child), in source order.
fn map_children(n: &mut Node, mut f: impl FnMut(Id) -> Id) {
    match n {
        Node::Type { .. } | Node::Ident { .. } | Node::Literal(_) | Node::Keyword { .. } | Node::Mark { .. } => {}
        Node::Unary { expr, .. } => *expr = f(*expr),
        Node::Binary { left, right, .. } => {
            *left = f(*left);
            *right = f(*right)
        }
        Node::Ternary { cond, a, b } => {
            *cond = f(*cond);
            *a = f(*a);
            *b = f(*b)
        }
        Node::Call { callee, args } => {
            *callee = f(*callee);
            args.iter_mut().for_each(|a| *a = f(*a))
        }
        Node::Choice { options, .. } => options.iter_mut().for_each(|a| *a = f(*a)),
        Node::Index { expr, index } => {
            *expr = f(*expr);
            *index = f(*index)
        }
        Node::Member { expr, .. } => *expr = f(*expr),
        Node::Comma { left, right } => {
            *left = f(*left);
            *right = f(*right)
        }
        Node::VarDecl { ty, init, .. } => {
            *ty = f(*ty);
            if let Some(i) = init {
                *i = f(*i)
            }
        }
        Node::Assign { lhs, rhs, .. } => {
            *lhs = f(*lhs);
            *rhs = f(*rhs)
        }
        Node::IncDec { lhs, .. } => *lhs = f(*lhs),
        Node::CallStmt { call } => *call = f(*call),
        Node::Return { expr } => {
            if let Some(e) = expr {
                *e = f(*e)
            }
        }
        Node::Block { stmts, .. } => stmts.iter_mut().for_each(|a| *a = f(*a)),
        Node::If { cond, then, other } => {
            *cond = f(*cond);
            *then = f(*then);
            if let Some(o) = other {
                *o = f(*o)
            }
        }
        Node::For { init, cond, update, body } => {
            init.iter_mut().for_each(|a| *a = f(*a));
            for x in [cond, update].into_iter().flatten() {
                *x = f(*x)
            }
            *body = f(*body)
        }
        Node::While { cond, body } => {
            *cond = f(*cond);
            *body = f(*body)
        }
        Node::DoWhile { body, cond } => {
            *body = f(*body);
            *cond = f(*cond)
        }
        Node::Switch { expr, body } => {
            *expr = f(*expr);
            *body = f(*body)
        }
        Node::Case { value } => {
            if let Some(v) = value {
                *v = f(*v)
            }
        }
        Node::Loop { body, continuing } => {
            *body = f(*body);
            if let Some(c) = continuing {
                *c = f(*c)
            }
        }
        Node::BreakIf { cond } => *cond = f(*cond),
        Node::Param { ty, .. } => *ty = f(*ty),
        Node::Struct { members, .. } => members.iter_mut().for_each(|a| *a = f(*a)),
        Node::UniformBlock { members, instance, .. } => members.iter_mut().chain(instance).for_each(|a| *a = f(*a)),
        Node::Function { ret, params, body, .. } => {
            *ret = f(*ret);
            params.iter_mut().for_each(|a| *a = f(*a));
            *body = f(*body)
        }
        Node::Precision { ty, .. } => *ty = f(*ty),
    }
}

/// Structural equality of two subtrees: every field counts (Choice.hidden too) except the module
/// declarations' section. resolve_a: follow Choices on the a side through `options[0]`.
pub fn tree_eq(a: &Module, ai: Id, b: &Module, bi: Id, resolve_a: bool) -> bool {
    let ai = if resolve_a { a.active(ai) } else { ai };
    let (na, nb) = (a.node(ai), b.node(bi));
    if let Some(flat) = flat_block(a, na, resolve_a) {
        return matches!((na, nb), (Node::Block { comma: c, .. }, Node::Block { stmts, comma: d }) if c == d && stmts.len() == flat.len()
            && flat.iter().zip(stmts).all(|(&x, &y)| tree_eq(a, x, b, y, resolve_a)));
    }
    if !same_head(na, nb) {
        return false;
    }
    let (ca, cb) = (children(na), children(nb));
    ca.len() == cb.len() && ca.iter().zip(&cb).all(|(&x, &y)| tree_eq(a, x, b, y, resolve_a))
}

/// resolve_a: a Block holding a statement ALTERNATIVE compares as its printed statements.
fn flat_block(a: &Module, na: &Node, resolve_a: bool) -> Option<Vec<Id>> {
    match na {
        Node::Block { stmts, .. } if resolve_a && stmts.iter().any(|&s| is_stmt_choice(a, s) || a.gone(s)) => Some(flat_stmts(a, stmts)),
        _ => None,
    }
}

/// The innermost subtrees where two trees differ (tree_eq's walk), as fingerprints.
pub fn tree_difference(a: &Module, ai: Id, b: &Module, bi: Id, resolve_a: bool) -> Option<(String, String)> {
    let ai = if resolve_a { a.active(ai) } else { ai };
    let (na, nb) = (a.node(ai), b.node(bi));
    let (ca, cb) = (flat_block(a, na, resolve_a).unwrap_or_else(|| children(na)), children(nb));
    let head = match (na, nb) {
        (Node::Block { comma: c, .. }, Node::Block { comma: d, .. }) if resolve_a => c == d,
        _ => same_head(na, nb),
    };
    if head && ca.len() == cb.len() {
        let mut deeper = ca.iter().zip(&cb).filter_map(|(&x, &y)| tree_difference(a, x, b, y, resolve_a));
        return deeper.next();
    }
    let cut = |s: String| if s.len() > 300 { format!("{}...", &s[..300]) } else { s };
    Some((cut(node_repr(a, ai)), cut(node_repr(b, bi))))
}

/// The node's own fields are equal (tree_eq without the children).
fn same_head(na: &Node, nb: &Node) -> bool {
    match (na, nb) {
        (Node::Type { name: x, precision: p }, Node::Type { name: y, precision: q }) => x == y && p == q,
        (Node::Ident { name: x }, Node::Ident { name: y }) => x == y,
        (Node::Literal(x), Node::Literal(y)) => x.value == y.value && x.is_float == y.is_float && (x.is_float || x.hex_text == y.hex_text),
        (Node::Unary { op: x, .. }, Node::Unary { op: y, .. }) => x == y,
        (Node::Binary { op: x, .. }, Node::Binary { op: y, .. }) => x == y,
        (Node::Ternary { .. }, Node::Ternary { .. }) => true,
        (Node::Call { args: x, .. }, Node::Call { args: y, .. }) => x.len() == y.len(),
        (Node::Choice { options: x, hidden: h }, Node::Choice { options: y, hidden: k }) => x.len() == y.len() && h == k,
        (Node::Index { .. }, Node::Index { .. }) => true,
        (Node::Member { name: x, .. }, Node::Member { name: y, .. }) => x == y,
        (Node::Comma { .. }, Node::Comma { .. }) => true,
        (Node::VarDecl { kind: k1, name: n1, init: i1, .. }, Node::VarDecl { kind: k2, name: n2, init: i2, .. }) => {
            k1 == k2 && n1 == n2 && i1.is_some() == i2.is_some()
        }
        (Node::Assign { op: x, .. }, Node::Assign { op: y, .. }) => x == y,
        (Node::IncDec { op: x, prefix: p, .. }, Node::IncDec { op: y, prefix: q, .. }) => x == y && p == q,
        (Node::CallStmt { .. }, Node::CallStmt { .. }) => true,
        (Node::Return { expr: x }, Node::Return { expr: y }) => x.is_some() == y.is_some(),
        (Node::Keyword { word: x }, Node::Keyword { word: y }) => x == y,
        (Node::Block { stmts: x, comma: c }, Node::Block { stmts: y, comma: d }) => x.len() == y.len() && c == d,
        (Node::If { other: x, .. }, Node::If { other: y, .. }) => x.is_some() == y.is_some(),
        (Node::For { init: i1, cond: c1, update: u1, .. }, Node::For { init: i2, cond: c2, update: u2, .. }) => {
            i1.len() == i2.len() && c1.is_some() == c2.is_some() && u1.is_some() == u2.is_some()
        }
        (Node::While { .. }, Node::While { .. }) => true,
        (Node::DoWhile { .. }, Node::DoWhile { .. }) => true,
        (Node::Switch { .. }, Node::Switch { .. }) => true,
        (Node::Case { value: x }, Node::Case { value: y }) => x.is_some() == y.is_some(),
        (Node::Loop { continuing: x, .. }, Node::Loop { continuing: y, .. }) => x.is_some() == y.is_some(),
        (Node::BreakIf { .. }, Node::BreakIf { .. }) => true,
        (Node::Mark { group: g1, index: i1 }, Node::Mark { group: g2, index: i2 }) => g1 == g2 && i1 == i2,
        (Node::Param { qual: q1, name: n1, .. }, Node::Param { qual: q2, name: n2, .. }) => q1 == q2 && n1 == n2,
        (Node::Struct { name: x, members: m1, .. }, Node::Struct { name: y, members: m2, .. }) => x == y && m1.len() == m2.len(),
        (
            Node::UniformBlock { layout: l1, name: x, members: m1, instance: i1, .. },
            Node::UniformBlock { layout: l2, name: y, members: m2, instance: i2, .. },
        ) => l1 == l2 && x == y && m1.len() == m2.len() && i1.is_some() == i2.is_some(),
        (Node::Function { name: x, params: p1, attrs: a1, .. }, Node::Function { name: y, params: p2, attrs: a2, .. }) => {
            x == y && p1.len() == p2.len() && a1 == a2
        }
        (Node::Precision { precision: x, .. }, Node::Precision { precision: y, .. }) => x == y,
        _ => false,
    }
}

/// Two modules have the same declarations.
pub fn module_eq(a: &Module, b: &Module, resolve_a: bool) -> bool {
    a.decls.len() == b.decls.len() && a.decls.iter().zip(&b.decls).all(|(&x, &y)| tree_eq(a, x, b, y, resolve_a))
}

/// A structural fingerprint of a subtree (every field but the
/// declarations' section).
pub fn node_repr(m: &Module, id: Id) -> String {
    let mut out = String::new();
    fn go(m: &Module, id: Id, out: &mut String) {
        let n = m.node(id);
        let head = match n {
            Node::Type { name, precision } => format!("T({name},{precision}"),
            Node::Ident { name } => format!("I({name}"),
            // a float's text is only its spelling
            Node::Literal(l) => format!("L({},{},{:?}", l.value.to_sci(), l.is_float, l.hex_text.as_ref().filter(|_| !l.is_float)),
            Node::Unary { op, .. } => format!("U({op}"),
            Node::Binary { op, .. } => format!("B({op}"),
            Node::Ternary { .. } => "?(".to_string(),
            Node::Call { .. } => "C(".to_string(),
            Node::Choice { hidden, .. } => format!("Ch({hidden}"),
            Node::Index { .. } => "Ix(".to_string(),
            Node::Member { name, .. } => format!("M({name}"),
            Node::Comma { .. } => ",(".to_string(),
            Node::VarDecl { kind, name, init, .. } => format!("V({kind},{name},{}", init.is_some()),
            Node::Assign { op, .. } => format!("A({op}"),
            Node::IncDec { op, prefix, .. } => format!("ID({op}{}", if *prefix { ",pre" } else { "" }),
            Node::CallStmt { .. } => "CS(".to_string(),
            Node::Return { expr } => format!("R({}", expr.is_some()),
            Node::Keyword { word } => format!("K({word}"),
            Node::Block { comma, .. } => format!("Bl({comma}"),
            Node::If { other, .. } => format!("If({}", other.is_some()),
            Node::For { init, cond, update, .. } => format!("F({},{},{}", init.len(), cond.is_some(), update.is_some()),
            Node::While { .. } => "W(".to_string(),
            Node::DoWhile { .. } => "DW(".to_string(),
            Node::Switch { .. } => "Sw(".to_string(),
            Node::Case { value } => format!("Ca({}", value.is_some()),
            Node::Loop { continuing, .. } => format!("Lp({}", continuing.is_some()),
            Node::BreakIf { .. } => "BI(".to_string(),
            Node::Mark { group, index } => format!("Mk({group},{index}"),
            Node::Param { qual, name, .. } => format!("P({qual},{name}"),
            Node::Struct { name, .. } => format!("S({name}"),
            Node::UniformBlock { layout, name, instance, .. } => format!("UB({layout},{name},{}", instance.is_some()),
            Node::Function { name, attrs, .. } => format!("Fn({name},{attrs}"),
            Node::Precision { precision, .. } => format!("Pr({precision}"),
        };
        out.push_str(&head);
        for c in children(n) {
            out.push(',');
            go(m, c, out);
        }
        out.push(')');
    }
    go(m, id, &mut out);
    out
}
