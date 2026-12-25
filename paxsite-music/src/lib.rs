//! The music library written by `music-export` to `assets/baked/music.txt` and
//! read by the `<MusicLibrary />` component and the front page.

mod text;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};

pub use text::{ParseError, exported_at};

/// The library that the site shows, from the site root.
pub const LIBRARY_PATH: &str = "assets/baked/music.txt";

/// The directory of what is exported to be served as it is, from the site root.
/// Its own path is not a part of the URLs.
pub const STATIC_PATH: &str = "assets/baked/static";

/// Where the covers of the library at `library` are. [`Album::cover`] names a
/// file in there.
pub fn covers_path(library: &Path) -> PathBuf {
    library.with_file_name("static").join(COVERS_DIR)
}

/// Days before the export counted by [`Album::recent_plays`]. The front page
/// calls them "this month".
pub const RECENT_PLAYS_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct MusicLibrary {
    /// When the export was made.
    pub exported_at: DateTime<Utc>,
    /// Every album, in library order (sort artist, year, album name).
    pub albums: Vec<Album>,
}

/// An album (a Blackbird group): the tracks of one album by one artist.
#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub artist: String,
    pub album: String,
    pub year: Option<i32>,
    /// Total duration in seconds.
    pub duration: u32,
    pub tracks: Vec<Track>,
    pub starred: bool,
    /// Scrobbles in the [`RECENT_PLAYS_DAYS`] days before
    /// [`MusicLibrary::exported_at`].
    pub recent_plays: u64,
    /// File in [`covers_path`]. Only front page albums have one.
    pub cover: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub title: String,
    /// Only if it isn't the album's.
    pub artist: Option<String>,
    pub track: Option<u32>,
    pub year: Option<i32>,
    /// Duration in seconds.
    pub duration: Option<u32>,
    pub disc_number: Option<u32>,
    /// Lifetime plays, from the server.
    pub play_count: Option<u64>,
    pub starred: bool,
}

impl MusicLibrary {
    /// Whether any album was played within [`RECENT_PLAYS_DAYS`] of the export.
    pub fn has_recent_plays(&self) -> bool {
        self.albums.iter().any(|a| a.recent_plays > 0)
    }

    /// The most listened albums, which the front page shows and which alone get
    /// covers, as their indices in [`Self::albums`]. They go by
    /// [`Album::recent_plays`], with ties broken by lifetime plays and then by
    /// library order. Falls back to lifetime plays if nothing was played
    /// recently; [`Self::has_recent_plays`] says which applies.
    pub fn most_listened(&self) -> Vec<usize> {
        let recent = self.has_recent_plays();
        let plays = |album: &Album| (album.recent_plays, album.play_count());
        let mut albums: Vec<_> = (self.albums.iter().map(plays).enumerate())
            .filter(|&(_, (recent_plays, lifetime))| match recent {
                true => recent_plays > 0,
                false => lifetime > 0,
            })
            .collect();
        albums.sort_by_key(|&(_, plays)| std::cmp::Reverse(plays));
        albums.truncate(MOST_LISTENED);
        albums.into_iter().map(|(index, _)| index).collect()
    }

    pub fn anchors(&self) -> Anchors {
        let mut used = HashSet::new();
        let mut unique = |base: String| {
            let mut anchor = base.clone();
            let mut n = 2;
            while !used.insert(anchor.clone()) {
                anchor = format!("{base}-{n}");
                n += 1;
            }
            anchor
        };
        let mut artists = HashMap::new();
        let mut albums = Vec::with_capacity(self.albums.len());
        // An artist's albums come one after another.
        for of_artist in self.albums.chunk_by(|a, b| a.artist == b.artist) {
            let artist = &of_artist[0].artist;
            let artist_slug = slug(artist);
            if !artists.contains_key(artist) {
                artists.insert(artist.clone(), unique(format!("artist-{artist_slug}")));
            }
            for album in of_artist {
                albums.push(unique(format!(
                    "album-{artist_slug}--{}",
                    slug(&album.album)
                )));
            }
        }
        Anchors { albums, artists }
    }
}

impl Album {
    /// Lifetime plays: the sum of the tracks' play counts.
    pub fn play_count(&self) -> u64 {
        self.tracks.iter().filter_map(|t| t.play_count).sum()
    }

    /// The URL of the cover from the site root, if there is one.
    pub fn cover_url(&self) -> Option<String> {
        let file = self.cover.as_ref()?;
        Some(format!("/{COVERS_DIR}/{file}"))
    }
}

/// Fragment IDs from [`MusicLibrary::anchors`]: one per album, and one per
/// artist, placed on the artist's first album.
pub struct Anchors {
    albums: Vec<String>,
    artists: HashMap<String, String>,
}
impl Anchors {
    /// The ID of the album at `index` in [`MusicLibrary::albums`].
    pub fn album(&self, index: usize) -> &str {
        &self.albums[index]
    }

    /// The ID of an artist in the library.
    pub fn artist(&self, artist: &str) -> Option<&str> {
        self.artists.get(artist).map(String::as_str)
    }
}

// --- Private implementation details ---

/// How many albums the front page shows.
const MOST_LISTENED: usize = 5;

/// In the directory at [`STATIC_PATH`], and so at the root of the site.
const COVERS_DIR: &str = "music-covers";

/// Lowercased name keeping letters and digits (any script), with other runs
/// collapsed to a single hyphen.
fn slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut push = |c: char| {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    };
    for c in name.chars() {
        // Most are, and the other way takes several times as long.
        match c.is_ascii() {
            true => push(c.to_ascii_lowercase()),
            false => c.to_lowercase().for_each(&mut push),
        }
    }
    slug.truncate(slug.trim_end_matches('-').len());
    if slug.is_empty() {
        slug.push_str("untitled");
    }
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(name: &str, recent_plays: u64, play_counts: &[u64]) -> Album {
        Album {
            artist: "Artist".into(),
            album: name.into(),
            year: None,
            duration: 0,
            tracks: play_counts
                .iter()
                .map(|&c| Track {
                    title: "Track".into(),
                    artist: None,
                    track: None,
                    year: None,
                    duration: None,
                    disc_number: None,
                    play_count: Some(c),
                    starred: false,
                })
                .collect(),
            starred: false,
            recent_plays,
            cover: None,
        }
    }

    fn names(library: &MusicLibrary) -> Vec<&str> {
        let albums = library.most_listened().into_iter();
        albums.map(|i| library.albums[i].album.as_str()).collect()
    }

    #[test]
    fn covers_are_served_from_where_they_are_exported() {
        let covers = covers_path(Path::new(LIBRARY_PATH));
        let mut album = album("a", 0, &[]);
        assert_eq!(album.cover_url(), None);
        album.cover = Some("a.jpg".into());
        assert_eq!(
            Path::new("/").join(covers.join("a.jpg").strip_prefix(STATIC_PATH).unwrap()),
            Path::new(&album.cover_url().unwrap())
        );
    }

    #[test]
    fn most_listened_orders_by_recent_then_lifetime() {
        let library = MusicLibrary {
            exported_at: Utc::now(),
            albums: vec![
                album("a", 3, &[1]),
                album("b", 0, &[100]),
                album("c", 5, &[1]),
                album("d", 3, &[10]),
            ],
        };
        assert!(library.has_recent_plays());
        assert_eq!(names(&library), ["c", "d", "a"]);
    }

    #[test]
    fn most_listened_falls_back_to_lifetime() {
        let library = MusicLibrary {
            exported_at: Utc::now(),
            albums: vec![
                album("a", 0, &[1, 2]),
                album("b", 0, &[0]),
                album("c", 0, &[5]),
            ],
        };
        assert!(!library.has_recent_plays());
        assert_eq!(names(&library), ["c", "a"]);
    }

    /// The front page has a fixed number of places.
    #[test]
    fn most_listened_leaves_out_the_rest() {
        let plays = [1, 7, 2, 6, 3, 5, 4];
        let library = MusicLibrary {
            exported_at: Utc::now(),
            albums: plays.map(|plays| album("a", plays, &[])).to_vec(),
        };
        assert_eq!(library.most_listened(), [1, 3, 5, 6, 4]);
    }

    #[test]
    fn anchors_are_readable_and_unique() {
        let mut albums = vec![
            album("EVO EVO", 0, &[]),
            album("Evo, Evo!", 0, &[]),
            album("白夢の繭", 0, &[]),
        ];
        albums[2].artist = "!!!".into();
        let library = MusicLibrary {
            exported_at: Utc::now(),
            albums,
        };
        let anchors = library.anchors();
        assert_eq!(anchors.album(0), "album-artist--evo-evo");
        assert_eq!(anchors.album(1), "album-artist--evo-evo-2");
        assert_eq!(anchors.album(2), "album-untitled--白夢の繭");
        assert_eq!(anchors.artist("Artist"), Some("artist-artist"));
        assert_eq!(anchors.artist("!!!"), Some("artist-untitled"));
        assert_eq!(anchors.artist("Nobody"), None);
    }

    #[test]
    fn slugs_keep_letters_of_any_script() {
        assert_eq!(slug("Ärger & ÉCLAT (Live)"), "ärger-éclat-live");
        assert_eq!(slug("ΔΕΛΤΑ  2"), "δελτα-2");
        assert_eq!(slug("..."), "untitled");
    }
}
