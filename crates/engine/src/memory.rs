//! A file system in memory, for tests.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, ErrorKind, Result},
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use parking_lot::Mutex;

use crate::{Disk, Entries, EntryKind, FileState, Readable, is_temporary};

/// Files in memory. A directory is there for as long as there is a file in it.
#[derive(Default)]
pub struct MemoryDisk {
    root: PathBuf,
    state: Mutex<State>,
}

impl MemoryDisk {
    /// `root` is only given to whoever asks for it.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            state: Mutex::default(),
        }
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.state.lock().files.keys().cloned().collect()
    }

    pub fn files(&self) -> BTreeMap<PathBuf, Arc<[u8]>> {
        let state = self.state.lock();
        let files = state.files.iter();
        files
            .map(|(path, file)| (path.clone(), Arc::clone(&file.contents)))
            .collect()
    }

    /// Writes a file, one second later than the last. The first is from June 2025. Gives
    /// everything that is new or different: the file, and the directories that are there because
    /// of it.
    pub fn write(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Vec<PathBuf> {
        let path = path.as_ref();
        let mut state = self.state.lock();
        let above = path.ancestors().skip(1);
        let new = above.take_while(|directory| !state.has(directory));
        let changed = [path].into_iter().chain(new);
        let changed = changed.map(Path::to_path_buf).collect();
        state.clock += 1;
        let contents: Arc<[u8]> = Arc::from(contents.as_ref());
        let time = |seconds| DateTime::<Utc>::from_timestamp_secs(seconds).unwrap_or_default();
        let file = File {
            state: FileState {
                size: contents.len() as u64,
                modified: time(1_748_736_000 + state.clock),
                changed: time(state.clock),
                number: 0,
            },
            contents,
        };
        state.files.insert(path.to_path_buf(), file);
        changed
    }

    /// Removes a file, or a directory with everything in it. Gives everything that is gone: also
    /// the directories above it that had nothing else.
    pub fn remove(&self, path: impl AsRef<Path>) -> Vec<PathBuf> {
        let path = path.as_ref();
        let mut state = self.state.lock();
        state.files.retain(|file, _| !file.starts_with(path));
        let gone = path.ancestors().take_while(|above| !state.has(above));
        gone.map(Path::to_path_buf).collect()
    }

    /// Makes a directory impossible to read, or possible again.
    pub fn lock(&self, directory: impl AsRef<Path>, is_locked: bool) {
        let directory = directory.as_ref().to_path_buf();
        let locked = &mut self.state.lock().locked;
        match is_locked {
            true => locked.insert(directory),
            false => locked.remove(&directory),
        };
    }

    pub fn locked(&self) -> BTreeSet<PathBuf> {
        self.state.lock().locked.clone()
    }
}

impl Disk for MemoryDisk {
    fn root(&self) -> &Path {
        &self.root
    }

    fn list(&self, directory: &Path) -> Result<Entries> {
        let state = self.state.lock();
        let mut entries = Entries::new();
        for path in state.files.keys() {
            let mut inside = path.strip_prefix(directory).into_iter().flatten();
            let (Some(name), rest) = (inside.next(), inside.next()) else {
                continue;
            };
            let kind = match rest {
                Some(_) => EntryKind::Directory,
                None => EntryKind::File,
            };
            entries.insert(name.to_string_lossy().into_owned(), kind);
        }
        match state.is_locked(directory) {
            _ if entries.is_empty() => Err(ErrorKind::NotFound.into()),
            true => Err(ErrorKind::PermissionDenied.into()),
            false => {
                entries.retain(|name, _| !is_temporary(name));
                Ok(entries)
            }
        }
    }

    fn state(&self, file: &Path) -> Result<FileState> {
        Ok(self.state.lock().file(file)?.state)
    }

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>> {
        let contents = Arc::clone(&self.state.lock().file(file)?.contents);
        Ok(Box::new(Cursor::new(contents)))
    }
}

// --- Private implementation details ---

#[derive(Default)]
struct State {
    files: BTreeMap<PathBuf, File>,
    /// The directories that can't be read, nor anything in them.
    locked: BTreeSet<PathBuf>,
    /// How many files have been written.
    clock: i64,
}

struct File {
    contents: Arc<[u8]>,
    state: FileState,
}

impl State {
    fn has(&self, path: &Path) -> bool {
        self.files.keys().any(|file| file.starts_with(path))
    }

    fn file(&self, path: &Path) -> Result<&File> {
        let file = self.files.get(path).ok_or(ErrorKind::NotFound)?;
        match self.is_locked(path) {
            true => Err(ErrorKind::PermissionDenied.into()),
            false => Ok(file),
        }
    }

    fn is_locked(&self, path: &Path) -> bool {
        path.ancestors().any(|above| self.locked.contains(above))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_come_and_go_with_their_files() {
        let disk = MemoryDisk::default();
        let paths = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        // The root is new with the first file.
        assert_eq!(disk.write("a/b/c", "1"), paths(&["a/b/c", "a/b", "a", ""]));
        assert_eq!(disk.write("a/d", "2"), paths(&["a/d"]));
        let entries = disk.list(Path::new("a")).unwrap();
        let expected = [("b", EntryKind::Directory), ("d", EntryKind::File)];
        let expected = expected.map(|(name, kind)| (name.to_string(), kind));
        assert_eq!(entries, Entries::from(expected));
        assert_eq!(disk.remove("a/b"), paths(&["a/b"]));
        assert_eq!(disk.remove("a/d"), paths(&["a/d", "a", ""]));
    }
}
