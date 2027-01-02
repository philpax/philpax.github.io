//! The archive of a post: what is in it, where its files are, and writing them.

use std::{
    fs::OpenOptions,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::Context;
use paxsite_content::{ARCHIVE_DIRECTORY, CONTENT_DIR};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::url::PostUrl;

/// A post as it was when it was archived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueskyPostData {
    pub url: String,
    pub author_display_name: String,
    pub author_handle: String,
    /// The URL of the author's picture on the site. Every post by them shares it.
    pub author_avatar_filename: Option<String>,
    pub text: String,
    pub facets: Vec<Facet>,
    pub created_at: String,
    pub like_count: u64,
    pub reply_count: u64,
    pub repost_count: u64,
    pub quote_count: u64,
    pub fetched_at: String,
    pub images: Vec<BlueskyImage>,
    pub video: Option<BlueskyVideo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueskyImage {
    /// The root-relative URL of the image.
    pub filename: String,
    pub alt: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueskyVideo {
    /// The remote playlist is streamed by the browser and is never downloaded.
    pub playlist: String,
    pub thumbnail: Option<BlueskyImage>,
    pub alt: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facet {
    pub byte_start: usize,
    pub byte_end: usize,
    pub features: Vec<FacetFeature>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FacetFeature {
    Link { uri: String },
    Mention { did: String },
    Tag { tag: String },
}

impl BlueskyPostData {
    /// The root-relative URLs of the post's images and video poster.
    pub fn local_asset_filenames(&self) -> impl Iterator<Item = &str> {
        let poster = self
            .video
            .iter()
            .filter_map(|video| video.thumbnail.as_ref());
        let images = self.images.iter().chain(poster);
        images.map(|image| image.filename.as_str())
    }

    /// The author's picture, from the root of the content and of the site alike.
    pub fn avatar_path(&self) -> Option<&Path> {
        let url = self.author_avatar_filename.as_deref()?;
        Some(Path::new(url.strip_prefix('/').unwrap_or(url)))
    }

    /// The post's images, video poster, and avatar, as repository-relative paths under `content/`.
    pub fn media(&self) -> Vec<PathBuf> {
        self.local_asset_filenames()
            .chain(self.author_avatar_filename.as_deref())
            .map(content_path)
            .collect()
    }
}

/// The repository-relative path of the post's archive.
pub fn archive_path(post: PostUrl) -> PathBuf {
    content_path(&asset_name(post, "post.json"))
}

/// Checks the post URL and confines image paths to the post and avatar directories.
/// Does not check that the files exist.
pub fn parse_archive(text: &str, post: PostUrl) -> anyhow::Result<BlueskyPostData> {
    let data: BlueskyPostData = serde_json::from_str(text).context("can't read its archive")?;
    anyhow::ensure!(
        data.url == post.url,
        "its archive is for a different Bluesky URL: {}",
        data.url
    );
    let own = asset_name(post, "");
    let is_own = data
        .local_asset_filenames()
        .all(|name| name.strip_prefix(&own).is_some_and(is_image_name));
    let avatars = format!("/{AVATAR_DIRECTORY}/");
    let avatar = data.author_avatar_filename.as_deref();
    anyhow::ensure!(
        is_own && avatar.is_none_or(|name| name.strip_prefix(&avatars).is_some_and(is_image_name)),
        "its archive names a file somewhere else"
    );
    Ok(data)
}

pub(super) struct ImageKind {
    pub extension: &'static str,
    pub mime: &'static str,
    /// Whether this is the start of a file of this kind.
    pub begins: fn(&[u8]) -> bool,
}

/// All that can be downloaded, and that an archive can name.
pub(super) const IMAGE_KINDS: [ImageKind; 4] = [
    ImageKind {
        extension: "jpg",
        mime: "image/jpeg",
        begins: |bytes| bytes.starts_with(&[0xff, 0xd8, 0xff]),
    },
    ImageKind {
        extension: "png",
        mime: "image/png",
        begins: |bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
    },
    ImageKind {
        extension: "webp",
        mime: "image/webp",
        begins: |bytes| bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
    },
    ImageKind {
        extension: "gif",
        mime: "image/gif",
        begins: |bytes| bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
    },
];

pub(super) fn asset_name(post: PostUrl, file: &str) -> String {
    format!(
        "/{ARCHIVE_DIRECTORY}/posts/{}/{}/{file}",
        post.author, post.rkey
    )
}

/// Stores an author's picture in the site at `root`, and gives its URL. The name is a hash of what
/// is in it, so equal ones share a file, and an old one stays for the posts that were archived with
/// it.
pub(super) fn store_avatar(
    root: &Path,
    handle: &str,
    bytes: &[u8],
    extension: &str,
) -> anyhow::Result<String> {
    let hash: String = Sha256::digest(bytes)[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let is_safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let handle = handle.replace(|c| !is_safe(c), "_");
    let name = format!("{AVATAR_DIRECTORY}/{handle}-{hash}.{extension}");
    let content = root.join(CONTENT_DIR);
    let path = content.join(&name);
    std::fs::create_dir_all(content.join(AVATAR_DIRECTORY))?;
    // Other bytes under this name are a partial or corrupt write. Replace them, rather than
    // failing every post by this author.
    if exists(&path)? && read_regular_file(&path)? != bytes {
        std::fs::remove_file(&path).with_context(|| format!("failed to remove {path:?}"))?;
    }
    write_asset(&path, bytes)?;
    Ok(format!("/{name}"))
}

/// Writes a file. Fails if there is one already with other contents.
pub(super) fn write_asset(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                drop(file);
                let _ = std::fs::remove_file(path);
                return Err(error).with_context(|| format!("failed to write image {path:?}"));
            }
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            anyhow::ensure!(
                read_regular_file(path)? == bytes,
                "conflicting archive asset {path:?}"
            );
        }
        Err(error) => {
            return Err(error).with_context(|| format!("failed to create image {path:?}"));
        }
    }
    Ok(())
}

/// Writes an archive in one step, so that there is never half of one: it is committed, and a
/// post can't be fetched again as it was.
pub(super) fn write_archive(path: &Path, data: &BlueskyPostData) -> anyhow::Result<()> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
    let json = serde_json::to_vec_pretty(data)?;
    let (temporary_path, mut file) = loop {
        let temporary_path = path.with_extension(format!(
            "json.{}-{}.tmp",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_path)
        {
            Ok(file) => break (temporary_path, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("failed to create temporary archive {temporary_path:?}")
                });
            }
        }
    };
    let result = (|| {
        file.write_all(&json)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary_path, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary_path);
    }
    result.with_context(|| format!("failed to write archive {path:?}"))
}

/// Whether anything is at `path`, even a link that leads nowhere.
pub(super) fn exists(path: &Path) -> anyhow::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("failed to inspect {path:?}")),
    }
}

/// Fails unless there is a file at `path`. A symlink to one doesn't count.
pub(super) fn ensure_regular_file(path: &Path) -> anyhow::Result<()> {
    let metadata = std::fs::symlink_metadata(path);
    let metadata = metadata.with_context(|| format!("failed to inspect {path:?}"))?;
    anyhow::ensure!(metadata.is_file(), "not a regular archive file: {path:?}");
    Ok(())
}

// --- Private implementation details ---

/// The pictures of authors, from the root of the content and of the site alike.
const AVATAR_DIRECTORY: &str = "_bluesky/avatars";

fn content_path(url: &str) -> PathBuf {
    Path::new(CONTENT_DIR).join(url.trim_start_matches('/'))
}

/// Whether `name` is the name of an image file, without any directory.
fn is_image_name(name: &str) -> bool {
    let is_safe = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'~');
    name.bytes().all(is_safe)
        && name.rsplit_once('.').is_some_and(|(stem, extension)| {
            !matches!(stem, "" | "." | "..")
                && IMAGE_KINDS.iter().any(|kind| kind.extension == extension)
        })
}

fn read_regular_file(path: &Path) -> anyhow::Result<Vec<u8>> {
    ensure_regular_file(path)?;
    std::fs::read(path).with_context(|| format!("failed to read archive file {path:?}"))
}

#[cfg(test)]
mod tests {
    use paxsite_content::testing::TestContent;
    use paxsite_testing::TestDir;

    use super::*;

    const POST_URL: &str = "https://bsky.app/profile/example.test/post/3test";
    const AVATAR: &str = "/_bluesky/avatars/example.test-0123456789abcdef.jpg";

    fn post() -> PostUrl<'static> {
        PostUrl::parse(POST_URL).unwrap()
    }

    fn image(filename: &str) -> BlueskyImage {
        BlueskyImage {
            filename: filename.into(),
            alt: "Alt".into(),
            width: Some(12),
            height: None,
        }
    }

    /// A post with two images and a video.
    fn archived() -> BlueskyPostData {
        BlueskyPostData {
            url: POST_URL.into(),
            author_display_name: "Archived author".into(),
            author_handle: "example.test".into(),
            author_avatar_filename: Some(AVATAR.into()),
            text: "Archived post text".into(),
            facets: vec![Facet {
                byte_start: 0,
                byte_end: 8,
                features: vec![FacetFeature::Link {
                    uri: "https://example.test/archived".into(),
                }],
            }],
            created_at: "2025-01-01T00:00:00Z".into(),
            like_count: 7,
            reply_count: 3,
            repost_count: 2,
            quote_count: 1,
            fetched_at: "2025-01-02T00:00:00Z".into(),
            images: vec![
                image("/_bluesky/posts/example.test/3test/image-0.png"),
                image("/_bluesky/posts/example.test/3test/image-1.png"),
            ],
            video: Some(BlueskyVideo {
                playlist: "https://video.test/stream/playlist.m3u8".into(),
                thumbnail: Some(image("/_bluesky/posts/example.test/3test/poster.jpg")),
                alt: String::new(),
                width: None,
                height: None,
            }),
        }
    }

    fn parse(data: &BlueskyPostData) -> anyhow::Result<BlueskyPostData> {
        parse_archive(&serde_json::to_string(data).unwrap(), post())
    }

    #[test]
    fn the_archive_path_preserves_the_url_author() {
        assert_eq!(
            archive_path(post()),
            Path::new("content/_bluesky/posts/example.test/3test/post.json")
        );
        let did = PostUrl::parse("https://bsky.app/profile/did:plc:test/post/3test").unwrap();
        assert_eq!(
            archive_path(did),
            Path::new("content/_bluesky/posts/did:plc:test/3test/post.json")
        );
        assert_eq!(
            asset_name(did, "image-0.png"),
            "/_bluesky/posts/did:plc:test/3test/image-0.png"
        );
    }

    #[test]
    fn media_lists_repository_paths_for_images_the_poster_and_the_avatar() {
        let mut data = archived();
        let assets = [
            "/_bluesky/posts/example.test/3test/image-0.png",
            "/_bluesky/posts/example.test/3test/image-1.png",
            "/_bluesky/posts/example.test/3test/poster.jpg",
        ];
        assert_eq!(data.local_asset_filenames().collect::<Vec<_>>(), assets);
        assert_eq!(
            data.media(),
            [assets[0], assets[1], assets[2], AVATAR]
                .map(|url| PathBuf::from(format!("content{url}")))
        );

        data.images.clear();
        data.video.as_mut().unwrap().thumbnail = None;
        assert_eq!(data.media(), [PathBuf::from(format!("content{AVATAR}"))]);
    }

    #[tokio::test]
    async fn queries_find_the_shared_archive_and_report_missing_media() {
        use super::super::{Embed, bluesky_post, missing_media};

        let site = TestContent::of(&[]);
        let post_query = || bluesky_post(POST_URL);
        let media_query = || missing_media(POST_URL);
        assert_eq!(site.get(post_query()).await, Embed::Missing);
        assert!(site.get(media_query()).await.is_empty());

        let data = archived();
        let path = archive_path(post());
        site.save(
            path.to_str().unwrap(),
            serde_json::to_string(&data).unwrap(),
        );
        assert_eq!(
            site.get(post_query()).await,
            Embed::Archived(Box::new(data.clone()))
        );
        let media = data.media();
        assert_eq!(site.get(media_query()).await, media);
        site.save(media[0].to_str().unwrap(), b"image");
        assert_eq!(site.get(media_query()).await, media[1..]);
    }

    #[test]
    fn an_archive_reads_back_and_may_say_more() {
        let data = archived();
        let mut json = serde_json::to_value(&data).unwrap();
        // Archives have this key from a time when some of them had no media.
        json["media_version"] = 1.into();
        assert_eq!(parse_archive(&json.to_string(), post()).unwrap(), data);
        // An archive that lacks its media must not pass for a post without any.
        json.as_object_mut().unwrap().remove("images");
        let error = parse_archive(&json.to_string(), post()).unwrap_err();
        assert!(format!("{error:#}").starts_with("can't read its archive: missing field `images`"));
    }

    #[test]
    fn an_archive_must_belong_to_the_requested_post() {
        let mut data = archived();
        for url in [
            "https://bsky.app/profile/other.test/post/3test",
            "https://bsky.app/profile/example.test/post/other",
        ] {
            data.url = url.into();
            let error = parse(&data).unwrap_err();
            assert!(
                error.to_string().contains("different Bluesky URL"),
                "{error}"
            );
        }
    }

    #[test]
    fn an_archive_names_only_images_of_its_own() {
        let mut data = archived();
        for name in [
            "../outside.png",
            "/tmp/outside.png",
            "C:\\outside.png",
            "nested/image.png",
            "image.svg",
            "image.mp4",
            "image.PNG",
            "_bluesky/other/image.png",
            "/_bluesky/avatars/../image.png",
            "/_bluesky/avatars/.png",
        ] {
            data.author_avatar_filename = Some(name.into());
            assert!(parse(&data).is_err(), "{name}");
        }
        data.author_avatar_filename = None;
        parse(&data).unwrap();
        for name in [
            "image-0.png",
            "_bluesky/posts/example.test/3test/image-0.png",
            "/_bluesky/posts/other.test/3test/image-0.png",
            "/_bluesky/posts/example.test/3other/image-0.png",
            "/_bluesky/posts/example.test/3test/../3other/image-0.png",
            "/_bluesky/posts/example.test/3test/%2e%2e/image-0.png",
            "/_bluesky/posts/example.test/3test/inner\\image-0.png",
            "/_bluesky/posts/example.test/3test/post.json",
        ] {
            data.images[0].filename = name.into();
            assert!(parse(&data).is_err(), "{name}");
        }
        data.images.clear();
        data.video.as_mut().unwrap().thumbnail = Some(image(AVATAR));
        assert!(parse(&data).is_err());
    }

    #[test]
    fn shared_avatars_dedupe_by_content_and_keep_old_versions() {
        let dir = TestDir::new("bluesky");
        let store = |bytes| store_avatar(dir.path(), "example.test", bytes, "webp").unwrap();
        let content = dir.path().join(CONTENT_DIR);
        let read = |url: &str| std::fs::read(content.join(&url[1..])).unwrap();
        let original = store(b"original");
        let changed = store(b"changed");
        assert_eq!(store(b"original"), original);
        assert_ne!(original, changed);
        assert_eq!(read(&original), b"original");
        assert_eq!(read(&changed), b"changed");
        let directory = content.join(AVATAR_DIRECTORY);
        assert_eq!(std::fs::read_dir(directory).unwrap().count(), 2);

        // Only half of it was written.
        std::fs::write(content.join(&original[1..]), b"orig").unwrap();
        assert_eq!(store(b"original"), original);
        assert_eq!(read(&original), b"original");
    }

    #[test]
    fn cache_replacement_is_complete_and_failed_replacement_cleans_up() {
        let dir = TestDir::new("bluesky");
        let count = || std::fs::read_dir(dir.path()).unwrap().count();
        let path = dir.path().join("post.json");
        std::fs::write(&path, "archived cache").unwrap();
        let data = archived();
        write_archive(&path, &data).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(parse_archive(&saved, post()).unwrap(), data);
        assert_eq!(count(), 1);

        let blocked = dir.path().join("blocked.json");
        std::fs::create_dir(&blocked).unwrap();
        assert!(write_archive(&blocked, &data).is_err());
        assert!(blocked.is_dir());
        assert_eq!(count(), 2);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }
}
