//! Problems found while a page is rendered, and how to print them.

use std::{cell::RefCell, path::Path};

pub use paxsite_engine::{Diagnostic, Severity};

/// `output` is from the root of the output.
pub fn failed_to_make(output: &Path, error: &anyhow::Error) -> Diagnostic {
    Diagnostic::general(format!("failed to make {}: {error:#}", output.display()))
}

/// Prints a warning about something that the site can do without.
pub fn warn(message: impl ToString) {
    let warning = Diagnostic {
        severity: Severity::Warning,
        ..Diagnostic::general(message)
    };
    eprintln!("{warning}");
}

/// The problems found during one render. Views add to it through a shared reference.
#[derive(Debug, Default)]
pub struct Diagnostics(RefCell<Vec<Diagnostic>>);

impl Diagnostics {
    pub fn error(&self, source: &Path, message: impl Into<String>) {
        self.push(Severity::Error, source, message.into());
    }

    pub fn warn(&self, source: &Path, message: impl Into<String>) {
        self.push(Severity::Warning, source, message.into());
    }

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
