//! Static checker of physical units in annotated Python code.
//!
//! The crate is split into:
//! - [`units`]: Pint-like unit registry and conversion core.
//! - [`diagnostics`]: diagnostics shared by the CLI and future integrations.
//! - [`checker`]: Python source checker built on `rustpython-parser`.

pub mod checker;
pub mod diagnostics;
pub mod units;

pub use checker::{CheckOptions, CheckResult, check_paths, check_source};
pub use diagnostics::{Diagnostic, Severity};
pub use units::*;
