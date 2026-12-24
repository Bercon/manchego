//! Manchego: a size-optimizing packer for WebGL intros (README.md).
//!
//!   project   the project file: sources, shader parts, tokens, output
//!   api       WebGL 1 or 2: what differs between them
//!   glsl      GLSL ES 1.00 / 3.00 parser, printer and the minifying passes (glsl/minify.rs runs them)
//!   wgsl      WGSL (WebGPU) parser and printer into the same tree
//!   search    names, orders and print choices searched for the smallest compressed page
//!   page      the page: script templating, JavaScript stripping, WebGL method aliases
//!   js        the script minifier (Oxc), WebGL constants to numbers
//!   js_sites  the script's own sites for the search (statement runs, operands, keys, ...)
//!   log       the build log (data/build.log)
//!   compress  Brotli and the self-extracting .cmd bootstrap
//!   plot      data/search.svg
//!   report    <name>_report.html: the packed page pretty printed, with original names and layers

#![allow(clippy::field_reassign_with_default, clippy::type_complexity)]

/// The program's allocator (main.rs): with the system's, builds at once wait for each other's memory.
#[cfg(all(test, feature = "mimalloc"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod api;
pub mod build;
pub mod compress;
pub mod export;
pub mod glsl;
pub mod heat;
pub mod plot;
pub mod ppmd;
pub mod project;
pub mod recode;
pub mod page;
pub mod report;
pub mod rng;
pub mod search;
pub mod spare;
pub mod js;
pub mod js_sites;
pub mod log;
pub mod annotations;
pub mod webgl_constants;
pub mod webgpu_constants;
pub mod wgsl;
pub mod zip;
