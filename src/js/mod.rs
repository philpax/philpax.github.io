use std::path::Path;

use anyhow::Context as _;

/// Where the scripts are, from the site root.
pub const DIRECTORY: &str = "assets/scripts";

/// The scripts on every page, in the order they run.
pub const FILES: [&str; 3] = ["website.js", "bluesky.js", "shader.js"];

/// The site's script. `root` is the site's. With `reload`, a page reloads when the
/// development server restarts.
pub fn generate(root: &Path, reload: bool) -> anyhow::Result<String> {
    let mut sources = Vec::new();
    if reload {
        sources.push(include_str!("reload.js").to_string());
    }
    for file in FILES {
        let path = root.join(DIRECTORY).join(file);
        sources.push(
            std::fs::read_to_string(&path).with_context(|| format!("failed to read {path:?}"))?,
        );
    }
    Ok(sources.join("\n"))
}
