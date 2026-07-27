//! Rust core and executable support for impunity.
//!
//! The crate is split into:
//! - [`units`]: Pint-like unit registry and conversion core.
//! - [`diagnostics`]: diagnostics shared by the CLI and future integrations.
//! - [`checker`]: Python source checker built on `rustpython-parser`.

pub mod checker;
pub mod diagnostics;
pub mod units;

pub use checker::{CheckOptions, CheckResult, check_path, check_python_file};
pub use diagnostics::{Diagnostic, Severity};
pub use units::*;
