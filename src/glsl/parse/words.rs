//! The words of GLSL ES 1.00 and 3.00: builtins, keywords, qualifiers and operators with their
//! precedence, and the static copies of them the tree refers to.

pub const BUILTIN_TYPES: &[&str] = &[
    "void", "bool", "int", "float", "vec2", "vec3", "vec4", "bvec2", "bvec3", "bvec4", "ivec2", "ivec3", "ivec4", "mat2", "mat3", "mat4",
    "sampler2D", "samplerCube", // GLSL ES 3.00
    "uint", "uvec2", "uvec3", "uvec4", "mat2x2", "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4",
    "sampler3D", "samplerCubeShadow", "sampler2DShadow", "sampler2DArray", "sampler2DArrayShadow", "isampler2D", "isampler3D",
    "isamplerCube", "isampler2DArray", "usampler2D", "usampler3D", "usamplerCube", "usampler2DArray",
];
pub const BUILTIN_FUNCTIONS: &[&str] = &[
    "radians", "degrees", "sin", "cos", "tan", "asin", "acos", "atan", "pow", "exp", "log", "exp2", "log2", "sqrt", "inversesqrt", "abs",
    "sign", "floor", "ceil", "fract", "mod", "min", "max", "clamp", "mix", "step", "smoothstep", "length", "distance", "dot", "cross",
    "normalize", "faceforward", "reflect", "refract", "matrixCompMult", "lessThan", "lessThanEqual", "greaterThan", "greaterThanEqual",
    "equal", "notEqual", "any", "all", "not", "texture2D", "texture2DProj", "texture2DLod", "texture2DProjLod", "textureCube",
    "textureCubeLod", "dFdx", "dFdy", "fwidth", // GLSL ES 3.00
    "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "trunc", "round", "roundEven", "modf", "isnan", "isinf", "floatBitsToInt",
    "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat", "packSnorm2x16", "unpackSnorm2x16", "packUnorm2x16", "unpackUnorm2x16",
    "packHalf2x16", "unpackHalf2x16", "outerProduct", "transpose", "determinant", "inverse", "texture", "textureProj", "textureLod",
    "textureOffset", "textureProjOffset", "textureLodOffset", "textureProjLod", "textureProjLodOffset", "texelFetch", "texelFetchOffset",
    "textureGrad", "textureGradOffset", "textureProjGrad", "textureProjGradOffset", "textureSize",
];
pub const BUILTIN_VARIABLES: &[&str] = &[
    "gl_FragCoord", "gl_FragColor", "gl_FragData", "gl_FrontFacing", "gl_PointCoord", "gl_Position", "gl_PointSize", "true", "false",
    "gl_FragDepth", "gl_VertexID", "gl_InstanceID", "gl_DepthRange", // the implementation's limits (ints)
    "gl_MaxVertexAttribs", "gl_MaxVertexUniformVectors", "gl_MaxVaryingVectors", "gl_MaxVertexOutputVectors", "gl_MaxFragmentInputVectors",
    "gl_MaxVertexTextureImageUnits", "gl_MaxCombinedTextureImageUnits", "gl_MaxTextureImageUnits", "gl_MaxFragmentUniformVectors",
    "gl_MaxDrawBuffers", "gl_MinProgramTexelOffset", "gl_MaxProgramTexelOffset",
];
pub const KEYWORDS: &[&str] = &[
    "attribute", "const", "uniform", "varying", "break", "continue", "do", "for", "while", "if", "else", "in", "out", "inout", "float",
    "int", "void", "bool", "true", "false", "lowp", "mediump", "highp", "precision", "invariant", "discard", "return", "mat2", "mat3",
    "mat4", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "bvec2", "bvec3", "bvec4", "sampler2D", "samplerCube", "struct", "asm",
    "class", "union", "enum", "typedef", "template", "this", "packed", "goto", "switch", "default", "inline", "noinline", "volatile",
    "public", "static", "extern", "external", "interface", "flat", "long", "short", "double", "half", "fixed", "unsigned", "superp",
    "input", "output", "hvec2", "hvec3", "hvec4", "dvec2", "dvec3", "dvec4", "fvec2", "fvec3", "fvec4", "sampler1D", "sampler3D",
    "sampler1DShadow", "sampler2DShadow", "sampler2DRect", "sampler3DRect", "sampler2DRectShadow", "sizeof", "cast", "namespace", "using",
    // GLSL ES 3.00 (its reserved words for later versions are left out: they are longer than any generated
    // name, and a GLSL ES 1.00 shader may use them as names)
    "layout", "centroid", "smooth", "case", "uint", "uvec2", "uvec3", "uvec4", "mat2x2", "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4",
    "mat4x2", "mat4x3", "mat4x4", "samplerCubeShadow", "sampler2DArray", "sampler2DArrayShadow", "isampler2D", "isampler3D",
    "isamplerCube", "isampler2DArray", "usampler2D", "usampler3D", "usamplerCube", "usampler2DArray",
];
pub(super) const PRECISIONS: &[&str] = &["lowp", "mediump", "highp"];
/// The kinds of a module `in` / `out` declaration (GLSL ES 3.00): plain, or with a location.
pub(super) const IO_KINDS: &[&str] = &[
    "in", "out", "layout(location=0)out", "layout(location=1)out", "layout(location=2)out", "layout(location=3)out",
    "layout(location=4)out", "layout(location=5)out", "layout(location=6)out", "layout(location=7)out", "layout(location=0)in",
    "layout(location=1)in", "layout(location=2)in", "layout(location=3)in", "layout(location=4)in", "layout(location=5)in",
    "layout(location=6)in", "layout(location=7)in",
];

/// A module `out` variable (a fragment shader output, GLSL ES 3.00): written like gl_FragColor.
fn is_output(kind: &str) -> bool {
    kind.ends_with("out") && is_io(kind)
}

/// The `in` / `out` kinds with an interpolation qualifier (`flat in`, `layout(location=1)smooth out`),
/// made as the parser meets them.
static QUALIFIED_IO: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

/// A module `in` / `out` kind: one of IO_KINDS, or one with an interpolation qualifier.
pub fn is_io(kind: &str) -> bool {
    IO_KINDS.contains(&kind) || QUALIFIED_IO.lock().unwrap().contains(&kind)
}

pub(super) fn qualified_io(kind: String) -> &'static str {
    let mut all = QUALIFIED_IO.lock().unwrap();
    if let Some(k) = all.iter().find(|k| **k == kind) {
        return k;
    }
    let k: &'static str = Box::leak(kind.into_boxed_str());
    all.push(k);
    k
}

/// The layouts of a uniform block (WebGL 2 has no others), and of its members.
pub(super) const BLOCK_LAYOUTS: &[&str] = &["std140", "row_major", "column_major"];
pub(super) const MATRIX_LAYOUTS: &[&str] = &["row_major", "column_major"];

pub(super) const INTERPOLATION: &[&str] = &["flat", "smooth", "centroid"];

/// A variable the program may write: a module or local variable, or an output (VarDecl kinds).
pub fn is_writable(kind: &str) -> bool {
    kind.is_empty() || is_output(kind)
}
pub(super) const PARAM_QUALS: &[&str] = &["in", "out", "inout"];
pub(super) const DECL_QUALS: &[&str] = &["const", "uniform"];
pub const ASSIGN_OPS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", ">>=", "<<="];
/// Binary operators by precedence (higher binds tighter), all left associative.
const BINARY_LEVELS: &[(&str, u8)] = &[
    ("*", 14),
    ("/", 14),
    ("%", 14),
    ("+", 13),
    ("-", 13),
    ("<<", 12),
    (">>", 12),
    ("<", 11),
    (">", 11),
    ("<=", 11),
    (">=", 11),
    ("==", 10),
    ("!=", 10),
    ("&", 9),
    ("^", 8),
    ("|", 7),
    ("&&", 6),
    ("^^", 5),
    ("||", 4),
];
pub(super) const LOWEST_BINARY: u8 = 4;
pub(super) const HIGHEST_BINARY: u8 = 14;
/// The comma operator: lowest, left associative.
pub const COMMA: u8 = 1;
/// = += ... : right associative.
pub const ASSIGN: u8 = 2;
pub const TERNARY: u8 = 3;
/// Prefix operators (- + ! ~ ++ --).
pub const UNARY: u8 = 15;
/// Primary and postfix expressions (calls, [], ., i++).
pub const PRIMARY: u8 = 16;
/// Every operator / punctuation token, longest first (the tokenizer tries them in this order).
pub(super) const OPS: &[&str] = &[
    "<<=", ">>=", "&&", "||", "^^", "==", "!=", "<=", ">=", "<<", ">>", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "-",
    "+", "*", "/", "%", "&", "|", "^", "~", "!", "<", ">", "=", "(", ")", "[", "]", "{", "}", ",", ";", ":", ".", "?",
];

pub fn binary_level(op: &str) -> Option<u8> {
    BINARY_LEVELS.iter().find(|(o, _)| *o == op).map(|(_, l)| *l)
}

/// The static copy of a known word (operator, qualifier, keyword) for the tree's &'static str fields.
pub fn intern(s: &str) -> &'static str {
    for list in [OPS, ASSIGN_OPS, PRECISIONS, PARAM_QUALS, DECL_QUALS, KEYWORDS, IO_KINDS] {
        if let Some(x) = list.iter().find(|x| **x == s) {
            return x;
        }
    }
    match s {
        "" => "",
        "const in" => "const in",
        "const out" => "const out",
        "const inout" => "const inout",
        _ if is_io(s) => qualified_io(s.to_string()),
        _ => panic!("intern: unknown word {s:?}"),
    }
}

pub(super) fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}
pub fn is_builtin_type(s: &str) -> bool {
    BUILTIN_TYPES.contains(&s)
}
