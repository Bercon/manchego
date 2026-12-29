//! GLSL: the parser and printer, the shared tree and the shader passes (both languages).

#[cfg(test)]
mod assign_tests;
pub mod ast;
pub mod dce;
pub mod dec;
pub mod effects;
#[cfg(test)]
mod es300_tests;
pub mod fold;
pub mod inline;
pub mod minify;
pub mod parse;
#[cfg(test)]
mod parse_tests;
#[cfg(test)]
mod pass_tests;
#[cfg(test)]
mod pixel_tests;
pub mod print;
pub mod program;
pub mod resolve;
pub mod reuse;
pub mod simplify;
pub mod tree;
pub mod types;
