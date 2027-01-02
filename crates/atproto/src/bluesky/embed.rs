//! The posts that documents embed, from their archives.

use std::path::PathBuf;

use paxsite_engine::{Cx, files, query};

use super::{BlueskyPostData, PostUrl, archive_path, parse_archive};

/// An embedded Bluesky post.
#[derive(Debug, Clone, PartialEq)]
pub enum Embed {
    Archived(Box<BlueskyPostData>),
    /// Nothing has been fetched yet.
    Missing,
    /// There can't be such a post, or its archive can't be read, for this reason.
    Invalid(String),
}

/// An embedded post that has to be fetched, because it has no archive. One whose archive is broken
/// or lacks media is an error of the site instead: an archive is never replaced.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MissingPost {
    pub url: String,
    /// A document that embeds it.
    pub document: PathBuf,
}

/// An embedded post from its shared archive.
#[query]
pub async fn bluesky_post(cx: &Cx, url: String) -> Embed {
    let post = match PostUrl::parse(&url) {
        Ok(post) => post,
        Err(e) => return Embed::Invalid(format!("{e:#}")),
    };
    let archive = cx.get(files::text(archive_path(post))).await;
    let archive = match &*archive {
        Ok(archive) => archive,
        Err(error) if error.is_missing => return Embed::Missing,
        Err(error) => return Embed::Invalid(format!("can't read its archive: {error}")),
    };
    match parse_archive(archive, post) {
        Ok(post) => Embed::Archived(Box::new(post)),
        Err(e) => Embed::Invalid(format!("{e:#}")),
    }
}

/// The repository-relative paths of the missing media of an archived post.
#[query]
pub async fn missing_media(cx: &Cx, url: String) -> Vec<PathBuf> {
    let embed = cx.get(bluesky_post(url)).await;
    let Embed::Archived(archive) = &*embed else {
        return vec![];
    };
    let mut media = archive.media();
    let mut exist = cx.all(media.iter().map(files::exists)).await.into_iter();
    media.retain(|_| !*exist.next().expect("one answer for each file"));
    media
}
