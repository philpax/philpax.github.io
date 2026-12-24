//! Where things are in the site's directory. What scans the sources, watches them or keeps a build
//! from deleting them goes by [`ROOTS`], so a new one is only added here. What is deeper in them is
//! named by whatever reads it.

use std::collections::BTreeSet;

use paxsite_content::CONTENT_DIR;

/// The directories that the site is made from. Everything in them is a source, and nothing else
/// is.
pub const ROOTS: &[&str] = &[CONTENT_DIR, STATIC, BAKED, STYLES, SCRIPTS, SOURCES];

/// Files that are published as they are.
pub const STATIC: &str = "static";
/// What was made by hand from something that a build can't reach.
pub const BAKED: &str = "assets/baked";
pub const STYLES: &str = "assets/styles";
pub const SCRIPTS: &str = "assets/scripts";
/// What a build makes other files from.
pub const SOURCES: &str = "assets/source";

/// Where slow results and remembered facts are kept.
pub const CACHE: &str = ".cache";

/// Where the site is built unless told otherwise.
pub const OUTPUT: &str = "public";

/// The directories directly in the site's that have [`ROOTS`] in them, or are one.
pub fn source_directories() -> BTreeSet<&'static str> {
    let outermost = |root: &&'static str| root.split('/').next().unwrap_or(root);
    ROOTS.iter().map(outermost).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_share_the_directories_they_are_in() {
        let directories = BTreeSet::from(["assets", "content", "static"]);
        assert_eq!(source_directories(), directories);
    }
}
