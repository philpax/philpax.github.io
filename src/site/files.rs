//! What the site's queries need of files besides their contents.

use std::path::PathBuf;

use chrono::DateTime;
use paxsite_engine::{Cx, Entries, EntryKind, files, query};

use super::context::{head, outside};
use crate::{diagnostics::Diagnostic, git::FileDates, resize::Size};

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

/// The size of an image, or `None` if it isn't one.
#[query]
pub async fn image_size(cx: &Cx, path: PathBuf) -> Option<Size> {
    let format = image::ImageFormat::from_path(&path).ok()?;
    // Only its first bytes are read.
    let reader = image::ImageReader::with_format(cx.open(&path).ok()?, format);
    let (width, height) = reader.into_dimensions().ok()?;
    Some(Size { width, height })
}

/// When a document was first and last committed. Both are when its file was last modified if it
/// never was.
#[query]
pub async fn dates(cx: &Cx, path: PathBuf) -> FileDates {
    match &*cx.get(git_dates(path.clone())).await {
        Ok(Some(dates)) => return *dates,
        Ok(None) => {}
        // Its page and its preview show the time of the file instead, which after a fresh
        // checkout is that of the checkout.
        Err(error) => {
            let error = format!("its dates can't be found out: {error}");
            cx.report(Diagnostic::error(&path, error));
        }
    }
    let modified = *cx.get(files::modified(path)).await;
    let modified = modified.unwrap_or(DateTime::UNIX_EPOCH);
    FileDates {
        first_commit: modified,
        last_commit: modified,
    }
}

// --- Private implementation details ---

/// When a file was first and last committed. An edit can't change that, so Git is only asked again
/// after a new commit.
#[query]
async fn git_dates(cx: &Cx, path: PathBuf) -> Result<Option<FileDates>, String> {
    // Git is asked about this commit, and not about `HEAD`, which can have moved since.
    let Some(commit) = Option::clone(&*cx.get(head()).await) else {
        return Ok(None);
    };
    let (outside, file) = (outside(cx).clone(), path.clone());
    let dates = cx.blocking(move || outside.commit_dates(&file, &commit.id));
    dates.await.map_err(|error| {
        // Only a failure depends on the file, so that saving it asks Git again.
        cx.depends_on(&path);
        format!("{error:#}")
    })
}
