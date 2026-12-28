use std::{path::Path, process::Command};

use anyhow::Context;

/// Runs `music-export`. It stays a program of its own, so that the pre-push hook doesn't have to
/// compile what it depends on.
pub(crate) fn update_library(root: &Path) -> anyhow::Result<()> {
    let status = Command::new("cargo")
        .args(["run", "-p", "music-export"])
        .current_dir(root)
        .status()
        .context("failed to start cargo")?;
    anyhow::ensure!(status.success(), "music-export failed: {status}");
    Ok(())
}
