//! The library as text, with a line for each album and one for each of its tracks:
//!
//! ```text
//! exported    2026-12-12T20:46:26Z
//!
//! album    An artist    An album    2022    19:23    recent=2    starred    cover=a.webp
//!     1-2    A track    5:30    plays=12    starred    by=Another artist    year=2021
//! ```
//!
//! Tabs separate the fields. The first ones are always there: an album's artist, name, year and
//! length, and a track's disc and number, title and length. A `-` stands for a number that isn't
//! known. The others are only there if they have something to say, and `by` and `year` only if
//! the track differs from its album.
//!
//! It is made to be compared: whatever changes about a track shows with its title, and Git puts the
//! last line that begins with a letter above each change, which is the album. It also takes half as
//! long to read as JSON, and a fifth of the space.

use std::{
    borrow::Cow,
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use chrono::{DateTime, SecondsFormat, Utc};

use crate::{Album, MusicLibrary, Track};

/// Why a text is not a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Counted from 1.
    pub line: usize,
    pub message: String,
}

impl Display for ParseError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

/// When a library was exported, from its first line alone.
pub fn exported_at(text: &str) -> Result<DateTime<Utc>, ParseError> {
    let line = text.lines().next().unwrap_or_default();
    let time = line.strip_prefix(EXPORTED).and_then(|time| {
        let time = DateTime::parse_from_rfc3339(time).ok()?;
        Some(time.to_utc())
    });
    time.ok_or_else(|| ParseError {
        line: 1,
        message: "it has to say when the library was exported".to_string(),
    })
}

impl FromStr for MusicLibrary {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let exported_at = exported_at(text)?;
        let mut albums: Vec<Album> = Vec::new();
        for (index, line) in text.lines().enumerate().skip(1) {
            let read = if let Some(fields) = line.strip_prefix('\t') {
                match albums.last_mut() {
                    Some(album) => track(fields, album).map(|track| album.tracks.push(track)),
                    None => Err("this track is in no album".to_string()),
                }
            } else if let Some(fields) = line.strip_prefix(ALBUM) {
                album(fields).map(|album| albums.push(album))
            } else if line.is_empty() {
                Ok(())
            } else {
                Err("this is neither an album nor a track".to_string())
            };
            read.map_err(|message| ParseError {
                line: index + 1,
                message,
            })?;
        }
        Ok(Self {
            exported_at,
            albums,
        })
    }
}

impl Display for MusicLibrary {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let exported_at = self.exported_at.to_rfc3339_opts(SecondsFormat::Secs, true);
        writeln!(f, "{EXPORTED}{exported_at}")?;
        for album in &self.albums {
            let (artist, name) = (escape(&album.artist), escape(&album.album));
            let (year, length) = (or_dash(album.year), Length(album.duration));
            write!(f, "\n{ALBUM}{artist}\t{name}\t{year}\t{length}")?;
            if album.recent_plays > 0 {
                write!(f, "\t{RECENT}{}", album.recent_plays)?;
            }
            if album.starred {
                write!(f, "\t{STARRED}")?;
            }
            if let Some(cover) = &album.cover {
                write!(f, "\t{COVER}{}", escape(cover))?;
            }
            writeln!(f)?;

            for track in &album.tracks {
                let number = track.track.map_or(String::new(), |n| n.to_string());
                match track.disc_number {
                    Some(disc) => write!(f, "\t{disc}-{number}")?,
                    None if number.is_empty() => write!(f, "\t-")?,
                    None => write!(f, "\t{number}")?,
                }
                let length = or_dash(track.duration.map(Length));
                write!(f, "\t{}\t{length}", escape(&track.title))?;
                if let Some(plays) = track.play_count.filter(|plays| *plays > 0) {
                    write!(f, "\t{PLAYS}{plays}")?;
                }
                if track.starred {
                    write!(f, "\t{STARRED}")?;
                }
                if let Some(artist) = &track.artist {
                    write!(f, "\t{BY}{}", escape(artist))?;
                }
                if track.year != album.year {
                    write!(f, "\t{YEAR}{}", or_dash(track.year))?;
                }
                writeln!(f)?;
            }
        }
        Ok(())
    }
}

// --- Private implementation details ---

const EXPORTED: &str = "exported\t";
const ALBUM: &str = "album\t";
const STARRED: &str = "starred";
const RECENT: &str = "recent=";
const COVER: &str = "cover=";
const PLAYS: &str = "plays=";
const BY: &str = "by=";
const YEAR: &str = "year=";

fn album(fields: &str) -> Result<Album, String> {
    let mut fields = fields.split('\t');
    let mut album = Album {
        artist: unescape(next(&mut fields, "artist")?)?,
        album: unescape(next(&mut fields, "name")?)?,
        year: number(next(&mut fields, "year")?)?,
        duration: length(next(&mut fields, "length")?)?.ok_or("an album has a length")?,
        tracks: Vec::new(),
        starred: false,
        recent_plays: 0,
        cover: None,
    };
    for field in fields {
        if field == STARRED {
            album.starred = true;
        } else if let Some(plays) = field.strip_prefix(RECENT) {
            album.recent_plays = number(plays)?.unwrap_or_default();
        } else if let Some(cover) = field.strip_prefix(COVER) {
            album.cover = Some(unescape(cover)?);
        } else {
            return Err(format!("an album has no field {field:?}"));
        }
    }
    Ok(album)
}

fn track(fields: &str, album: &Album) -> Result<Track, String> {
    let mut fields = fields.split('\t');
    let position = next(&mut fields, "number")?;
    let (disc_number, track) = match position.split_once('-') {
        Some((disc, track)) => (disc, track),
        None => ("", position),
    };
    let mut track = Track {
        disc_number: number(disc_number)?,
        track: number(track)?,
        title: unescape(next(&mut fields, "title")?)?,
        duration: length(next(&mut fields, "length")?)?,
        artist: None,
        year: album.year,
        play_count: None,
        starred: false,
    };
    for field in fields {
        if field == STARRED {
            track.starred = true;
        } else if let Some(plays) = field.strip_prefix(PLAYS) {
            track.play_count = number(plays)?;
        } else if let Some(artist) = field.strip_prefix(BY) {
            track.artist = Some(unescape(artist)?);
        } else if let Some(year) = field.strip_prefix(YEAR) {
            track.year = number(year)?;
        } else {
            return Err(format!("a track has no field {field:?}"));
        }
    }
    Ok(track)
}

fn next<'a>(fields: &mut impl Iterator<Item = &'a str>, name: &str) -> Result<&'a str, String> {
    fields.next().ok_or_else(|| format!("there is no {name}"))
}

/// `None` for one that isn't known.
fn number<N: FromStr>(text: &str) -> Result<Option<N>, String> {
    match text {
        "" | "-" => Ok(None),
        _ => match text.parse() {
            Ok(number) => Ok(Some(number)),
            Err(_) => Err(format!("{text:?} is not a number")),
        },
    }
}

/// Seconds, from minutes and seconds.
fn length(text: &str) -> Result<Option<u32>, String> {
    if text == "-" {
        return Ok(None);
    }
    let seconds = text.split_once(':').and_then(|(minutes, seconds)| {
        let (minutes, seconds): (u32, u32) = (minutes.parse().ok()?, seconds.parse().ok()?);
        minutes.checked_mul(60)?.checked_add(seconds)
    });
    match seconds {
        Some(seconds) => Ok(Some(seconds)),
        None => Err(format!("{text:?} is not a length")),
    }
}

/// Seconds as minutes and seconds, the way a player shows them.
struct Length(u32);

impl Display for Length {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{:02}", self.0 / 60, self.0 % 60)
    }
}

fn or_dash(value: Option<impl Display>) -> String {
    value.map_or_else(|| "-".to_string(), |value| value.to_string())
}

/// Leaves nothing in a name that would end its field or its line.
fn escape(text: &str) -> Cow<'_, str> {
    match text.contains(['\\', '\t', '\n', '\r']) {
        true => (text.replace('\\', "\\\\").replace('\t', "\\t"))
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .into(),
        false => text.into(),
    }
}

fn unescape(text: &str) -> Result<String, String> {
    if !text.contains('\\') {
        return Ok(text.to_string());
    }
    let mut plain = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        plain.push(match character {
            '\\' => match characters.next() {
                Some('\\') => '\\',
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                _ => return Err(format!("{text:?} has a backslash that means nothing")),
            },
            _ => character,
        });
    }
    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "exported\t2026-12-12T20:46:26Z

album\tAda\tFirst \\\\ Steps\t2001\t3:20\trecent=7\tstarred\tcover=first.webp
\t1-1\tOpening\t2:00\tplays=9\tstarred
\t1-2\tA\\tB\\n\t1:20\tby=Guest\tyear=1999
\t3\tNo disc\t0:05\tyear=-
\t2-\tNo number\t-

album\tBrook\t-\t-\t61:40
\t-\t-\t61:40
";

    #[test]
    fn a_library_is_read_as_it_was_written() {
        let library: MusicLibrary = TEXT.parse().unwrap();
        assert_eq!(library.to_string(), TEXT);

        let [ada, brook] = &library.albums[..] else {
            panic!("{library:?}");
        };
        assert_eq!(ada.album, r"First \ Steps");
        assert_eq!((ada.year, ada.duration), (Some(2001), 200));
        assert_eq!((ada.recent_plays, ada.starred), (7, true));
        assert_eq!(ada.cover.as_deref(), Some("first.webp"));
        assert_eq!(ada.play_count(), 9);
        let tracks: Vec<_> = (ada.tracks.iter())
            .map(|track| (track.disc_number, track.track, track.duration, track.year))
            .collect();
        assert_eq!(
            tracks,
            [
                (Some(1), Some(1), Some(120), Some(2001)),
                (Some(1), Some(2), Some(80), Some(1999)),
                (None, Some(3), Some(5), None),
                (Some(2), None, None, Some(2001)),
            ]
        );
        assert_eq!(ada.tracks[0].artist, None);
        assert_eq!(ada.tracks[1].artist.as_deref(), Some("Guest"));
        assert_eq!(ada.tracks[1].title, "A\tB\n");
        // Only numbers can be unknown.
        assert_eq!((brook.album.as_str(), brook.year), ("-", None));
        assert_eq!(brook.tracks[0].title, "-");
        assert_eq!(exported_at(TEXT), Ok(library.exported_at));
    }

    #[test]
    fn errors_name_their_line() {
        let error = |text: &str| text.parse::<MusicLibrary>().unwrap_err().to_string();
        assert_eq!(
            error("{\n  \"albums\": []\n}"),
            "line 1: it has to say when the library was exported"
        );
        for (from, to, expected) in [
            (
                "album\tAda",
                "albums\tAda",
                "line 3: this is neither an album nor a track",
            ),
            ("\t3:20", "\t3m", "line 3: \"3m\" is not a length"),
            (
                "\tstarred\tcover",
                "\tstared\tcover",
                "line 3: an album has no field \"stared\"",
            ),
            ("plays=9", "plays=many", "line 4: \"many\" is not a number"),
            (
                "plays=9",
                "play=9",
                "line 4: a track has no field \"play=9\"",
            ),
            (
                "\\n\t1:20",
                "\\x\t1:20",
                "line 5: \"A\\\\tB\\\\x\" has a backslash that means nothing",
            ),
            (
                "\tNo number\t-",
                "\tNo number",
                "line 7: there is no length",
            ),
        ] {
            assert!(TEXT.contains(from), "{from:?}");
            assert_eq!(error(&TEXT.replacen(from, to, 1)), expected);
        }
        let error = error("exported\t2026-12-12T20:46:26Z\n\t1\tLost\t1:00\n");
        assert_eq!(error, "line 2: this track is in no album");
    }
}
