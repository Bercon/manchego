//! The type inference: declared types of variables, parameters,
//! struct fields and functions, constructors, swizzles, the builtins' rules and the arithmetic
//! rules. The scopes are the caller's (TypeEnv): the fold pass, the resolver's overload choice and
//! the size search's swizzle finder each keep their own.

use crate::glsl::ast::{Id, Module, Node};
use crate::glsl::parse::is_builtin_type;

const SWIZZLE_SETS: [&str; 3] = ["xyzw", "rgba", "stpq"];

const SAME_AS_FIRST: &[&str] = &[
    "radians", "degrees", "sin", "cos", "tan", "asin", "acos", "atan", "pow", "exp", "log", "exp2", "log2", "sqrt", "inversesqrt", "abs",
    "sign", "floor", "ceil", "fract", "mod", "min", "max", "clamp", "mix", "normalize", "faceforward", "reflect", "refract",
    "matrixCompMult", "not", "dFdx", "dFdy", "fwidth", // GLSL ES 3.00
    "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "trunc", "round", "roundEven", "transpose", "inverse",
    // WGSL (`select(f, t, c)`: f's type)
    "inverseSqrt", "saturate", "fma", "atan2", "select", "dpdx", "dpdy", "quantizeToF16",
];

fn builtin_var_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "gl_FragCoord" | "gl_FragColor" | "gl_Position" => "vec4",
        "gl_PointCoord" => "vec2",
        "gl_PointSize" | "gl_FragDepth" => "float",
        "gl_VertexID" | "gl_InstanceID" => "int",
        _ if name.starts_with("gl_Max") || name.starts_with("gl_Min") => "int",
        "gl_FrontFacing" | "true" | "false" => "bool",
        _ => return None,
    })
}

/// Components of a float / int / bool vector or scalar type, 0 for anything else.
pub fn vec_size(t: &str) -> usize {
    match t {
        "float" | "int" | "bool" => 1,
        _ => {
            let (head, last) = t.split_at(t.len().saturating_sub(1));
            if matches!(last, "2" | "3" | "4") && matches!(head, "vec" | "ivec" | "bvec") { last.parse().unwrap() } else { 0 }
        }
    }
}

fn scalar_of(t: &str) -> &str {
    match &t[..t.len().saturating_sub(1)] {
        "vec" => "float",
        "ivec" => "int",
        "bvec" => "bool",
        _ => t,
    }
}

pub fn vector(scalar: &str, n: usize) -> String {
    if n == 1 {
        return scalar.to_string();
    }
    let head = match scalar {
        "float" => "vec",
        "int" => "ivec",
        "bool" => "bvec",
        _ => panic!("vector of {scalar}"),
    };
    format!("{head}{n}")
}

/// The component indices of a swizzle (all letters from one set), else None.
pub fn swizzle_indices(name: &str) -> Option<Vec<u8>> {
    for s in SWIZZLE_SETS {
        if name.chars().all(|c| s.contains(c)) {
            return Some(name.chars().map(|c| s.find(c).unwrap() as u8).collect());
        }
    }
    None
}

/// The type of a WGSL integer literal without a suffix: abstract, it takes the type of what it
/// meets (`x*2` is an f32 for an f32 x).
const ABSTRACT_INT: &str = "{int}";

/// A WGSL type as the inference names it, GLSL's way: `f32` float, `vec3f` / `vec3<f32>` vec3,
/// `vec2i` ivec2, `vec4u` uvec4, `vec3<bool>` bvec3, `mat4x4f` mat4, `mat2x3f` mat2x3,
/// `array<T,N>` T[N]. A constructor whose element type comes from its arguments (`vec3(..)`) and
/// f16 are none (`?vec3`): no fold applies to them. Other names (functions, structs) as they are.
fn wgsl_canonical(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_whitespace()).collect();
    let scalar = |t: &str| -> Option<&'static str> {
        Some(match t {
            "f32" => "float",
            "i32" => "int",
            "u32" => "uint",
            "bool" => "bool",
            _ => return None,
        })
    };
    if let Some(t) = scalar(&n) {
        return t.to_string();
    }
    if let Some(inner) = n.strip_prefix("array<").and_then(|r| r.strip_suffix('>')) {
        return match inner.rsplit_once(',') {
            Some((t, len)) => format!("{}[{len}]", wgsl_canonical(t)),
            // runtime-sized (a storage buffer)
            None => format!("{}[]", wgsl_canonical(inner)),
        };
    }
    // vecN / matCxR with a suffix letter or a <scalar>
    let (head, elem) = if let Some((h, rest)) = n.split_once('<') {
        (h.to_string(), rest.strip_suffix('>').map(|e| e.to_string()))
    } else if n.len() > 4 && (n.starts_with("vec") || n.starts_with("mat")) && n.ends_with(['f', 'i', 'u', 'h']) {
        let (h, last) = n.split_at(n.len() - 1);
        (
            h.to_string(),
            Some(
                match last {
                    "f" => "f32",
                    "i" => "i32",
                    "u" => "u32",
                    _ => "f16",
                }
                .to_string(),
            ),
        )
    } else {
        (n.clone(), None)
    };
    if let Some(k) = head.strip_prefix("vec").filter(|k| matches!(*k, "2" | "3" | "4")) {
        return match elem.as_deref() {
            Some("f32") => format!("vec{k}"),
            Some("i32") => format!("ivec{k}"),
            Some("u32") => format!("uvec{k}"),
            Some("bool") => format!("bvec{k}"),
            _ => format!("?{n}"),
        };
    }
    if let Some(cr) = head.strip_prefix("mat").filter(|cr| cr.len() == 3 && cr.as_bytes()[1] == b'x') {
        return match elem.as_deref() {
            Some("f32") if cr[..1] == cr[2..] => format!("mat{}", &cr[..1]),
            Some("f32") => format!("mat{cr}"),
            _ => format!("?{n}"),
        };
    }
    n
}

/// A type the inference names (GLSL's way) as WGSL writes it: vec3 vec3f, ivec2 vec2i, bvec3
/// vec3<bool>, float f32, mat4 mat4x4f. None for the others.
fn wgsl_spelling(canonical: &str) -> Option<String> {
    Some(match canonical {
        "float" => "f32".into(),
        "int" => "i32".into(),
        "uint" => "u32".into(),
        "bool" => "bool".into(),
        _ => {
            let k = canonical.chars().last()?;
            let h = canonical.strip_suffix(k).filter(|_| matches!(k, '2'..='4'))?;
            match h {
                "vec" => format!("vec{k}f"),
                "ivec" => format!("vec{k}i"),
                "uvec" => format!("vec{k}u"),
                "bvec" => format!("vec{k}<bool>"),
                "mat" => format!("mat{k}x{k}f"),
                _ if h.starts_with("mat") && h.len() == 5 => format!("{canonical}f"),
                _ => return None,
            }
        }
    })
}

/// A type name as the inference names it: WGSL's through wgsl_canonical, GLSL's as written.
pub fn canonical_name(m: &Module, name: &str) -> String {
    if m.lang == crate::glsl::ast::Lang::Wgsl { wgsl_canonical(name) } else { name.to_string() }
}

/// A type the inference names, as the module's language writes it.
pub fn spelled(m: &Module, canonical: &str) -> String {
    if m.lang == crate::glsl::ast::Lang::Wgsl {
        wgsl_spelling(canonical).unwrap_or_else(|| canonical.to_string())
    } else {
        canonical.to_string()
    }
}

fn arith_type(a: Option<String>, b: Option<String>) -> Option<String> {
    let (a, b) = (a?, b?);
    if a == b {
        return Some(a);
    }
    if a == ABSTRACT_INT {
        return Some(b);
    }
    if b == ABSTRACT_INT {
        return Some(a);
    }
    if a == "float" || a == "int" {
        return Some(b);
    }
    if b == "float" || b == "int" {
        return Some(a);
    }
    if a.starts_with("mat") && b.starts_with("vec") {
        return Some(b);
    }
    if a.starts_with("vec") && b.starts_with("mat") {
        return Some(a);
    }
    None
}

/// The names the inference asks its caller about.
pub trait TypeEnv {
    /// A variable's declared type (scopes, module variables); None falls back to the builtins.
    fn lookup(&self, name: &str) -> Option<String>;
    /// Some(field type, None if no such field) when `s` is a struct, None when it isn't.
    fn struct_field(&self, s: &str, field: &str) -> Option<Option<String>>;
    fn is_struct(&self, s: &str) -> bool;
    /// The return type of a call to a user function named `name`, None when it isn't one.
    fn user_call(&self, m: &Module, call: Id, name: &str) -> Option<String>;
}

pub fn type_of<E: TypeEnv + ?Sized>(env: &E, m: &Module, e: Id) -> Option<String> {
    let wgsl = m.lang == crate::glsl::ast::Lang::Wgsl;
    match m.node(e) {
        // WGSL: `1f` f32, `1i` i32, `1u` u32, `1h` f16 (none), `1` abstract
        Node::Literal(l) if wgsl => match l.hex_text.as_deref().and_then(|t| t.chars().last()) {
            Some('f') if !l.hex_text.as_deref().unwrap().starts_with("0x") => Some("float".into()),
            Some('u' | 'U') => Some("uint".into()),
            Some('i') => Some("int".into()),
            Some('h') => None,
            _ if l.is_float => Some("float".into()),
            _ => Some(ABSTRACT_INT.into()),
        },
        Node::Literal(l) => Some(
            if l.is_float {
                "float"
            } else if l.hex_text.as_ref().is_some_and(|t| t.ends_with(['u', 'U'])) {
                "uint"
            } else {
                "int"
            }
            .to_string(),
        ),
        Node::Ident { name } => env.lookup(name).or_else(|| builtin_var_type(name).map(String::from)),
        Node::Unary { op, expr } => {
            if *op == "!" {
                Some("bool".to_string())
            } else {
                type_of(env, m, *expr)
            }
        }
        Node::Ternary { a, .. } => type_of(env, m, *a),
        // an assignment's value is its target's (also `a *= m`: the type of a)
        Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => type_of(env, m, *lhs),
        Node::Comma { right, .. } => type_of(env, m, *right),
        Node::Choice { options, .. } => type_of(env, m, options[0]),
        Node::Member { name, .. } if name == "length()" => Some("int".to_string()),
        Node::Member { expr, name } => {
            let base = type_of(env, m, *expr)?;
            if let Some(field) = env.struct_field(&base, name) {
                return field;
            }
            if vec_size(&base) > 1 && swizzle_indices(name).is_some() {
                return Some(vector(scalar_of(&base), name.len()));
            }
            None
        }
        Node::Index { expr, .. } => {
            let base = type_of(env, m, *expr)?;
            if let Some(k) = base.find('[') {
                return Some(base[..k].to_string());
            }
            if vec_size(&base) > 1 {
                return Some(scalar_of(&base).to_string());
            }
            if base.starts_with("mat") {
                return Some(format!("vec{}", &base[base.len() - 1..]));
            }
            None
        }
        Node::Call { callee, args } => {
            let canon = canonical_name(m, m.type_name(*callee));
            let name = canon.as_str();
            if wgsl && name.starts_with('?') {
                return None;
            }
            // an array constructor: `float[]` is sized by its arguments
            if let Some(elem) = name.strip_suffix("[]") {
                return Some(format!("{elem}[{}]", args.len()));
            }
            if name.contains('[') {
                return Some(name.to_string());
            }
            if is_builtin_type(name) || env.is_struct(name) {
                return Some(name.to_string());
            }
            if let Some(t) = env.user_call(m, e, name) {
                return Some(t);
            }
            if SAME_AS_FIRST.contains(&name) && !args.is_empty() {
                return type_of(env, m, args[0]);
            }
            match (name, args.len()) {
                ("step", 2) => return type_of(env, m, args[1]),
                ("smoothstep", 3) => return type_of(env, m, args[2]),
                _ => {}
            }
            match name {
                "length" | "distance" | "dot" => Some("float".to_string()),
                "cross" => Some("vec3".to_string()),
                "any" | "all" => Some("bool".to_string()),
                "determinant" => Some("float".to_string()),
                // textureSize gives an ivec; the other texture lookups (and texelFetch) a vec4
                "textureSize" | "textureDimensions" | "textureNumLevels" | "textureNumLayers" | "textureNumSamples" => None,
                _ if name.starts_with("textureSampleCompare") => Some("float".to_string()),
                _ if name.starts_with("texture") || name.starts_with("texelFetch") => Some("vec4".to_string()),
                "lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual" if !args.is_empty() => {
                    let t = type_of(env, m, args[0])?;
                    if vec_size(&t) > 1 { Some(vector("bool", vec_size(&t))) } else { None }
                }
                _ => None,
            }
        }
        Node::Binary { op, left, right } => {
            if matches!(*op, "<" | ">" | "<=" | ">=" | "==" | "!=" | "&&" | "||" | "^^") {
                return Some("bool".to_string());
            }
            arith_type(type_of(env, m, *left), type_of(env, m, *right))
        }
        _ => None,
    }
}

/// A declaration's type as the inference names it: as declared, or (WGSL `let x = ..`) its
/// value's, an abstract int becoming i32 unless it is a `const`.
pub fn declared_type<E: TypeEnv + ?Sized>(env: &E, m: &Module, ty: Id, init: Option<Id>, kind: &str) -> String {
    let written = m.type_name(ty);
    if !written.is_empty() || m.lang != crate::glsl::ast::Lang::Wgsl {
        return canonical_name(m, written);
    }
    match init.and_then(|i| type_of(env, m, i)) {
        Some(t) if t == ABSTRACT_INT && !kind.contains("const") => "int".into(),
        Some(t) => t,
        None => "?".into(),
    }
}

/// The folder's scopes: module variables, then a scope per function / block / for, with
/// functions by name (the last declaration of a name) and structs by name.
pub struct ScopedTypes {
    pub scopes: Vec<std::collections::HashMap<String, String>>,
    pub funcs: std::collections::HashMap<String, String>,
    pub structs: std::collections::HashMap<String, std::collections::HashMap<String, String>>,
}

impl ScopedTypes {
    pub fn new(m: &Module, decls: &[Id]) -> ScopedTypes {
        let mut funcs = std::collections::HashMap::new();
        let mut structs = std::collections::HashMap::new();
        let mut globals = std::collections::HashMap::new();
        for d in decls.iter().flat_map(|&d| m.declared(d)) {
            if let (Some(name), Some(members)) = (m.name(d), m.fields(d)) {
                let fields = members
                    .iter()
                    .map(|&mbr| match m.node(mbr) {
                        Node::Param { name, ty, .. } => (name.clone(), canonical_name(m, m.type_name(*ty))),
                        _ => unreachable!(),
                    })
                    .collect();
                structs.insert(name.to_string(), fields);
            }
            match m.node(d) {
                Node::Function { name, ret, .. } => {
                    funcs.insert(name.clone(), canonical_name(m, m.type_name(*ret)));
                }
                Node::VarDecl { name, ty, init, kind, .. } => {
                    let none = ScopedTypes { scopes: vec![], funcs: Default::default(), structs: Default::default() };
                    globals.insert(name.clone(), declared_type(&none, m, *ty, *init, kind));
                }
                _ => {}
            }
        }
        ScopedTypes { scopes: vec![globals], funcs, structs }
    }
    pub fn push(&mut self) {
        self.scopes.push(std::collections::HashMap::new());
    }
    pub fn pop(&mut self) {
        self.scopes.pop();
    }
    pub fn declare(&mut self, name: &str, ty: &str) {
        self.scopes.last_mut().unwrap().insert(name.to_string(), ty.to_string());
    }
}

impl TypeEnv for ScopedTypes {
    fn lookup(&self, name: &str) -> Option<String> {
        self.scopes.iter().rev().find_map(|s| s.get(name).cloned())
    }
    fn struct_field(&self, s: &str, field: &str) -> Option<Option<String>> {
        self.structs.get(s).map(|f| f.get(field).cloned())
    }
    fn is_struct(&self, s: &str) -> bool {
        self.structs.contains_key(s)
    }
    fn user_call(&self, _m: &Module, _call: Id, name: &str) -> Option<String> {
        self.funcs.get(name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::type_of;
    use crate::glsl::ast::Node;
    use crate::glsl::parse::parse;
    use crate::glsl::resolve::Resolver;

    #[test]
    fn expression_types() {
        // (expression, its type; "-" unknown), each the initializer of a local in main
        let cases = [
            ("gl_PointCoord", "vec2"),
            ("gl_FragDepth", "float"),
            ("gl_VertexID", "int"),
            ("gl_MaxDrawBuffers", "int"),
            ("gl_FrontFacing", "bool"),
            ("true", "bool"),
            ("0x1u", "uint"),
            ("1", "int"),
            ("p", "vec3"),
            ("p.x", "float"),
            ("q.yx", "ivec2"),
            ("r.xy", "bvec2"),
            ("s.f", "float"),
            ("s.g.y", "float"),
            ("s.nope", "-"),
            ("p.length()", "int"),
            ("a[1]", "float"),
            ("p[0]", "float"),
            ("q[0]", "int"),
            ("M[0]", "vec3"),
            ("s[0]", "-"),
            ("float[](1.,2.)", "float[2]"),
            ("float[2](1.,2.)", "float[2]"),
            ("S(1.,vec2(1.))", "S"),
            ("h(1.)", "float"),
            ("any(r)", "bool"),
            ("determinant(M)", "float"),
            ("textureSize(t,0)", "-"),
            ("texture2D(t,p.xy)", "vec4"),
            ("lessThan(p,p)", "bvec3"),
            ("equal(1.,1.)", "-"),
            ("cross(p,p)", "vec3"),
            ("length(p)", "float"),
            ("step(1.,p)", "vec3"),
            ("smoothstep(0.,1.,p)", "vec3"),
            ("abs(q)", "ivec2"),
            ("transpose(M)", "mat3"),
            ("(1.,p)", "vec3"),
            ("r.x?p:p", "vec3"),
            ("!true", "bool"),
            ("-q", "ivec2"),
            ("q*2", "ivec2"),
            ("p*2.", "vec3"),
            ("2.*p", "vec3"),
            ("M*p", "vec3"),
            ("p*M", "vec3"),
            ("M*M", "mat3"),
            ("p<p", "bool"),
            ("p+q", "-"),
            ("(1. /*| 2. */)", "float"),
        ];
        let decls: String = cases.iter().enumerate().map(|(k, (e, _))| format!("float x{k}={e};")).collect();
        let src = format!(
            "struct S{{float f;vec2 g;}};uniform S s;uniform vec3 p;uniform ivec2 q;uniform bvec2 r;uniform mat3 M;\
             uniform sampler2D t;uniform float a[3];float h(float x){{return x;}}void main(){{{decls}}}"
        );
        let m = parse(&src).unwrap();
        let r = Resolver::new(&m, &m.decls).unwrap();
        let inits: Vec<_> = (0..m.nodes.len() as u32)
            .filter_map(|n| match m.node(n) {
                Node::VarDecl { name, init: Some(i), .. } if name.starts_with('x') && name[1..].parse::<usize>().is_ok() => {
                    Some((name[1..].parse::<usize>().unwrap(), *i))
                }
                _ => None,
            })
            .collect();
        let failed: Vec<String> = inits
            .iter()
            .filter_map(|&(k, i)| {
                let got = type_of(&r, &m, i).unwrap_or_else(|| "-".into());
                (got != cases[k].1).then(|| format!("{}: got {got}, want {}", cases[k].0, cases[k].1))
            })
            .collect();
        assert_eq!(inits.len(), cases.len());
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
