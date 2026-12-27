//! The music library, and where it is shown.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use paxsite_content::md::Component;
use paxsite_engine::{Cx, query};
use paxsite_music::{LIBRARY_PATH, MusicLibrary};

use super::{
    documents::{DocumentBody, DocumentFile, components},
    files::Text,
    notes::NoteTree,
};
use crate::views::data::{ListenedAlbum, Listening};

/// The music library.
#[query]
pub async fn music(cx: &Cx) -> Result<Arc<MusicLibrary>, String> {
    let text = cx.get(Text(LIBRARY_PATH.into())).await;
    let library: MusicLibrary = text
        .as_ref()
        .as_ref()?
        .parse()
        .map_err(|error: paxsite_music::ParseError| error.to_string())?;
    Ok(Arc::new(library))
}

/// When the library that a document shows was exported. `None` if it shows none.
#[query]
pub async fn shown_library_date(cx: &Cx, document: DocumentFile) -> Option<DateTime<Utc>> {
    match *cx.get(UsesMusicLibrary(document)).await {
        true => *cx.get(MusicDate).await,
        false => None,
    }
}

/// The front page's listening block. Empty if there is no library.
#[query]
pub async fn most_listened(cx: &Cx) -> Listening {
    let Ok(library) = &*cx.get(Music).await else {
        return Listening::default();
    };
    // The first note that shows the library is its page.
    let tree = cx.get(NoteTree).await;
    let notes = tree.notes();
    let uses = notes.iter().map(|note| UsesMusicLibrary((*note).clone()));
    let uses = cx.all(uses).await;
    let page = notes.iter().zip(uses).find(|(_, uses)| **uses);
    listening(library, page.map(|(note, _)| note.location().url_path()))
}

// --- Private implementation details ---

/// Whether a document shows the music library.
#[query]
async fn uses_music_library(cx: &Cx, document: DocumentFile) -> bool {
    let body = cx.get(DocumentBody(document)).await;
    components(&body.root).any(|component| *component == Component::MusicLibrary)
}

/// When the library was exported, according to its first line. The file's own dates won't do: it
/// can be written again for other reasons.
#[query]
async fn music_date(cx: &Cx) -> Option<DateTime<Utc>> {
    let text = cx.get(Text(LIBRARY_PATH.into())).await;
    paxsite_music::exported_at(text.as_ref().as_ref().ok()?).ok()
}

/// Top albums from the month before the export, or of all time if it has no recent plays. `href`
/// is the page that shows the library.
fn listening(library: &MusicLibrary, href: Option<String>) -> Listening {
    let recent = library.has_recent_plays();
    let anchors = library.anchors();
    let in_library = |anchor: Option<&str>| {
        href.as_ref()
            .zip(anchor)
            .map(|(href, anchor)| format!("{href}#{anchor}"))
    };
    let albums = library
        .most_listened()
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
