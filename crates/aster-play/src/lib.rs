//! Embedded browser Playground and compiler-explorer plumbing.

pub mod assets;
pub mod pipeline;
pub mod server;

pub use pipeline::{
    compile, compiled_module, render_types, run_interpreted, CompileReport, DiagnosticView,
    PassView, RunView,
};
pub use server::{start, RunningServer};
