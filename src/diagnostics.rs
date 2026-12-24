//! Problems found in the content, collected so that all of them can be reported at once.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// The page it was found on can't be published.
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Diagnostic {
    pub severity: Severity,
    /// The file to fix, from the site root.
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

    /// An error that no one file is to blame for.
    pub fn general(message: impl ToString) -> Self {
        Self {
            severity: Severity::Error,
            source: None,
            message: message.to_string(),
        }
    }

    /// The error of an output that is made by slow work.
    pub fn failed_to_make(output: &Path, error: &anyhow::Error) -> Self {
        Self::general(format!("failed to make {}: {error:#}", output.display()))
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

/// Prints what went wrong with something that the site is fine without.
pub fn warn(message: impl ToString) {
    let warning = Diagnostic {
        severity: Severity::Warning,
        ..Diagnostic::general(message)
    };
    eprintln!("{warning}");
}

/// What one render has found so far. Views add to it through a shared reference, as they
/// do with the render's bump allocator.
#[derive(Debug, Default)]
pub struct Diagnostics(RefCell<Vec<Diagnostic>>);

impl Diagnostics {
    pub fn error(&self, source: &Path, message: impl Into<String>) {
        self.push(Severity::Error, source, message.into());
    }

    pub fn warn(&self, source: &Path, message: impl Into<String>) {
        self.push(Severity::Warning, source, message.into());
    }

    /// Everything found so far, leaving none.
    pub fn take(&self) -> Vec<Diagnostic> {
        self.0.take()
    }

    /// A problem met twice, as when a title is drawn in two places, is kept once.
    fn push(&self, severity: Severity, source: &Path, message: String) {
        let diagnostic = Diagnostic {
            severity,
            source: Some(source.to_path_buf()),
            message,
        };
        let mut all = self.0.borrow_mut();
        if !all.contains(&diagnostic) {
            all.push(diagnostic);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_are_kept_once_and_name_their_file() {
        let diagnostics = Diagnostics::default();
        for _ in 0..2 {
            diagnostics.warn(Path::new("content/a.md"), "odd");
        }
        diagnostics.warn(Path::new("content/b.md"), "odd");
        let lines: Vec<_> = diagnostics
            .take()
            .iter()
            .map(Diagnostic::to_string)
            .collect();
        assert_eq!(
            lines,
            ["warning: content/a.md: odd", "warning: content/b.md: odd"]
        );
    }
}
