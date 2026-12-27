//! Reading files. Whatever a query needs of one, it should ask for here, so that each file is read
//! once and a query only runs again if what it asked for is different.

use std::{io::Read as _, path::PathBuf};

use chrono::{DateTime, Utc};
use sha2::{Digest as _, Sha256};

use crate::{Cx, Entries, Source, disk::Readable, hex, query};

/// Why a file or a directory can't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError {
    /// Whether there is nothing at the path.
    pub is_missing: bool,
    message: String,
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// The text of a file, or why it can't be read.
#[query]
pub async fn text(cx: &Cx, path: PathBuf) -> Result<String, FileError> {
    let mut contents = Vec::new();
    let read = cx
        .open(&path)
        .and_then(|mut file| file.read_to_end(&mut contents));
    read.map_err(|error| FileError::of(&error, "file"))?;
    String::from_utf8(contents).map_err(|_| FileError {
        is_missing: false,
        message: "the file is not UTF-8 text".to_string(),
    })
}

/// The names in a directory, or why it can't be read.
#[query]
pub async fn folder(cx: &Cx, path: PathBuf) -> Result<Entries, FileError> {
    let entries = cx.list(&path);
    entries.map_err(|error| FileError::of(&error, "directory"))
}

/// Whether there is something that can be read as a file.
#[query]
pub async fn exists(cx: &Cx, path: PathBuf) -> bool {
    cx.state(&path).is_ok()
}

/// When a file was last modified.
#[query]
pub async fn modified(cx: &Cx, path: PathBuf) -> Option<DateTime<Utc>> {
    Some(cx.state(&path).ok()?.modified)
}

/// The SHA-256 of a file, or why it can't be read.
#[query]
pub async fn file_hash(cx: &Cx, path: PathBuf) -> Result<String, FileError> {
    let failed = |error| FileError::of(&error, "file");
    let state = cx.state(&path).map_err(failed)?;
    if let Some(hash) = cx.known_hashes().get(&path, state) {
        return Ok(hash);
    }
    let file = cx.open(&path).map_err(failed)?;
    // Media can be large.
    let hash = cx.blocking(move || hash(file)).await.map_err(failed)?;
    // Not if the file has changed since, or the hash would be kept for its old state.
    if cx.state(&path).is_ok_and(|now| now == state) {
        cx.known_hashes().insert(path, state, hash.clone());
    }
    Ok(hash)
}

/// Files for a [`Make`](crate::Make) to read. One that isn't there is only an error once it is
/// read.
pub async fn sources(cx: &Cx, paths: impl IntoIterator<Item = PathBuf>) -> Vec<Source> {
    let paths: Vec<_> = paths.into_iter().collect();
    let hashes = cx.all(paths.iter().map(file_hash)).await;
    let sources = paths.into_iter().zip(hashes);
    let sources = sources.map(|(path, hash)| Source {
        path,
        hash: hash.as_ref().clone().unwrap_or_default(),
    });
    sources.collect()
}

// --- Private implementation details ---

impl FileError {
    fn of(error: &std::io::Error, what: &str) -> Self {
        // `NotADirectory` is for a path that goes through a file.
        let is_missing = matches!(
            error.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        );
        Self {
            is_missing,
            message: match is_missing {
                true => format!("there is no such {what}"),
                false => format!("it can't be read: {error}"),
            },
        }
    }
}

fn hash(mut file: Box<dyn Readable>) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(&hasher.finalize())),
            read => hasher.update(&buffer[..read]),
        }
    }
}
