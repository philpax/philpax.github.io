//! What is wrong with the site besides its files.

use std::path::Path;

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
