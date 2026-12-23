//! The music library, and what the front page says about it.

use std::{path::PathBuf, sync::Arc};

use paxsite_engine::{Cx, Query};
use paxsite_music::MusicLibrary;

use super::{documents::UsesMusicLibrary, files::Text, level, listings::NotePaths};
use crate::views::data::Listening;

/// Written by `music-export`.
pub fn music_path() -> PathBuf {
    "assets/baked/music.json".into()
}

/// The library, or why it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Music;

impl Query for Music {
    type Output = Result<Arc<MusicLibrary>, String>;
    const LEVEL: u32 = level::RAW;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(music_path())).await;
        let library = serde_json::from_str(text.as_ref().as_ref()?).map_err(|e| e.to_string())?;
        Ok(Arc::new(library))
    }
}

/// The front page's listening block. Empty if there is no library.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MostListened;

impl Query for MostListened {
    type Output = Listening;
    const LEVEL: u32 = level::LIST;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Ok(library) = &*cx.get(Music).await else {
            return Listening::default();
        };
        // The first note that shows the library is its page.
        let paths = cx.get(NotePaths).await;
        let notes = paths.all_documents();
        let uses = notes
            .iter()
            .map(|note| UsesMusicLibrary(note.path.clone()))
            .collect();
        let uses = cx.all(uses).await;
        let page = notes.iter().zip(uses).find(|(_, uses)| **uses);
        let href = page.map(|(note, _)| note.location.url_path());
        Listening::new(library, href)
    }
}
