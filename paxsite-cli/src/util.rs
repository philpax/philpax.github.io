//! Small filesystem and editor helpers shared across the CLI.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Context;
use paxsite_content::{CONTENT_DIR, FrontMatter};

/// Opens a file in `$EDITOR` or `$VISUAL`, or `vi` if neither is set, and waits for that to end.
pub(crate) fn open_in_editor(path: &Path) -> anyhow::Result<()> {
    let editor = std::env::var("EDITOR")
        .or_else(|_| std::env::var("VISUAL"))
        .unwrap_or_else(|_| "vi".to_string());
    open_with(&editor, path)
}

/// Creates a file and the directories it is in. Fails if there is one already.
pub(crate) fn create_file(path: &Path, text: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!path.exists(), "File already exists: {}", path.display());
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)
            .with_context(|| format!("failed to create {directory:?}"))?;
    }
    std::fs::write(path, text).with_context(|| format!("failed to write {path:?}"))?;
    println!("Created {}", path.display());
    Ok(())
}

/// Changes the frontmatter of the document at `path`, and nothing else in it.
pub(crate) fn edit_frontmatter(
    path: &Path,
    edit: impl FnOnce(&mut FrontMatter) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(path).with_context(|| format!("failed to read {path:?}"))?;
    let mut frontmatter = FrontMatter::parse(&text).with_context(|| format!("in {path:?}"))?;
    edit(&mut frontmatter)?;
    std::fs::write(path, frontmatter.to_string())
        .with_context(|| format!("failed to write {path:?}"))
}

/// Walks up from the current directory to the project root — the directory with
/// both a content dir and a `Cargo.toml`.
pub(crate) fn find_project_root() -> anyhow::Result<PathBuf> {
    let mut dir = std::env::current_dir()?;
    loop {
        if dir.join(CONTENT_DIR).is_dir() && dir.join("Cargo.toml").exists() {
            return Ok(dir);
        }
        if !dir.pop() {
            anyhow::bail!(
                "Could not find project root (looking for a directory with both a content dir and Cargo.toml)"
            );
        }
    }
}

// --- Private implementation details ---

fn open_with(editor: &str, path: &Path) -> anyhow::Result<()> {
    println!("Opening in {editor}...");
    let status = Command::new(editor).arg(path).status();
    status.with_context(|| format!("failed to start the editor {editor:?}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_that_is_not_there_is_an_error() {
        let error = open_with("/nowhere/editor", Path::new("a.md")).unwrap_err();
        assert!(error.to_string().contains("/nowhere/editor"), "{error}");
    }
}
