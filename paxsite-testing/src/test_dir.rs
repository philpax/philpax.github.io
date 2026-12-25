//! A temporary directory for tests, removed when dropped.

use std::{
    path::{Path, PathBuf},
    sync::{
        Once,
        atomic::{AtomicU32, Ordering},
    },
};

pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        static CLEAN_UP: Once = Once::new();
        CLEAN_UP.call_once(remove_leftovers);
        let path = std::env::temp_dir().join(format!(
            "{PREFIX}{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // A leftover from a killed run with the same process id.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// --- Private implementation details ---

/// Before the id of the process, in the name of each directory.
const PREFIX: &str = "paxsite-test-";

/// Removes what tests that have ended left behind. Work that a test has started can go on for a
/// moment once its directory is gone, and make a part of it again.
fn remove_leftovers() {
    let processes = Path::new("/proc");
    if !processes.join("self").exists() {
        // Without it there is no telling which processes are still running.
        return;
    }
    let entries = std::fs::read_dir(std::env::temp_dir())
        .into_iter()
        .flatten();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let rest = name.to_str().and_then(|name| name.strip_prefix(PREFIX));
        let process = rest.and_then(|rest| rest.split('-').next()?.parse::<u32>().ok());
        if process.is_some_and(|process| !processes.join(process.to_string()).exists()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}
