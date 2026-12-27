//! The file system, as queries reach it.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Error, ErrorKind, Read as _, Result, Seek},
    path::{Component, Path, PathBuf},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Where files are. Paths are given from the root.
pub trait Disk: Send + Sync + 'static {
    /// Where it is, for whatever has to be told of the files in another way than these.
    fn root(&self) -> &Path;

    /// What is in a directory. Files that an editor leaves there while it saves are left out.
    fn list(&self, directory: &Path) -> Result<Entries>;

    fn state(&self, file: &Path) -> Result<FileState>;

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>>;

    fn read(&self, file: &Path) -> Result<Vec<u8>> {
        let mut contents = Vec::new();
        self.open(file)?.read_to_end(&mut contents)?;
        Ok(contents)
    }
}

pub type Entries = BTreeMap<String, EntryKind>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
}

pub trait Readable: BufRead + Seek + Send {}
impl<T: BufRead + Seek + Send> Readable for T {}

/// What the file system says of a file, without opening it. Tells one state of the file from
/// another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub modified: DateTime<Utc>,
    /// When anything about the file last changed. One file can be given the size and the time of
    /// another, but not this. The start of 1970 where the system doesn't have it.
    pub changed: DateTime<Utc>,
    /// Its number on the disk. Zero where the system doesn't have it.
    pub number: u64,
}

pub struct LocalDisk {
    pub root: PathBuf,
}

impl Disk for LocalDisk {
    fn root(&self) -> &Path {
        &self.root
    }

    fn list(&self, directory: &Path) -> Result<Entries> {
        let mut entries = Entries::new();
        for entry in std::fs::read_dir(self.root.join(directory))? {
            let entry = entry?;
            let invalid = |what: &str| {
                let name = entry.file_name();
                Error::new(ErrorKind::InvalidData, format!("{name:?} in it is {what}"))
            };
            let name = entry.file_name().into_string();
            let name = name.map_err(|_| invalid("not named in UTF-8"))?;
            if is_temporary(&name) {
                continue;
            }
            let kind = entry.file_type()?;
            let kind = match () {
                () if kind.is_file() => EntryKind::File,
                () if kind.is_dir() => EntryKind::Directory,
                () => return Err(invalid("neither a file nor a directory")),
            };
            entries.insert(name, kind);
        }
        Ok(entries)
    }

    fn state(&self, file: &Path) -> Result<FileState> {
        let metadata = std::fs::metadata(self.root.join(file))?;
        if !metadata.is_file() {
            // Reading a pipe, for one, could take for ever.
            return Err(Error::other("it is not a file"));
        }
        #[cfg(unix)]
        let (changed, number) = {
            use std::os::unix::fs::MetadataExt as _;
            let changed = DateTime::from_timestamp(metadata.ctime(), metadata.ctime_nsec() as u32);
            (changed.unwrap_or_default(), metadata.ino())
        };
        #[cfg(not(unix))]
        let (changed, number) = (DateTime::UNIX_EPOCH, 0);
        Ok(FileState {
            size: metadata.len(),
            modified: metadata.modified()?.into(),
            changed,
            number,
        })
    }

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>> {
        Ok(Box::new(BufReader::new(File::open(self.root.join(file))?)))
    }
}

/// `path` with its `.` and `..` resolved. It goes no higher than where it starts.
pub fn normalize(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::ParentDir => _ = components.pop(),
            Component::CurDir => {}
            component => components.push(component),
        }
    }
    components.iter().collect()
}

/// Whether a file is named like an editor's own beside one that is being edited, or like what an
/// interrupted write leaves.
pub fn is_temporary(name: &str) -> bool {
    name.ends_with('~')
        || name.starts_with(".#")
        || (name.starts_with('#') && name.ends_with('#'))
        || name == "4913"
        || [".swp", ".swo", ".swx", ".tmp"]
            .iter()
            .any(|extension| name.ends_with(extension))
}

#[cfg(all(test, unix))]
mod tests {
    use std::{os::unix::fs::symlink, time::Duration, time::SystemTime};

    use paxsite_testing::TestDir;

    use super::*;

    #[test]
    fn a_file_put_in_place_of_another_is_told_apart() {
        let directory = TestDir::new("replaced");
        let root = directory.path();
        let disk = LocalDisk { root: root.into() };
        // From before 1970, which has to be saved like any other time.
        let time = SystemTime::UNIX_EPOCH - Duration::from_millis(1500);
        let write = |name: &str, text: &str| {
            std::fs::write(root.join(name), text).unwrap();
            let file = File::options().write(true).open(root.join(name)).unwrap();
            file.set_modified(time).unwrap();
        };
        write("file", "one");
        let before = disk.state(Path::new("file")).unwrap();
        assert_eq!(disk.state(Path::new("file")).unwrap(), before);
        let saved = serde_json::to_string(&before).unwrap();
        assert_eq!(serde_json::from_str::<FileState>(&saved).unwrap(), before);

        write("other", "two");
        std::fs::rename(root.join("other"), root.join("file")).unwrap();
        let after = disk.state(Path::new("file")).unwrap();
        assert_eq!((after.size, after.modified), (before.size, before.modified));
        assert_ne!(after.number, before.number);
        // Written in place, it keeps its number.
        std::thread::sleep(Duration::from_millis(20));
        write("file", "six");
        let last = disk.state(Path::new("file")).unwrap();
        assert_eq!((last.modified, last.number), (after.modified, after.number));
        assert_ne!(last.changed, after.changed);
    }

    #[test]
    fn a_directory_lists_files_and_directories_and_refuses_the_rest() {
        let directory = TestDir::new("entries");
        let root = directory.path();
        let disk = LocalDisk { root: root.into() };
        for file in ["a.md", ".a.md.swp", "a.md~", "#a.md#", "4913"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        std::fs::create_dir(root.join("b")).unwrap();
        let entries = [("a.md", EntryKind::File), ("b", EntryKind::Directory)];
        let entries = entries.map(|(name, kind)| (name.to_string(), kind));
        assert_eq!(disk.list(Path::new("")).unwrap(), Entries::from(entries));
        assert_eq!(disk.list(Path::new("b")).unwrap(), Entries::new());
        let missing = disk.list(Path::new("c")).unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);

        // Following it could lead in a circle.
        symlink("b", root.join("link")).unwrap();
        let error = disk.list(Path::new("")).unwrap_err().to_string();
        assert_eq!(error, "\"link\" in it is neither a file nor a directory");
    }

    #[test]
    fn paths_are_normalized() {
        for (path, expected) in [
            ("a/b/../c/d.md", "a/c/d.md"),
            ("a/./b/c.md", "a/b/c.md"),
            ("a/b/c/../../d.md", "a/d.md"),
            ("a/../../b.md", "b.md"),
        ] {
            assert_eq!(normalize(Path::new(path)), Path::new(expected));
        }
    }
}
