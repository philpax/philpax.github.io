//! What queries report about the files they read (see [`Cx::report`](crate::Cx::report)).

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// Keeps the result from being used.
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Diagnostic {
    pub severity: Severity,
    /// The file to fix, from the root of the disk.
    pub source: Option<PathBuf>,
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.severity {
            Severity::Error => "error: ",
            Severity::Warning => "warning: ",
        })?;
        if let Some(source) = &self.source {
            write!(f, "{}: ", source.display())?;
        }
        f.write_str(&self.message)
    }
}

impl Diagnostic {
    pub fn error(source: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            source: Some(source.into()),
            message: message.into(),
        }
    }

    /// An error that isn't in any one file.
    pub fn general(message: impl ToString) -> Self {
        Self {
            severity: Severity::Error,
            source: None,
            message: message.to_string(),
        }
    }

    pub fn warning(source: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(source, message)
        }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}
