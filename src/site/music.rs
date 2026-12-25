//! The music library, and where it is shown.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use paxsite_content::md::Component;
use paxsite_engine::{Cx, Level, Query};
use paxsite_music::{LIBRARY_PATH, MusicLibrary};

use super::{
    documents::{DocumentBody, DocumentFile, components},
    files::Text,
    notes::NoteTree,
};
use crate::views::data::{ListenedAlbum, Listening};

/// The library, or why it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Music;

impl Query for Music {
    type Output = Result<Arc<MusicLibrary>, String>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(LIBRARY_PATH.into())).await;
        let library: MusicLibrary = text
            .as_ref()
            .as_ref()?
            .parse()
            .map_err(|error: paxsite_music::ParseError| error.to_string())?;
        Ok(Arc::new(library))
    }
}

/// When the library that a document shows was exported, which changes the document too. `None` if
/// it shows none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShownLibraryDate(pub DocumentFile);

impl Query for ShownLibraryDate {
    type Output = Option<DateTime<Utc>>;
    const LEVEL: Level = Level::above(&[UsesMusicLibrary::LEVEL, MusicDate::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match *cx.get(UsesMusicLibrary(self.0)).await {
            true => *cx.get(MusicDate).await,
            false => None,
        }
    }
}

/// The front page's listening block. Empty if there is no library.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MostListened;

impl Query for MostListened {
    type Output = Listening;
    const LEVEL: Level = Level::above(&[Music::LEVEL, NoteTree::LEVEL, UsesMusicLibrary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Ok(library) = &*cx.get(Music).await else {
            return Listening::default();
        };
        // The first note that shows the library is its page.
        let tree = cx.get(NoteTree).await;
        let notes = tree.notes();
        let uses = notes.iter().map(|note| UsesMusicLibrary((*note).clone()));
        let uses = cx.all(uses).await;
        let page = notes.iter().zip(uses).find(|(_, uses)| **uses);
        most_listened(library, page.map(|(note, _)| note.location().url_path()))
    }
}

// --- Private implementation details ---

/// Whether a document shows the library.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct UsesMusicLibrary(DocumentFile);

impl Query for UsesMusicLibrary {
    type Output = bool;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let body = cx.get(DocumentBody(self.0)).await;
        components(&body.root).any(|component| *component == Component::MusicLibrary)
    }
}

/// When the library was exported, without reading the rest. The dates of its file say when that
/// was last written, which can be for another reason.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MusicDate;

impl Query for MusicDate {
    type Output = Option<DateTime<Utc>>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(LIBRARY_PATH.into())).await;
        paxsite_music::exported_at(text.as_ref().as_ref().ok()?).ok()
    }
}

/// Top albums from the month before the export, or of all time if it has no recent plays. `href`
/// is the page that shows the library.
fn most_listened(library: &MusicLibrary, href: Option<String>) -> Listening {
    let recent = library.has_recent_plays();
    let anchors = library.anchors();
    let in_library = |anchor: Option<&str>| {
        href.as_ref()
            .zip(anchor)
            .map(|(href, anchor)| format!("{href}#{anchor}"))
    };
    let albums = library
        .most_listened(paxsite_music::MOST_LISTENED)
        .into_iter()
        .map(|index| {
            let album = &library.albums[index];
            ListenedAlbum {
                artist: album.artist.clone(),
                album: album.album.clone(),
                plays: match recent {
                    true => album.recent_plays,
                    false => album.play_count(),
                },
                cover: album.cover_url(),
                album_href: in_library(Some(anchors.album(index))),
                artist_href: in_library(anchors.artist(&album.artist)),
            }
        })
        .collect();
    Listening {
        title: match recent {
            true => "Most listened this month",
            false => "Most played",
        },
        href,
        albums,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, document};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_document_is_as_new_as_the_library_it_shows() {
        let site = TestSite::fixture();
        let date = async |path: &str| site.get(ShownLibraryDate(document(path))).await;
        let note = "content/notes/Media/Music.md";
        assert_eq!(date("content/notes/Projects/Engine.md").await, None);
        let before = date(note).await;
        // What counts is the export, and not when its file was last written.
        let library = site.io().text(LIBRARY_PATH);
        site.save(LIBRARY_PATH, library.clone() + "\n");
        assert_eq!(date(note).await, before);
        site.save(LIBRARY_PATH, library.replace("2025-01-10T", "2025-03-10T"));
        assert!(date(note).await > before);
    }
}
