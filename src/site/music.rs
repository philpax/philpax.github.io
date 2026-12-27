//! The music library, and where it is shown.

use std::{str::FromStr as _, sync::Arc};

use paxsite_content::{CONFIG, documents_of, uses_music_library};
use paxsite_engine::{Cx, files, query};
use paxsite_music::{LIBRARY_PATH, MusicLibrary};

use crate::diagnostics::Diagnostic;
use crate::views::frontpage::{ListenedAlbum, Listening};

/// The music library, or `None` if it can't be read.
#[query]
pub async fn music(cx: &Cx) -> Option<Arc<MusicLibrary>> {
    let text = cx.get(files::text(LIBRARY_PATH)).await;
    let library = (text.as_ref().as_ref())
        .map_err(ToString::to_string)
        .and_then(|text| MusicLibrary::from_str(text).map_err(|error| error.to_string()));
    library
        .map(Arc::new)
        .map_err(|error| cx.report(Diagnostic::error(LIBRARY_PATH, error)))
        .ok()
}

/// The front page's listening block. Empty if there is no library.
#[query]
pub async fn most_listened(cx: &Cx) -> Listening {
    let Some(library) = &*cx.get(music()).await else {
        return Listening::default();
    };
    // The first document that shows the library is its page.
    let documents = cx.all(CONFIG.sections().map(documents_of)).await;
    let documents: Vec<_> = documents
        .iter()
        .flat_map(|documents| documents.iter())
        .collect();
    let uses = documents
        .iter()
        .map(|document| uses_music_library(*document));
    let uses = cx.all(uses).await;
    let page = documents.iter().zip(uses).find(|(_, uses)| **uses);
    listening(library, page.map(|(page, _)| page.location().url_path()))
}

// --- Private implementation details ---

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
