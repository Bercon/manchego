//! The WebGPU flag constants (GPUBufferUsage, GPUTextureUsage, GPUShaderStage, GPUMapMode,
//! GPUColorWrite; the WebGPU spec), for replacing `GPUBufferUsage.STORAGE` in the script with its
//! value.

pub const WEBGPU_CONSTANTS: &[(&str, &[(&str, i64)])] = &[
    (
        "GPUBufferUsage",
        &[
            ("MAP_READ", 1),
            ("MAP_WRITE", 2),
            ("COPY_SRC", 4),
            ("COPY_DST", 8),
            ("INDEX", 16),
            ("VERTEX", 32),
            ("UNIFORM", 64),
            ("STORAGE", 128),
            ("INDIRECT", 256),
            ("QUERY_RESOLVE", 512),
        ],
    ),
    ("GPUTextureUsage", &[("COPY_SRC", 1), ("COPY_DST", 2), ("TEXTURE_BINDING", 4), ("STORAGE_BINDING", 8), ("RENDER_ATTACHMENT", 16)]),
    ("GPUShaderStage", &[("VERTEX", 1), ("FRAGMENT", 2), ("COMPUTE", 4)]),
    ("GPUMapMode", &[("READ", 1), ("WRITE", 2)]),
    ("GPUColorWrite", &[("RED", 1), ("GREEN", 2), ("BLUE", 4), ("ALPHA", 8), ("ALL", 15)]),
];

/// The flags object's table, if `object` is one of them.
pub fn flags(object: &str) -> Option<&'static [(&'static str, i64)]> {
    WEBGPU_CONSTANTS.iter().find(|(o, _)| *o == object).map(|(_, t)| *t)
}
