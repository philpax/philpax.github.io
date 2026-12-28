//! Exports the music library from a Navidrome server to `assets/baked/music.txt`
//! (format in `paxsite-music`) and commits it.
//!
//! Usage: `cargo run -p music-export [-- <output path>]`. An export to another
//! path is not committed.
//!
//! Server and credentials come from Blackbird's config (`[server]`). The library
//! is fetched over Subsonic; recent plays come from Navidrome's native scrobble
//! API, which needs Navidrome 0.64+. Front page covers are saved to
//! `assets/baked/static/music-covers` as JPEGs.
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Context as _;
use blackbird_shared::config::ConfigFile;
use blackbird_state::{CoverArtId, bs};
use chrono::{SubsecRound as _, TimeDelta, Utc};
use paxsite_music::{Album, LIBRARY_PATH, MusicLibrary, RECENT_PLAYS_DAYS, Track, covers_path};
use serde::{Deserialize, Serialize};

/// Navidrome's album name for files with no album tag.
const UNKNOWN_ALBUM: &str = "[Unknown Album]";
/// Front page covers display at 2.5rem; this covers a 3x screen.
const COVER_SIZE: usize = 128;
const COVER_QUALITY: u8 = 85;
const COMMIT_MESSAGE: &str = "music: update library";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let other_path = std::env::args().nth(1).map(PathBuf::from);
    let is_for_site = other_path.is_none();
    let output_path = other_path.unwrap_or_else(|| PathBuf::from(LIBRARY_PATH));
    let server = Config::load().server;
    let exported_at = Utc::now().trunc_subsecs(0);

    let client = blackbird_state::bs::Client::new(
        server.base_url.clone(),
        server.username.clone(),
        server.password.clone(),
        "paxsite-music-export",
    );
    let fetched = blackbird_state::fetch_all(&client, |batch_count, total_count| {
        println!("Fetched {batch_count} tracks, total {total_count} tracks");
    })
    .await
    .map_err(|e| anyhow::anyhow!("Failed to fetch library: {e:?}"))?;
    if !fetched.orphaned_track_ids.is_empty() {
        eprintln!(
            "Skipping {} tracks without a known album",
            fetched.orphaned_track_ids.len()
        );
    }

    let since = exported_at - TimeDelta::days(RECENT_PLAYS_DAYS);
    let scrobbles = navidrome::scrobbles_since(&server, since).await?;
    println!(
        "Fetched {} scrobbles since {}",
        scrobbles.len(),
        since.to_rfc3339()
    );

    let mut plays_by_track: HashMap<&str, u64> = HashMap::new();
    for scrobble in &scrobbles {
        *plays_by_track.entry(&scrobble.media_file_id).or_default() += 1;
    }

    let mut matched_scrobbles = 0;
    let cover_art_ids: Vec<Option<CoverArtId>> = fetched
        .groups
        .iter()
        .map(|group| group.cover_art_id.clone())
        .collect();
    let albums = fetched
        .groups
        .iter()
        .map(|group| {
            let recent_plays = group
                .tracks
                .iter()
                .filter_map(|id| plays_by_track.get(id.0.as_str()))
                .sum();
            matched_scrobbles += recent_plays;
            let tracks: Vec<Track> = group
                .tracks
                .iter()
                .map(|id| {
                    let track = &fetched.track_map[id];
                    Track {
                        title: track.title.to_string(),
                        artist: (track.artist.as_ref())
                            .filter(|artist| **artist != group.artist)
                            .map(|artist| artist.to_string()),
                        track: track.track,
                        year: track.year,
                        duration: track.duration,
                        disc_number: track.disc_number,
                        play_count: track.play_count,
                        starred: track.starred,
                    }
                })
                .collect();
            Album {
                artist: group.artist.to_string(),
                album: album_name(&group.album, &tracks),
                year: group.year,
                duration: group.duration,
                tracks,
                starred: group.starred,
                recent_plays,
                cover: None,
            }
        })
        .collect();
    println!(
        "Ignored {} scrobbles of tracks no longer in the library",
        scrobbles.len() as u64 - matched_scrobbles
    );

    let mut library = MusicLibrary {
        exported_at,
        albums,
    };
    let covers_dir = covers_path(&output_path);
    save_covers(&client, &mut library, &cover_art_ids, &covers_dir).await?;
    for index in library.most_listened() {
        let album = &library.albums[index];
        println!(
            "{:>5} recent plays: {} - {}",
            album.recent_plays, album.album, album.artist
        );
    }

    std::fs::write(&output_path, library.to_string())
        .with_context(|| format!("Failed to write to {}", output_path.display()))?;
    println!("Wrote {}", output_path.display());

    if is_for_site {
        commit(Path::new("."), &output_path)?;
    }
    Ok(())
}

/// Blackbird's shared config, server settings only. Other sections are ignored.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    server: blackbird_shared::config::Server,
}
impl ConfigFile for Config {}

/// An untagged single-track album is almost always a single, so it takes the
/// track's name.
fn album_name(album: &str, tracks: &[Track]) -> String {
    match tracks {
        [only] if album == UNKNOWN_ALBUM => only.title.clone(),
        _ => album.to_string(),
    }
}

/// Saves front page album covers into `dir` at [`COVER_SIZE`] and removes stale
/// ones. Albums whose cover can't be fetched go without.
async fn save_covers(
    client: &bs::Client,
    library: &mut MusicLibrary,
    cover_art_ids: &[Option<CoverArtId>],
    dir: &Path,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    let mut kept = HashSet::new();
    for index in library.most_listened() {
        let Some(id) = &cover_art_ids[index] else {
            continue;
        };
        let name = &library.albums[index].album;
        let bytes = match client.get_cover_art(id.0.as_str(), Some(COVER_SIZE)).await {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("Failed to fetch the cover of {name}: {e:?}");
                continue;
            }
        };
        let jpeg = match encode_cover(&bytes) {
            Ok(jpeg) => jpeg,
            Err(e) => {
                eprintln!("Failed to re-encode the cover of {name}: {e:?}");
                continue;
            }
        };
        let file = format!("{}.jpg", file_stem(&id.0));
        std::fs::write(dir.join(&file), jpeg)
            .with_context(|| format!("Failed to write the cover of {name}"))?;
        kept.insert(file.clone());
        library.albums[index].cover = Some(file);
    }

    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !kept.contains(entry.file_name().to_string_lossy().as_ref()) {
            std::fs::remove_file(entry.path())?;
        }
    }
    println!("Saved {} covers to {}", kept.len(), dir.display());
    Ok(())
}

/// The cover as a JPEG. The server has already sized it, so a JPEG is kept as
/// it is, since re-encoding one only loses detail.
fn encode_cover(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    if image::guess_format(bytes)? == image::ImageFormat::Jpeg {
        return Ok(bytes.to_vec());
    }
    let cover = image::load_from_memory(bytes)?;
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, COVER_QUALITY)
        .encode_image(&cover.to_rgb8())?;
    Ok(jpeg)
}

fn file_stem(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Commits the library and its covers, and nothing else that is staged.
fn commit(root: &Path, library: &Path) -> anyhow::Result<()> {
    let covers = covers_path(library);
    // `git commit` alone would leave out new covers.
    for arguments in [&["add"][..], &["commit", "-m", COMMIT_MESSAGE]] {
        let status = Command::new("git")
            .args(arguments)
            .arg("--")
            .args([library, &covers])
            .current_dir(root)
            .status()
            .context("Failed to start Git")?;
        anyhow::ensure!(status.success(), "git {} failed: {status}", arguments[0]);
    }
    Ok(())
}

/// Navidrome's native API (not Subsonic), for scrobble history.
mod navidrome {
    use anyhow::Context as _;
    use chrono::{DateTime, Utc};
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Scrobble {
        /// Subsonic song ID (`blackbird_state::TrackId`).
        pub media_file_id: String,
        /// Unix seconds.
        pub submission_time: i64,
    }

    /// Every scrobble submitted at or after `since`, newest first.
    pub async fn scrobbles_since(
        server: &blackbird_shared::config::Server,
        since: DateTime<Utc>,
    ) -> anyhow::Result<Vec<Scrobble>> {
        let base_url = server.base_url.trim_end_matches('/');
        let client = reqwest::Client::new();
        let token = login(&client, base_url, server).await?;

        let since = since.timestamp();
        let mut scrobbles = vec![];
        loop {
            let start = scrobbles.len();
            let page: Vec<Scrobble> = client
                .get(format!("{base_url}/api/scrobble"))
                .query(&[
                    ("_start", start.to_string()),
                    ("_end", (start + PAGE_SIZE).to_string()),
                    ("_sort", "submission_time".to_string()),
                    ("_order", "DESC".to_string()),
                ])
                .header("x-nd-authorization", format!("Bearer {token}"))
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .context("Failed to fetch scrobbles (the native API needs Navidrome >= 0.64)")?
                .json()
                .await
                .context("Failed to parse scrobbles")?;

            let page_len = page.len();
            let before = scrobbles.len();
            scrobbles.extend(page.into_iter().take_while(|s| s.submission_time >= since));
            if page_len < PAGE_SIZE || scrobbles.len() - before < page_len {
                return Ok(scrobbles);
            }
        }
    }

    const PAGE_SIZE: usize = 1000;

    #[derive(Deserialize)]
    struct LoginResponse {
        token: String,
    }

    async fn login(
        client: &reqwest::Client,
        base_url: &str,
        server: &blackbird_shared::config::Server,
    ) -> anyhow::Result<String> {
        let response: LoginResponse = client
            .post(format!("{base_url}/auth/login"))
            .json(&serde_json::json!({
                "username": server.username,
                "password": server.password,
            }))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .context("Failed to log in to Navidrome's native API")?
            .json()
            .await
            .context("Failed to parse Navidrome login response")?;
        Ok(response.token)
    }
}

#[cfg(test)]
mod tests {
    use paxsite_testing::{TestDir, git};

    use super::*;

    fn track(title: &str) -> Track {
        Track {
            title: title.to_string(),
            artist: None,
            track: None,
            year: None,
            duration: None,
            disc_number: None,
            play_count: None,
            starred: false,
        }
    }

    #[test]
    fn an_untagged_single_takes_its_tracks_name() {
        assert_eq!(album_name(UNKNOWN_ALBUM, &[track("DIVE")]), "DIVE");
    }

    #[test]
    fn an_untagged_album_of_several_tracks_keeps_its_name() {
        let tracks = [track("MAKE A SCENE!"), track("MOVE IT!")];
        assert_eq!(album_name(UNKNOWN_ALBUM, &tracks), UNKNOWN_ALBUM);
    }

    #[test]
    fn a_tagged_album_of_one_track_keeps_its_name() {
        assert_eq!(album_name("EVO EVO", &[track("EVO EVO")]), "EVO EVO");
    }

    #[test]
    fn covers_are_converted_to_jpegs() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(128, 128)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let jpeg = encode_cover(png.get_ref()).unwrap();
        assert_eq!(
            image::guess_format(&jpeg).unwrap(),
            image::ImageFormat::Jpeg
        );
    }

    #[test]
    fn jpegs_are_kept_as_they_are() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(128, 128)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        assert_eq!(encode_cover(jpeg.get_ref()).unwrap(), *jpeg.get_ref());
    }

    #[test]
    fn a_commit_has_the_export_and_nothing_else() {
        let dir = TestDir::new("music-export");
        let root = dir.path();
        let library = Path::new(LIBRARY_PATH);
        let covers = covers_path(library);
        let write = |path: &Path, text: &str| std::fs::write(root.join(path), text).unwrap();
        let output = |arguments: &[&str]| {
            let output = Command::new("git")
                .args(arguments)
                .current_dir(root)
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };

        git(root, &["init", "--quiet"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            git(root, &["config", key, value]);
        }
        std::fs::create_dir_all(root.join(&covers)).unwrap();
        write(library, "old");
        write(&covers.join("old.jpg"), "old");
        write(Path::new("post.md"), "old");
        git(root, &["add", "."]);
        git(root, &["commit", "--quiet", "-m", "Start"]);

        write(library, "new");
        std::fs::remove_file(root.join(covers.join("old.jpg"))).unwrap();
        write(&covers.join("new.jpg"), "a different cover");
        write(Path::new("post.md"), "staged");
        git(root, &["add", "post.md"]);
        commit(root, library).unwrap();

        assert_eq!(
            output(&["show", "--no-renames", "--name-status", "--format=%s"]),
            format!(
                "{COMMIT_MESSAGE}\n\nM\t{}\nA\t{}\nD\t{}\n",
                library.display(),
                covers.join("new.jpg").display(),
                covers.join("old.jpg").display()
            )
        );
        assert_eq!(output(&["status", "--porcelain"]), "M  post.md\n");
    }

    #[test]
    fn covers_are_named_by_a_safe_id() {
        assert_eq!(file_stem("al-1a2b_3c/4d.5e"), "al-1a2b_3c_4d_5e");
    }
}
