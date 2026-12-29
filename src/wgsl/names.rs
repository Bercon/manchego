//! WGSL's names a declaration can't take or that the renaming must never generate: keywords,
//! reserved words, predeclared types, builtin functions and the enumerants of templates and
//! attributes (`storage`, `read_write`, `rgba8unorm`, `global_invocation_id`, ...).

use crate::wgsl::parse::KEYWORDS;

/// WGSL's reserved words (the spec's list; none of them can be a name).
const RESERVED: &[&str] = &[
    "NULL", "Self", "abstract", "active", "alignas", "alignof", "as", "asm", "asm_fragment", "async", "attribute", "auto", "await",
    "become", "cast", "catch", "class", "co_await", "co_return", "co_yield", "coherent", "column_major", "common", "compile",
    "compile_fragment", "concept", "const_cast", "consteval", "constexpr", "constinit", "crate", "debugger", "decltype", "delete",
    "demote", "demote_to_helper", "do", "dynamic_cast", "enum", "explicit", "export", "extends", "extern", "external", "fallthrough",
    "filter", "final", "finally", "friend", "from", "fxgroup", "get", "goto", "groupshared", "highp", "impl", "implements", "import",
    "inline", "instanceof", "interface", "layout", "lowp", "macro", "macro_rules", "match", "mediump", "meta", "mod", "module", "move",
    "mut", "mutable", "namespace", "new", "nil", "noexcept", "noinline", "nointerpolation", "non_coherent", "noncoherent", "noperspective",
    "null", "nullptr", "of", "operator", "package", "packoffset", "partition", "pass", "patch", "pixelfragment", "precise", "precision",
    "premerge", "priv", "protected", "pub", "public", "readonly", "ref", "regardless", "register", "reinterpret_cast", "require",
    "resource", "restrict", "self", "set", "shared", "sizeof", "smooth", "snorm", "static", "static_assert", "static_cast", "std",
    "subroutine", "super", "target", "template", "this", "thread_local", "throw", "trait", "try", "type", "typedef", "typeid", "typename",
    "typeof", "union", "unless", "unorm", "unsafe", "unsized", "use", "using", "varying", "virtual", "volatile", "wgsl", "where", "with",
    "writeonly", "yield",
];

/// Predeclared types (the templated ones by their name before `<`).
const TYPES: &[&str] = &[
    "bool", "f16", "f32", "i32", "u32", "vec2", "vec3", "vec4", "vec2f", "vec3f", "vec4f", "vec2h", "vec3h", "vec4h", "vec2i", "vec3i",
    "vec4i", "vec2u", "vec3u", "vec4u", "mat2x2", "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4",
    "mat2x2f", "mat2x3f", "mat2x4f", "mat3x2f", "mat3x3f", "mat3x4f", "mat4x2f", "mat4x3f", "mat4x4f", "mat2x2h", "mat2x3h", "mat2x4h",
    "mat3x2h", "mat3x3h", "mat3x4h", "mat4x2h", "mat4x3h", "mat4x4h", "array", "atomic", "ptr", "sampler", "sampler_comparison",
    "binding_array", "buffer", "texel_buffer",
];

/// Builtin functions.
const FUNCTIONS: &[&str] = &[
    "bitcast", "all", "any", "select", "arrayLength", "abs", "acos", "acosh", "asin", "asinh", "atan", "atanh", "atan2", "ceil", "clamp",
    "cos", "cosh", "countLeadingZeros", "countOneBits", "countTrailingZeros", "cross", "degrees", "determinant", "distance", "dot",
    "dot4U8Packed", "dot4I8Packed", "exp", "exp2", "extractBits", "faceForward", "firstLeadingBit", "firstTrailingBit", "floor", "fma",
    "fract", "frexp", "insertBits", "inverseSqrt", "ldexp", "length", "log", "log2", "max", "min", "mix", "modf", "normalize", "pow",
    "quantizeToF16", "radians", "reflect", "refract", "reverseBits", "round", "saturate", "sign", "sin", "sinh", "smoothstep", "sqrt",
    "step", "tan", "tanh", "transpose", "trunc", "dpdx", "dpdxCoarse", "dpdxFine", "dpdy", "dpdyCoarse", "dpdyFine", "fwidth",
    "fwidthCoarse", "fwidthFine", "textureDimensions", "textureGather", "textureGatherCompare", "textureLoad", "textureNumLayers",
    "textureNumLevels", "textureNumSamples", "textureSample", "textureSampleBias", "textureSampleCompare", "textureSampleCompareLevel",
    "textureSampleGrad", "textureSampleLevel", "textureSampleBaseClampToEdge", "textureStore", "atomicLoad", "atomicStore", "atomicAdd",
    "atomicSub", "atomicMax", "atomicMin", "atomicAnd", "atomicOr", "atomicXor", "atomicExchange", "atomicCompareExchangeWeak",
    "pack4x8snorm", "pack4x8unorm", "pack4xI8", "pack4xU8", "pack4xI8Clamp", "pack4xU8Clamp", "pack2x16snorm", "pack2x16unorm",
    "pack2x16float", "unpack4x8snorm", "unpack4x8unorm", "unpack4xI8", "unpack4xU8", "unpack2x16snorm", "unpack2x16unorm",
    "unpack2x16float", "storageBarrier", "textureBarrier", "workgroupBarrier", "workgroupUniformLoad", "bufferView", "bufferArrayView",
    "bufferLength", "atomicStoreMax", "atomicStoreMin", "subgroupAdd", "subgroupAll", "subgroupAnd", "subgroupAny", "subgroupBallot",
    "subgroupBroadcast", "subgroupBroadcastFirst", "subgroupElect", "subgroupExclusiveAdd", "subgroupExclusiveMul", "subgroupInclusiveAdd",
    "subgroupInclusiveMul", "subgroupMax", "subgroupMin", "subgroupMul", "subgroupOr", "subgroupShuffle", "subgroupShuffleDown",
    "subgroupShuffleUp", "subgroupShuffleXor", "subgroupXor", "quadBroadcast", "quadSwapDiagonal", "quadSwapX", "quadSwapY",
];

/// Enumerants: address spaces, access modes, texel formats, builtin values, interpolation,
/// attribute names. Context dependent in WGSL (a name may take them), but the template types and
/// attributes are kept as text, so they are never generated or declared.
const ENUMERANTS: &[&str] = &[
    "function", "private", "workgroup", "uniform", "storage", "handle", "immediate", "read", "write", "read_write", "rgba8unorm",
    "rgba8snorm", "rgba8uint", "rgba8sint", "rgba16uint", "rgba16sint", "rgba16float", "r32uint", "r32sint", "r32float", "rg32uint",
    "rg32sint", "rg32float", "rgba32uint", "rgba32sint", "rgba32float", "bgra8unorm", "r8unorm", "r8snorm", "r8uint", "r8sint", "rg8unorm",
    "rg8snorm", "rg8uint", "rg8sint", "r16uint", "r16sint", "r16float", "rg16uint", "rg16sint", "rg16float", "rgb10a2uint", "rgb10a2unorm",
    "rg11b10ufloat", "vertex_index", "instance_index", "position", "front_facing", "frag_depth", "sample_index", "sample_mask",
    "local_invocation_id", "local_invocation_index", "global_invocation_id", "workgroup_id", "num_workgroups", "clip_distances",
    "subgroup_invocation_id", "subgroup_size", "perspective", "linear", "flat", "center", "centroid", "sample", "first", "either", "align",
    "binding", "builtin", "compute", "fragment", "group", "id", "interpolate", "invariant", "location", "blend_src", "must_use", "size",
    "vertex", "workgroup_size", "off", "info", "warning", "error", "derivative_uniformity", "f16", "clip_distances",
    "dual_source_blending", "subgroups", "r16unorm", "r16snorm", "rg16unorm", "rg16snorm", "rgba16unorm", "rgba16snorm", "primitive_index",
    "subgroup_id", "num_subgroups", "global_invocation_index", "workgroup_index", "subgroup_size_control", "diagnostic",
];

/// A name a WGSL declaration can't take and short_names never generates (including `_` and
/// names starting with `__`).
pub fn is_taken(name: &str) -> bool {
    name == "_"
        || name.starts_with("__")
        || KEYWORDS.contains(&name)
        || RESERVED.contains(&name)
        || TYPES.contains(&name)
        || FUNCTIONS.contains(&name)
        || ENUMERANTS.contains(&name)
        || name.starts_with("texture_")
}

/// The one user name in a template type (`array<Particle,4>` -> Particle, `ptr<function,S>` -> S),
/// as a byte range of the type text; None when every word is predeclared. A template type names at
/// most one user declaration (an error otherwise, see user_word_count).
pub fn user_word(ty: &str) -> Option<(usize, usize)> {
    words(ty).find(|&(a, b)| !is_template_word(&ty[a..b]))
}

/// A name no WGSL declaration may have (predeclared types and functions may be shadowed).
pub fn is_reserved(name: &str) -> bool {
    name == "_" || name.starts_with("__") || KEYWORDS.contains(&name) || RESERVED.contains(&name)
}

/// How many words of a type text are user names.
pub fn user_word_count(ty: &str) -> usize {
    words(ty).filter(|&(a, b)| !is_template_word(&ty[a..b])).count()
}

fn is_template_word(w: &str) -> bool {
    w.as_bytes()[0].is_ascii_digit() || is_taken(w)
}

/// The identifier-like words (and numbers) of a type text, as byte ranges.
fn words(ty: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let b = ty.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() && !(b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        let s = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        Some((s, i))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_user_words() {
        let t = "ptr<storage,array<Particle,4>,read_write>";
        let (a, b) = user_word(t).unwrap();
        assert_eq!(&t[a..b], "Particle");
        assert_eq!(user_word("array<vec4f,64>"), None);
        assert_eq!(user_word_count("array<S,N>"), 2);
        assert!(is_taken("vec3f") && is_taken("read_write") && is_taken("do") && !is_taken("a"));
    }
}
