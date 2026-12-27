//! What is in the directories of the site.

use std::path::PathBuf;

use paxsite_engine::{Cx, Diagnostic, Entries, EntryKind, files, query};

/// What is in a directory, which is nothing if it isn't there. One that can't be read is an error
/// of the site.
#[query]
pub async fn listing(cx: &Cx, directory: PathBuf) -> Entries {
    match &*cx.get(files::folder(directory.clone())).await {
        Ok(entries) => entries.clone(),
        Err(error) => {
            if !error.is_missing {
                cx.report(Diagnostic::error(directory, error.to_string()));
            }
            Entries::new()
        }
    }
}

/// Like [`listing`], for a directory that has to be there. Losing one by accident would delete all
/// of its pages with the next build.
pub async fn required_entries(cx: &Cx, directory: PathBuf) -> Entries {
    let is_missing = |error: &files::FileError| error.is_missing;
    let entries = cx.get(files::folder(directory.clone())).await;
    if let Some(error) = entries
        .as_ref()
        .as_ref()
        .err()
        .filter(|error| is_missing(error))
    {
        cx.report(Diagnostic::error(&directory, error.to_string()));
    }
    Entries::clone(&*cx.get(self::listing(directory)).await)
}

/// Every file in a directory, at any depth, in order.
#[query]
pub async fn files_below(cx: &Cx, directory: PathBuf) -> Vec<PathBuf> {
    let entries = cx.get(listing(directory.clone())).await;
    let is_directory = |kind: EntryKind| kind == EntryKind::Directory;
    let below = entries.iter().filter(|(_, kind)| is_directory(**kind));
    let below = below.map(|(name, _)| files_below(directory.join(name)));
    let mut below = cx.all(below).await.into_iter();
    let mut files = Vec::new();
    for (name, kind) in entries.iter() {
        match is_directory(*kind) {
            true => files.extend(below.next().into_iter().flat_map(|files| files.to_vec())),
            false => files.push(directory.join(name)),
        }
    }
    files
}
