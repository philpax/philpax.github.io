//! The music library, as far as it dates the documents that show it.

use chrono::{DateTime, Utc};
use paxsite_engine::{Cx, files, query};
use paxsite_music::LIBRARY_PATH;

use crate::{
    DocumentFile,
    documents::{components, document_body},
};

/// When the library that a document shows was exported. `None` if it shows none.
#[query]
pub async fn shown_library_date(cx: &Cx, document: DocumentFile) -> Option<DateTime<Utc>> {
    match *cx.get(uses_music_library(document)).await {
        true => *cx.get(music_date()).await,
        false => None,
    }
}

/// Whether a document shows the music library.
#[query]
pub async fn uses_music_library(cx: &Cx, document: DocumentFile) -> bool {
    let body = cx.get(document_body(document)).await;
    components(&body.root).any(|component| component.name == MUSIC_LIBRARY)
}

// --- Private implementation details ---

/// The component that shows it.
const MUSIC_LIBRARY: &str = "MusicLibrary";

/// When the library was exported, according to its first line. The file's own dates won't do: it
/// can be written again for other reasons.
#[query]
async fn music_date(cx: &Cx) -> Option<DateTime<Utc>> {
    let text = cx.get(files::text(LIBRARY_PATH)).await;
    paxsite_music::exported_at(text.as_ref().as_ref().ok()?).ok()
}
