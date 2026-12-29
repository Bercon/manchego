//! Manchego: a size-optimizing packer for WebGL intros (README.md).
//!
//!   project           the project file: its settings, sources, shader parts, tokens
//!   api               WebGL 1, WebGL 2 or WebGPU: what differs between them
//!   annotations       the annotation groups in the sources: orders, alternatives, and the choice made
//!   glsl              GLSL ES 1.00 / 3.00 parser, printer and the minifying passes (glsl/minify.rs runs them)
//!   wgsl              WGSL (WebGPU) parser and printer into the same tree
//!   page              the page: script templating, JavaScript stripping, WebGL method aliases
//!   js                the script minifier (Oxc), its names, WebGL constants to numbers
//!   js_assigned       the script's variables that always have a value before they are read
//!   js_sites          the script's own sites for the search (statement runs, operands, keys, ...)
//!   webgl_constants   the WebGL constants' values
//!   webgpu_constants  the WebGPU flag constants' values
//!   build             one build: the passes, the search, the packed page and the report
//!   search            names, orders and print choices searched for the smallest compressed page
//!   rng               the search's random numbers
//!   compress          Brotli and the self-extracting .cmd bootstrap
//!   recode            a Brotli stream coded anew: smaller than the encoder makes it
//!   js_live           script variables never live together, which may share a name
//!   spare             bytes put in where they make the stream smaller
//!   ending            the page's end as a word of Brotli's dictionary
//!   markup            tags, attributes and styles written the way that makes the stream smallest
//!   ppmd              PPMd, the coder of the ZIP .cmd
//!   zip               the .cmd that is a ZIP file too
//!   heat              what each byte of the page costs in the packed stream
//!   report            `<name>_report.html`: the packed page pretty printed, with original names and layers
//!   plot              data/search.svg
//!   log               the build log (data/build.log)
//!   export            the built page recorded: PNG frames, video, audio

#![cfg_attr(coverage_nightly, feature(coverage_attribute))]
#![allow(clippy::field_reassign_with_default, clippy::type_complexity)]

/// The program's allocator (main.rs): with the system's, builds at once wait for each other's memory.
#[cfg(all(test, feature = "mimalloc"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod annotations;
pub mod api;
pub mod build;
pub mod compress;
mod ending;
pub mod export;
pub mod glsl;
pub mod heat;
pub mod js;
pub mod js_assigned;
mod js_live;
pub mod js_sites;
mod js_values;
pub mod log;
mod markup;
pub mod page;
pub mod plot;
pub mod ppmd;
pub mod project;
pub mod recode;
pub mod report;
pub mod rng;
pub mod search;
pub mod spare;
pub mod webgl_constants;
pub mod webgpu_constants;
pub mod wgsl;
pub mod zip;
