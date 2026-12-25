//! Small facts that are remembered between runs, each kind in a JSON file in `.cache/`. Losing
//! one only costs the time to find it out again.

use std::path::Path;

use anyhow::Context as _;
use paxsite_engine::Input;
use serde::{Serialize, de::DeserializeOwned};

use crate::layout::CACHE;

/// An input of the site whose value the next run can start with.
pub trait Remembered: Input<Value: Serialize + DeserializeOwned> {
    /// The name of its file in `.cache/`.
    const FILE: &'static str;
}

/// What was saved, if there is anything that can still be read.
pub fn load<I: Remembered>(root: &Path) -> Option<I::Value> {
    let json = std::fs::read(root.join(CACHE).join(I::FILE)).ok()?;
    serde_json::from_slice(&json).ok()
}

pub fn save<I: Remembered>(root: &Path, value: &I::Value) -> anyhow::Result<()> {
    let directory = root.join(CACHE);
    let path = directory.join(I::FILE);
    // Renamed into place, so that a run that is stopped halfway leaves the old one.
    let temporary = directory.join(format!("{}.{}.tmp", I::FILE, std::process::id()));
    let saved = std::fs::create_dir_all(&directory)
        .and_then(|()| std::fs::write(&temporary, serde_json::to_vec(value)?))
        .and_then(|()| std::fs::rename(&temporary, &path));
    if saved.is_err() {
        // Its name has the process's id, so each run would leave another.
        let _ = std::fs::remove_file(&temporary);
    }
    saved.with_context(|| format!("failed to write {path:?}"))
}

#[cfg(test)]
mod tests {
    use paxsite_testing::TestDir;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct Numbers;

    impl Input for Numbers {
        type Value = Vec<u32>;
    }

    impl Remembered for Numbers {
        const FILE: &'static str = "numbers.json";
    }

    #[test]
    fn what_was_saved_is_loaded_unless_it_is_broken() {
        let directory = TestDir::new("cache");
        let load = || load::<Numbers>(directory.path());
        assert_eq!(load(), None);
        save::<Numbers>(directory.path(), &vec![1, 2]).unwrap();
        assert_eq!(load(), Some(vec![1, 2]));
        let path = directory.path().join(CACHE).join(Numbers::FILE);
        std::fs::write(&path, "[1,").unwrap();
        assert_eq!(load(), None);

        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(path.join("in the way")).unwrap();
        save::<Numbers>(directory.path(), &vec![1, 2]).unwrap_err();
        let left = std::fs::read_dir(path.parent().unwrap()).unwrap();
        assert_eq!(left.count(), 1);
    }
}
