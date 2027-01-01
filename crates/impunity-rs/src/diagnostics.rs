use std::fmt;
use std::path::PathBuf;

/// Severity for analyzer diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The units are wrong, or the file cannot be analyzed.
    Error,
    /// The units are different but the decorator `@impunity` converts them.
    Warning,
    /// A unit is expected but the unit of the value is unknown: the annotation
    /// is trusted. These are always counted, and are failures in strict mode.
    Unchecked,
}

/// Source diagnostic emitted by the checker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub path: PathBuf,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column, in characters.
    pub column: usize,
    pub severity: Severity,
    pub message: String,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Unchecked => "unchecked",
        }
    }

    /// Escape sequence for terminals: red, yellow or cyan.
    fn color(self) -> &'static str {
        match self {
            Severity::Error => "\x1b[1;31m",
            Severity::Warning => "\x1b[1;33m",
            Severity::Unchecked => "\x1b[1;36m",
        }
    }

    /// Color a text for a terminal.
    pub fn paint(self, text: &str) -> String {
        format!("{}{text}\x1b[0m", self.color())
    }
}

impl Diagnostic {
    /// Same as `to_string`, with colors for a terminal.
    pub fn colored(&self) -> String {
        self.format(&self.severity.paint(self.severity.name()))
    }

    fn format(&self, severity: &str) -> String {
        format!(
            "{}:{}:{}: {severity}: {}",
            self.path.display(),
            self.line,
            self.column,
            self.message
        )
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format(self.severity.name()))
    }
}
