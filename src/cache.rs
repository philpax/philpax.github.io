//! Small facts that are remembered between runs, each kind in a JSON file in `.cache/`. Losing
//! one only costs the time to find it out again.

use std::path::Path;

use anyhow::Context as _;
use serde::{Serialize, de::DeserializeOwned};

use crate::site::CACHE_DIRECTORY;

/// See [`crate::site::HashIndex`].
pub const HASHES: &str = "hashes.json";
/// See [`crate::site::FontCut`]. Only the server saves it: a build cuts fonts to what it finds.
pub const FONTS: &str = "fonts.json";

/// What was saved as `name`, if there is anything that can still be read.
pub fn load<T: DeserializeOwned>(root: &Path, name: &str) -> Option<T> {
    let json = std::fs::read(root.join(CACHE_DIRECTORY).join(name)).ok()?;
    serde_json::from_slice(&json).ok()
}

pub fn save(root: &Path, name: &str, value: &impl Serialize) -> anyhow::Result<()> {
    let directory = root.join(CACHE_DIRECTORY);
    let path = directory.join(name);
    // Renamed into place, so that a run that is stopped halfway leaves the old one.
    let temporary = directory.join(format!("{name}.{}.tmp", std::process::id()));
    let saved = std::fs::create_dir_all(&directory)
        .and_then(|()| std::fs::write(&temporary, serde_json::to_vec(value)?))
        .and_then(|()| std::fs::rename(&temporary, &path));
    if saved.is_err() {
        // Each run would leave another.
        let _ = std::fs::remove_file(&temporary);
    }
    saved.with_context(|| format!("failed to write {path:?}"))
}

#[cfg(test)]
mod tests {
    use paxsite_testing::TestDir;

    use super::*;

    #[test]
    fn what_was_saved_is_loaded_unless_it_is_broken() {
        let directory = TestDir::new("cache");
        let load = || load::<Vec<u32>>(directory.path(), "numbers.json");
        assert_eq!(load(), None);
        save(directory.path(), "numbers.json", &[1, 2]).unwrap();
        assert_eq!(load(), Some(vec![1, 2]));
        let path = directory.path().join(CACHE_DIRECTORY).join("numbers.json");
        std::fs::write(&path, "[1,").unwrap();
        assert_eq!(load(), None);

        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(path.join("in the way")).unwrap();
        save(directory.path(), "numbers.json", &[1, 2]).unwrap_err();
        let left = std::fs::read_dir(path.parent().unwrap()).unwrap();
        assert_eq!(left.count(), 1);
    }
}
