//! Joins the stylesheets and the scripts of the site into one of each.

use std::{collections::BTreeMap, path::PathBuf};

pub mod scripts;
pub mod styles;

/// The files that a bundle is made of. Some can be generated.
pub struct Sources {
    /// Where they are, from the root of the site. Errors name the files by this.
    pub directory: PathBuf,
    /// Their texts, by their paths in the directory.
    pub files: BTreeMap<String, String>,
}
