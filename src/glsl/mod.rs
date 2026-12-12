//! GLSL: the parser and printer, the shared tree and the shader passes (both languages).

pub mod ast;
#[cfg(test)]
mod assign_tests;
#[cfg(test)]
mod es300_tests;
#[cfg(test)]
mod pass_tests;
#[cfg(test)]
mod parse_tests;
pub mod dce;
pub mod dec;
pub mod effects;
pub mod fold;
pub mod inline;
pub mod minify;
pub mod parse;
pub mod print;
pub mod program;
pub mod resolve;
pub mod reuse;
pub mod simplify;
pub mod tree;
pub mod types;
