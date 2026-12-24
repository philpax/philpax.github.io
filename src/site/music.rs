//! The music library, and what the front page says about it.

use std::{path::PathBuf, sync::Arc};

use chrono::{DateTime, Utc};
use paxsite_engine::{Cx, Level, Query};
use paxsite_music::MusicLibrary;

use super::{documents::UsesMusicLibrary, files::Text, listings::NotePaths};
use crate::views::data::Listening;

/// Written by `music-export`.
pub fn music_path() -> PathBuf {
    "assets/baked/music.txt".into()
}

/// The library, or why it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Music;

impl Query for Music {
    type Output = Result<Arc<MusicLibrary>, String>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(music_path())).await;
        let library: MusicLibrary = text
            .as_ref()
            .as_ref()?
            .parse()
            .map_err(|error: paxsite_music::ParseError| error.to_string())?;
        Ok(Arc::new(library))
    }
}

/// When the library was exported, without reading the rest. The dates of its file say when that
/// was last written, which can be for another reason.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MusicDate;

impl Query for MusicDate {
    type Output = Option<DateTime<Utc>>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(music_path())).await;
        paxsite_music::exported_at(text.as_ref().as_ref().ok()?).ok()
    }
}

/// The front page's listening block. Empty if there is no library.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MostListened;

impl Query for MostListened {
    type Output = Listening;
    const LEVEL: Level = Level::above(&[Music::LEVEL, NotePaths::LEVEL, UsesMusicLibrary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Ok(library) = &*cx.get(Music).await else {
            return Listening::default();
        };
        // The first note that shows the library is its page.
        let paths = cx.get(NotePaths).await;
        let notes = paths.all_documents();
        let uses = notes.iter().map(|note| UsesMusicLibrary(note.path.clone()));
        let uses = cx.all(uses).await;
        let page = notes.iter().zip(uses).find(|(_, uses)| **uses);
        let href = page.map(|(note, _)| note.location.url_path());
        Listening::new(library, href)
    }
}
