//! Developer tooling: formatter, local package registry, and LSP subset.

pub mod fmt;
pub mod lsp;
pub mod pkg;

pub use fmt::format_source;
