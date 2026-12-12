//! The graphics API an intro uses (manchego.yaml "api"). WebGL 1 and WebGL 2 share everything:
//! GLSL ES 3.00 is GLSL ES 1.00 with more builtins, `in` / `out` variables and a `#version`
//! line, so the same parser, passes, search and page serve both. What differs is here: the
//! context's names (for the alias loop) and the line every shader starts with.
//!
//! WebGPU's shaders are WGSL, another language (`lang`): src/wgsl/ parses and prints it into the
//! same tree, and the passes and the search take the language from the module (ast::Lang). For
//! the page it has no version line and no alias loop (the project turns the aliases off): its
//! orders are empty.

use crate::glsl::parse::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Api {
    /// WebGL 1, GLSL ES 1.00
    #[default]
    WebGl1,
    /// WebGL 2, GLSL ES 3.00
    WebGl2,
    /// WebGPU, WGSL: no version line and no method aliases
    WebGpu,
}

impl Api {
    pub const NAMES: &[&str] = &["webgl1", "webgl2", "webgpu"];

    pub fn parse(s: &str) -> Result<Api> {
        Ok(match s {
            "webgl1" => Api::WebGl1,
            "webgl2" => Api::WebGl2,
            "webgpu" => Api::WebGpu,
            x => return Err(format!("api '{x}': one of {}", Api::NAMES.join(", "))),
        })
    }

    /// The shading language: GLSL for WebGL, WGSL for WebGPU.
    pub fn lang(self) -> crate::glsl::ast::Lang {
        match self {
            Api::WebGpu => crate::glsl::ast::Lang::Wgsl,
            _ => crate::glsl::ast::Lang::Glsl,
        }
    }

    pub fn name(self) -> &'static str {
        Api::NAMES[self as usize]
    }

    /// What the GLSL code starts with: GLSL ES 3.00 needs `#version 300 es` on the first line.
    pub fn version_line(self) -> &'static str {
        match self {
            Api::WebGl1 | Api::WebGpu => "",
            Api::WebGl2 => "#version 300 es\n",
        }
    }

    /// Chrome's for-in order of the context's names (every name it has in any browser).
    pub fn chrome_order(self) -> &'static [&'static str] {
        match self {
            Api::WebGl1 => crate::page::WEBGL1,
            Api::WebGl2 => crate::page::WEBGL2,
            Api::WebGpu => &[],
        }
    }

    pub fn firefox_order(self) -> &'static [&'static str] {
        match self {
            Api::WebGl1 => crate::page::FIREFOX,
            Api::WebGl2 => crate::page::FIREFOX2,
            Api::WebGpu => &[],
        }
    }

    pub fn safari_order(self) -> &'static [&'static str] {
        match self {
            Api::WebGl1 => crate::page::SAFARI,
            Api::WebGl2 => crate::page::SAFARI2,
            Api::WebGpu => &[],
        }
    }
}
