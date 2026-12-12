//! The WGSL side of the packer (WebGPU): parser and printer into the GLSL side's tree
//! (glsl::ast, Lang::Wgsl), so the passes and the size search serve both languages.

pub mod names;
pub mod parse;
pub mod print;
#[cfg(test)]
mod tests;
