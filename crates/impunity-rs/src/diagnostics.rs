use std::path::PathBuf;

/// Severity for analyzer diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Warning,
    Error,
    Unsupported,
}

impl Severity {
    pub fn is_failure(self) -> bool {
        matches!(self, Severity::Error | Severity::Unsupported)
    }
}

/// Source diagnostic emitted by the checker.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub path: PathBuf,
    pub line: usize,
    pub severity: Severity,
    pub message: String,
}

impl Diagnostic {
    pub fn new(
        path: impl Into<PathBuf>,
        line: usize,
        severity: Severity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            line,
            severity,
            message: message.into(),
        }
    }
}
