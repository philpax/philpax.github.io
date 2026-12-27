//! Where things are in the site's directory. Whatever scans the sources, watches them or keeps a
//! build from deleting them uses [`ROOTS`], so a new source directory only has to be added there.
//! Paths inside the roots are named by the code that reads them.

use std::collections::BTreeSet;

use paxsite_content::CONTENT_DIR;

/// The directories that the site is made from. Everything in them is a source, and nothing else
/// is.
pub const ROOTS: &[&str] = &[CONTENT_DIR, STATIC, BAKED, STYLES, SCRIPTS, SOURCES];

/// Files that are published as they are.
pub const STATIC: &str = "static";
pub const STYLES: &str = "assets/styles";
/// Has a stylesheet for each section, by its name.
pub const SECTION_STYLES: &str = "assets/styles/sections";
pub const SCRIPTS: &str = "assets/scripts";

pub const CACHE: &str = ".cache";

/// The default output directory.
pub const OUTPUT: &str = "public";

/// The directories at the top of the site that are [`ROOTS`] or hold some.
pub fn source_directories() -> BTreeSet<&'static str> {
    let outermost = |root: &&'static str| root.split('/').next().unwrap_or(root);
    ROOTS.iter().map(outermost).collect()
}

// --- Private implementation details ---

/// Exported by hand from data that a build can't reach.
const BAKED: &str = "assets/baked";
/// Originals that a build makes other files from.
const SOURCES: &str = "assets/source";
