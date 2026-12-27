//! Fetching posts and their media into archives.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context;
use jacquard_api::app_bsky::{
    embed::{AspectRatio, record_with_media::ViewMedia},
    feed::{PostView, PostViewEmbed},
    richtext::facet::FacetFeaturesItem,
};
use jacquard_common::{DefaultStr, types::string::UriValue};
use reqwest::blocking::Client;

use super::{
    api,
    archive::{
        BlueskyImage, BlueskyPostData, BlueskyVideo, Facet, FacetFeature, IMAGE_KINDS,
        archive_path, asset_name, ensure_regular_file, exists, parse_archive, store_avatar,
        write_archive, write_asset,
    },
    url::PostUrl,
};
use paxsite_content::ARCHIVE_DIRECTORY;

/// Archives a post in `directory`, that of the documents that embed it, unless it is archived
/// already. Gives the files of the new archive, if there is one. Fails if the existing archive
/// can't be used. All paths are relative to `root`, the site's.
pub fn archive_post(root: &Path, directory: &Path, post: PostUrl) -> anyhow::Result<Vec<PathBuf>> {
    if is_archived(root, directory, post)? {
        return Ok(vec![]);
    }
    let fetch = || {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .context("failed to construct Bluesky HTTP client")?;
        let view = api::get_post(&client, post)?;
        archive(root, directory, post, view, |url, limit| {
            download_image(&client, url, limit)
        })
    };
    fetch().with_context(|| format!("failed to cache Bluesky post {} in {directory:?}", post.url))
}

// --- Private implementation details ---

const MAX_IMAGE_SIZE: u64 = 20 * 1024 * 1024;
const MAX_AVATAR_SIZE: u64 = 5 * 1024 * 1024;

/// An image.
struct Download {
    bytes: Vec<u8>,
    /// For its file.
    extension: &'static str,
}

/// What is attached to a post.
#[derive(Default)]
struct Attached {
    images: Vec<BlueskyImage>,
    video: Option<BlueskyVideo>,
}

fn is_archived(root: &Path, directory: &Path, post: PostUrl) -> anyhow::Result<bool> {
    let path = root.join(archive_path(directory, post));
    if !exists(&path)? {
        return Ok(false);
    }
    ensure_regular_file(&path)?;
    let text = std::fs::read_to_string(&path);
    let text = text.with_context(|| format!("failed to read archive file {path:?}"))?;
    let data = parse_archive(&text, post).with_context(|| format!("in {path:?}"))?;
    for file in data.media(directory) {
        ensure_regular_file(&root.join(file))?;
    }
    Ok(true)
}

/// Archives a post as the API describes it. Its media comes from `download`, which is given a
/// URL and the most bytes that may be there. The post itself is written last, so that there is
/// no archive without all of its media.
fn archive(
    root: &Path,
    directory: &Path,
    post: PostUrl,
    mut view: PostView,
    download: impl Fn(&str, u64) -> anyhow::Result<Download>,
) -> anyhow::Result<Vec<PathBuf>> {
    let archive = create_archive_directory(&root.join(directory), post)?;
    let attached = store_media(view.embed.take(), |url, stem| {
        let file = store_image(&archive, stem, || download(url, MAX_IMAGE_SIZE))?;
        Ok(asset_name(post, &file))
    })?;
    let author = &view.author;
    let avatar = author.avatar.as_ref().map(|url| {
        let Download { bytes, extension } = download(url.as_str(), MAX_AVATAR_SIZE)?;
        store_avatar(root, author.handle.as_str(), &bytes, extension)
    });
    let avatar = avatar
        .transpose()
        .context("failed to cache the author's avatar")?;

    let data = post_data(post, &view, avatar, attached)?;
    let path = archive_path(directory, post);
    write_archive(&root.join(&path), &data)?;
    let mut files = data.media(directory);
    files.push(path);
    Ok(files)
}

fn create_archive_directory(directory: &Path, post: PostUrl) -> anyhow::Result<PathBuf> {
    let mut path = directory.to_owned();
    for component in [ARCHIVE_DIRECTORY, post.rkey] {
        path.push(component);
        match std::fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                anyhow::ensure!(
                    std::fs::symlink_metadata(&path)?.is_dir(),
                    "not an archive directory: {path:?}"
                );
            }
            Err(error) => return Err(error).with_context(|| format!("failed to create {path:?}")),
        }
    }
    Ok(path)
}

/// The images and the video that are attached to a post. `store` is given the URL of an image
/// and a name for it without an extension, and gives the name that it has in the archive.
fn store_media(
    embed: Option<PostViewEmbed>,
    mut store: impl FnMut(&str, &str) -> anyhow::Result<String>,
) -> anyhow::Result<Attached> {
    let media = match embed {
        Some(PostViewEmbed::ImagesView(images)) => ViewMedia::ImagesView(images),
        Some(PostViewEmbed::GalleryView(gallery)) => ViewMedia::GalleryView(gallery),
        Some(PostViewEmbed::VideoView(video)) => ViewMedia::VideoView(video),
        Some(PostViewEmbed::RecordWithMediaView(view)) => view.media,
        // The page shows only the text of a post with anything else.
        _ => return Ok(Attached::default()),
    };
    match media {
        ViewMedia::ImagesView(view) => {
            let images = view.images.into_iter().map(|image| Picture {
                url: image.fullsize,
                alt: image.alt,
                shape: image.aspect_ratio,
            });
            store_images(images, store)
        }
        // What a post with more than four images has.
        ViewMedia::GalleryView(view) => {
            let images = view.items.into_iter().map(|image| Picture {
                url: image.fullsize,
                alt: image.alt,
                shape: Some(image.aspect_ratio),
            });
            store_images(images, store)
        }
        ViewMedia::VideoView(video) => {
            let shape = video.aspect_ratio.as_ref();
            let (width, height) = (shape.and_then(width), shape.and_then(height));
            let alt = video.alt.map(String::from).unwrap_or_default();
            let thumbnail = video.thumbnail.map(|url| {
                let filename = store(url.as_str(), "poster");
                Ok::<_, anyhow::Error>(BlueskyImage {
                    filename: filename.context("failed to cache video thumbnail")?,
                    alt: alt.clone(),
                    width,
                    height,
                })
            });
            let video = BlueskyVideo {
                playlist: video.playlist.as_str().to_string(),
                thumbnail: thumbnail.transpose()?,
                alt,
                width,
                height,
            };
            Ok(Attached {
                video: Some(video),
                ..Default::default()
            })
        }
        _ => Ok(Attached::default()),
    }
}

/// An image that is attached to a post.
struct Picture {
    url: UriValue,
    alt: DefaultStr,
    shape: Option<AspectRatio>,
}

fn store_images(
    images: impl Iterator<Item = Picture>,
    mut store: impl FnMut(&str, &str) -> anyhow::Result<String>,
) -> anyhow::Result<Attached> {
    let images = images.enumerate().map(|(index, image)| {
        let filename = store(image.url.as_str(), &format!("image-{index}"))
            .with_context(|| format!("failed to cache attached image {}", index + 1))?;
        let shape = image.shape.as_ref();
        Ok(BlueskyImage {
            filename,
            alt: image.alt.to_string(),
            width: shape.and_then(width),
            height: shape.and_then(height),
        })
    });
    Ok(Attached {
        images: images.collect::<anyhow::Result<_>>()?,
        video: None,
    })
}

fn width(shape: &AspectRatio) -> Option<u32> {
    shape.width.try_into().ok()
}

fn height(shape: &AspectRatio) -> Option<u32> {
    shape.height.try_into().ok()
}

/// Stores an image as `stem` and its extension, and gives that name. An earlier attempt to
/// archive the post may have left it there already.
fn store_image(
    archive: &Path,
    stem: &str,
    download: impl FnOnce() -> anyhow::Result<Download>,
) -> anyhow::Result<String> {
    for extension in IMAGE_KINDS.map(|kind| kind.extension) {
        let name = format!("{stem}.{extension}");
        let path = archive.join(&name);
        if exists(&path)? {
            ensure_regular_file(&path)?;
            return Ok(name);
        }
    }
    let Download { bytes, extension } = download()?;
    let name = format!("{stem}.{extension}");
    write_asset(&archive.join(&name), &bytes)?;
    Ok(name)
}

/// Fails if the image is larger than `limit` bytes, or not one of [`IMAGE_KINDS`].
fn download_image(client: &Client, url: &str, limit: u64) -> anyhow::Result<Download> {
    let response = client
        .get(url)
        .send()
        .with_context(|| format!("failed to fetch image {url}"))?
        .error_for_status()
        .with_context(|| format!("failed to fetch image {url}"))?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .context("image response has no Content-Type")?
        .to_str()
        .context("invalid image Content-Type")?;
    // Bluesky's video CDN serves some JPEG posters as application/octet-stream.
    let binary = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/octet-stream");
    let declared_extension = (!binary)
        .then(|| image_extension(content_type))
        .transpose()?;
    anyhow::ensure!(
        response.content_length().is_none_or(|len| len <= limit),
        "image at {url} exceeds {limit} bytes"
    );
    let bytes =
        read_image_body(response, limit).with_context(|| format!("failed to read image {url}"))?;
    let extension = match declared_extension {
        Some(extension) => extension,
        None => image_signature_extension(&bytes)?,
    };
    Ok(Download { bytes, extension })
}

fn image_extension(content_type: &str) -> anyhow::Result<&'static str> {
    let mime = content_type.split(';').next().unwrap_or("").trim();
    let kind = IMAGE_KINDS
        .iter()
        .find(|kind| kind.mime.eq_ignore_ascii_case(mime));
    let kind = kind.with_context(|| format!("unsupported image Content-Type: {content_type}"))?;
    Ok(kind.extension)
}

fn image_signature_extension(bytes: &[u8]) -> anyhow::Result<&'static str> {
    let kind = IMAGE_KINDS.iter().find(|kind| (kind.begins)(bytes));
    let kind = kind.context("binary image response has no supported image signature")?;
    Ok(kind.extension)
}

fn read_image_body(reader: impl Read, limit: u64) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= limit, "image exceeds {limit} bytes");
    anyhow::ensure!(!bytes.is_empty(), "image response is empty");
    Ok(bytes)
}

fn post_data(
    post: PostUrl,
    view: &PostView,
    avatar: Option<String>,
    attached: Attached,
) -> anyhow::Result<BlueskyPostData> {
    let record = api::record(view)?;
    let feature = |feature: &FacetFeaturesItem| match feature {
        FacetFeaturesItem::Link(link) => Some(FacetFeature::Link {
            uri: link.uri.as_str().to_string(),
        }),
        FacetFeaturesItem::Mention(mention) => Some(FacetFeature::Mention {
            did: mention.did.to_string(),
        }),
        FacetFeaturesItem::Tag(tag) => Some(FacetFeature::Tag {
            tag: tag.tag.to_string(),
        }),
        FacetFeaturesItem::Unknown(_) => None,
    };
    let facets = record.facets.iter().flatten().map(|facet| {
        Ok(Facet {
            byte_start: facet.index.byte_start.try_into()?,
            byte_end: facet.index.byte_end.try_into()?,
            features: facet.features.iter().filter_map(feature).collect(),
        })
    });
    let count = |count: Option<i64>| count.and_then(|count| count.try_into().ok()).unwrap_or(0);

    Ok(BlueskyPostData {
        url: post.url.to_string(),
        author_display_name: view
            .author
            .display_name
            .as_deref()
            .unwrap_or("")
            .to_string(),
        author_handle: view.author.handle.to_string(),
        author_avatar_filename: avatar,
        text: record.text.to_string(),
        facets: facets.collect::<anyhow::Result<_>>()?,
        created_at: record.created_at.as_str().to_string(),
        like_count: count(view.like_count),
        reply_count: count(view.reply_count),
        repost_count: count(view.repost_count),
        quote_count: count(view.quote_count),
        fetched_at: chrono::Utc::now().to_rfc3339(),
        images: attached.images,
        video: attached.video,
    })
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
mod tests {
    use std::{
        cell::RefCell,
        io::{Cursor, Write},
        net::TcpListener,
        thread,
    };

    use paxsite_testing::TestDir;
    use serde_json::{Value, json};

    use super::*;

    const POST_URL: &str = "https://bsky.app/profile/example.test/post/3test";
    const AVATAR_URL: &str = "https://media.test/avatar";
    const CID: &str = "bafyreibjifzpqj6o6wcq3hejh7y4z4z2vmiklkvykc57tw3pcbx3kxifpm";

    fn post() -> PostUrl<'static> {
        PostUrl::parse(POST_URL).unwrap()
    }

    fn entries(directory: &Path) -> usize {
        std::fs::read_dir(directory).unwrap().count()
    }

    fn image_embed() -> Value {
        json!({
            "$type": "app.bsky.embed.images#view",
            "images": [
                {
                    "thumb": "https://media.test/small.jpg",
                    "fullsize": "https://media.test/full.png",
                    "alt": "An image with descriptive text",
                    "aspectRatio": {"width": 1600, "height": 900}
                },
                {
                    "thumb": "https://media.test/small.gif",
                    "fullsize": "https://media.test/second.gif",
                    "alt": "Second image"
                }
            ]
        })
    }

    fn video_embed() -> Value {
        json!({
            "$type": "app.bsky.embed.video#view",
            "cid": CID,
            "playlist": "https://video.test/stream/playlist.m3u8",
            "thumbnail": "https://media.test/poster.jpg",
            "alt": "Video description",
            "aspectRatio": {"width": 1920, "height": 1080}
        })
    }

    fn wrapped_embed(media: Value) -> Value {
        json!({
            "$type": "app.bsky.embed.recordWithMedia#view",
            "media": media,
            "record": {
                "$type": "app.bsky.embed.record#view",
                "record": {"$type": "app.bsky.embed.future#view", "text": "ignored"}
            }
        })
    }

    fn post_view(embed: Value) -> PostView {
        serde_json::from_value(json!({
            "uri": "at://did:plc:test/app.bsky.feed.post/3test",
            "cid": CID,
            "indexedAt": "2025-02-01T00:00:01Z",
            "author": {
                "did": "did:plc:test",
                "handle": "example.test",
                "displayName": "An author",
                "avatar": AVATAR_URL
            },
            "record": {
                "$type": "app.bsky.feed.post",
                "text": "Some text",
                "createdAt": "2025-02-01T00:00:00Z"
            },
            "likeCount": 999,
            "embed": embed
        }))
        .unwrap()
    }

    fn serve_once(response: String) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/image", listener.local_addr().unwrap());
        let thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while stream.read_exact(&mut byte).is_ok() {
                request.push(byte[0]);
                if request.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let _ = stream.write_all(response.as_bytes());
        });
        (url, thread)
    }

    fn test_client() -> Client {
        Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }

    /// Stores the image at `url`, of at most ten bytes.
    fn fetch(url: &str, archive: &Path) -> anyhow::Result<String> {
        store_image(archive, "image-0", || {
            download_image(&test_client(), url, 10)
        })
    }

    #[test]
    fn direct_and_wrapped_images_preserve_metadata_and_fetch_fullsize() {
        for embed in [image_embed(), wrapped_embed(image_embed())] {
            let mut fetched = Vec::new();
            let Attached { images, video } = store_media(post_view(embed).embed, |url, stem| {
                fetched.push(url.to_owned());
                Ok(asset_name(post(), &format!("{stem}.png")))
            })
            .unwrap();
            assert_eq!(
                fetched,
                [
                    "https://media.test/full.png",
                    "https://media.test/second.gif"
                ]
            );
            assert_eq!(images.len(), 2);
            assert_eq!(
                images[0],
                BlueskyImage {
                    filename: "_bluesky/3test/image-0.png".into(),
                    alt: "An image with descriptive text".into(),
                    width: Some(1600),
                    height: Some(900)
                }
            );
            assert_eq!(images[1].alt, "Second image");
            assert_eq!(images[1].width, None);
            assert_eq!(images[1].height, None);
            assert!(video.is_none());
        }
    }

    /// Bluesky has another kind of embed for more than four images.
    #[test]
    fn a_gallery_is_archived_as_images() {
        let image = |n: usize| {
            json!({
                "thumbnail": format!("https://media.test/small-{n}.jpg"),
                "fullsize": format!("https://media.test/full-{n}.jpg"),
                "alt": format!("Image {n}"),
                "aspectRatio": {"width": 1000 + n, "height": 500}
            })
        };
        let gallery = json!({
            "$type": "app.bsky.embed.gallery#view",
            "items": (0..12).map(image).collect::<Vec<_>>(),
        });
        for embed in [gallery.clone(), wrapped_embed(gallery)] {
            let mut fetched = Vec::new();
            let Attached { images, video } = store_media(post_view(embed).embed, |url, stem| {
                fetched.push(url.to_owned());
                Ok(asset_name(post(), &format!("{stem}.jpg")))
            })
            .unwrap();
            assert!(video.is_none());
            assert_eq!(images.len(), 12);
            assert_eq!(fetched[11], "https://media.test/full-11.jpg");
            assert_eq!(
                images[11],
                BlueskyImage {
                    filename: "_bluesky/3test/image-11.jpg".into(),
                    alt: "Image 11".into(),
                    width: Some(1011),
                    height: Some(500)
                }
            );
        }
    }

    #[test]
    fn direct_and_wrapped_videos_fetch_only_thumbnail() {
        for embed in [video_embed(), wrapped_embed(video_embed())] {
            let mut fetched = Vec::new();
            let Attached { images, video } = store_media(post_view(embed).embed, |url, stem| {
                assert_eq!(stem, "poster");
                fetched.push(url.to_owned());
                Ok(asset_name(post(), "poster.jpg"))
            })
            .unwrap();
            assert_eq!(fetched, ["https://media.test/poster.jpg"]);
            assert!(images.is_empty());
            let video = video.unwrap();
            assert_eq!(video.playlist, "https://video.test/stream/playlist.m3u8");
            assert_eq!(video.alt, "Video description");
            assert_eq!((video.width, video.height), (Some(1920), Some(1080)));
            let thumbnail = video.thumbnail.unwrap();
            assert_eq!(thumbnail.filename, "_bluesky/3test/poster.jpg");
            assert_eq!(thumbnail.alt, "Video description");
            assert_eq!(
                (thumbnail.width, thumbnail.height),
                (Some(1920), Some(1080))
            );
        }
    }

    #[test]
    fn video_without_thumbnail_or_optional_metadata_never_fetches() {
        let embed = json!({
            "$type": "app.bsky.embed.video#view",
            "cid": CID,
            "playlist": "https://video.test/playlist.m3u8"
        });
        let Attached { video, .. } = store_media(post_view(embed).embed, |_, _| {
            panic!("playlist must not be downloaded")
        })
        .unwrap();
        let video = video.unwrap();
        assert!(video.thumbnail.is_none());
        assert!(video.alt.is_empty());
        assert_eq!((video.width, video.height), (None, None));
    }

    #[test]
    fn unknown_and_quote_embeds_are_ignored() {
        for embed in [
            Value::Null,
            json!({"$type": "app.bsky.embed.future#view", "unknown": {"nested": true}}),
            json!({"$type": "app.bsky.embed.record#view", "record": image_embed()}),
            wrapped_embed(json!({"$type": "app.bsky.embed.future#view"})),
        ] {
            let Attached { images, video } = store_media(post_view(embed).embed, |_, _| {
                panic!("unknown and quoted embeds must not fetch assets")
            })
            .unwrap();
            assert!(images.is_empty());
            assert!(video.is_none());
        }
    }

    #[test]
    fn an_archive_has_what_the_author_wrote() {
        let mut view = serde_json::to_value(post_view(Value::Null)).unwrap();
        let feature = |kind: &str, name: &str, value: &str| {
            let kind = format!("app.bsky.richtext.facet#{kind}");
            json!({"$type": kind, name: value})
        };
        view["record"]["facets"] = json!([{
            "index": {"byteStart": 5, "byteEnd": 9},
            "features": [
                feature("link", "uri", "https://example.test/a?b=c"),
                feature("mention", "did", "did:plc:other"),
                feature("tag", "tag", "tag"),
                feature("future", "is", "ignored"),
            ],
        }]);
        let view = serde_json::from_value(view).unwrap();
        let data = post_data(post(), &view, None, Attached::default()).unwrap();
        assert_eq!(data.author_display_name, "An author");
        assert_eq!(data.author_handle, "example.test");
        assert_eq!(data.text, "Some text");
        // As it is written, since the page shows it.
        assert_eq!(data.created_at, "2025-02-01T00:00:00Z");
        assert_eq!((data.like_count, data.reply_count), (999, 0));
        let features = vec![
            FacetFeature::Link {
                uri: "https://example.test/a?b=c".into(),
            },
            FacetFeature::Mention {
                did: "did:plc:other".into(),
            },
            FacetFeature::Tag { tag: "tag".into() },
        ];
        let facet = Facet {
            byte_start: 5,
            byte_end: 9,
            features,
        };
        assert_eq!(data.facets, [facet]);
    }

    /// Two directories that embed a post each have an archive of it, and share the avatar.
    #[test]
    fn each_directory_has_its_own_archive() {
        let root = TestDir::new("bluesky");
        let root = root.path();
        for (directory, embed, assets) in [
            (
                "content/one",
                image_embed(),
                &["image-0.webp", "image-1.webp"][..],
            ),
            (
                "content/two",
                wrapped_embed(video_embed()),
                &["poster.webp"][..],
            ),
        ] {
            let directory = Path::new(directory);
            std::fs::create_dir_all(root.join(directory)).unwrap();
            assert!(!is_archived(root, directory, post()).unwrap());
            let files = archive(root, directory, post(), post_view(embed), |url, _| {
                Ok(Download {
                    bytes: url.as_bytes().to_vec(),
                    extension: "webp",
                })
            });
            let files = files.unwrap();
            let is_there = |file: &PathBuf| root.join(file).is_file();
            assert!(files.iter().all(is_there), "{files:?}");
            for asset in assets.iter().chain(&["post.json"]) {
                let file = directory.join("_bluesky/3test").join(asset);
                assert!(files.contains(&file), "{asset}");
            }
            // The other two are the archive and the avatar.
            assert_eq!(files.len(), assets.len() + 2);
            let directory_on_disk = root.join(directory);
            assert_eq!(entries(&directory_on_disk), 1);
            let archive = directory_on_disk.join("_bluesky/3test");
            assert_eq!(entries(&archive), assets.len() + 1);

            // Nothing is fetched for a post that is archived.
            assert_eq!(
                archive_post(root, directory, post()).unwrap(),
                [""; 0].map(PathBuf::from)
            );
        }
        assert_eq!(entries(&root.join("content/_bluesky/avatars")), 1);
    }

    #[test]
    fn an_archive_without_its_media_is_an_error() {
        let site = TestDir::new("bluesky");
        let (root, directory) = (site.path(), Path::new("content"));
        std::fs::create_dir(root.join(directory)).unwrap();
        let files = archive(root, directory, post(), post_view(image_embed()), |_, _| {
            Ok(Download {
                bytes: b"image".to_vec(),
                extension: "png",
            })
        });
        for file in files.unwrap() {
            let file = root.join(file);
            let bytes = std::fs::read(&file).unwrap();
            std::fs::remove_file(&file).unwrap();
            if file.extension().unwrap() != "json" {
                assert!(archive_post(root, directory, post()).is_err(), "{file:?}");
            }
            std::fs::write(&file, bytes).unwrap();
        }
        assert!(is_archived(root, directory, post()).unwrap());
    }

    /// An archive is never fetched again, so it would lack them for good.
    #[test]
    fn a_post_is_not_archived_without_all_of_its_media() {
        for failing in ["https://media.test/second.gif", AVATAR_URL] {
            let site = TestDir::new("bluesky");
            let (root, directory) = (site.path(), Path::new("content"));
            std::fs::create_dir(root.join(directory)).unwrap();
            let asked = RefCell::new(vec![]);
            let attempt = |failing: &str| {
                asked.borrow_mut().clear();
                archive(
                    root,
                    directory,
                    post(),
                    post_view(image_embed()),
                    |url, _| {
                        asked.borrow_mut().push(url.to_string());
                        anyhow::ensure!(url != failing, "it is unavailable");
                        Ok(Download {
                            bytes: b"image".to_vec(),
                            extension: "png",
                        })
                    },
                )
            };
            let error = format!("{:#}", attempt(failing).unwrap_err());
            assert!(error.ends_with("it is unavailable"), "{error}");
            assert!(!is_archived(root, directory, post()).unwrap());
            // What was stored is not fetched again.
            attempt("").unwrap();
            assert!(!asked.borrow().iter().any(|url| url.ends_with("full.png")));
            assert!(is_archived(root, directory, post()).unwrap());
        }
    }

    #[test]
    fn bounded_reader_checks_actual_size_and_empty_body() {
        assert_eq!(read_image_body(Cursor::new(b"1234"), 4).unwrap(), b"1234");
        assert!(read_image_body(Cursor::new(b"12345"), 4).is_err());
        assert!(read_image_body(Cursor::new(b""), 4).is_err());
        struct CountReads(usize);
        impl Read for CountReads {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0 += buf.len();
                buf.fill(0);
                Ok(buf.len())
            }
        }
        let mut reader = CountReads(0);
        assert!(read_image_body(&mut reader, 4).is_err());
        assert_eq!(reader.0, 5);
    }

    #[test]
    fn image_mime_allowlist_accepts_parameters_and_rejects_other_types() {
        for (mime, ext) in [
            ("image/jpeg", "jpg"),
            ("image/png; charset=binary", "png"),
            ("IMAGE/WEBP ; parameter=value", "webp"),
            ("image/gif", "gif"),
        ] {
            assert_eq!(image_extension(mime).unwrap(), ext);
        }
        for mime in [
            "text/html",
            "image/svg+xml",
            "video/mp4",
            "",
            "application/octet-stream",
        ] {
            assert!(image_extension(mime).is_err(), "{mime}");
        }
    }

    #[test]
    fn binary_responses_require_a_supported_image_signature() {
        for (bytes, extension) in [
            (&b"\xff\xd8\xff\xe0"[..], "jpg"),
            (&b"\x89PNG\r\n\x1a\n"[..], "png"),
            (&b"GIF87a"[..], "gif"),
            (&b"GIF89a"[..], "gif"),
            (&b"RIFF1234WEBP"[..], "webp"),
        ] {
            assert_eq!(image_signature_extension(bytes).unwrap(), extension);
        }
        for bytes in [
            &b"<svg>"[..],
            &b"0000ftypmp42"[..],
            &b"RIFF1234WAVE"[..],
            &b""[..],
        ] {
            assert!(image_signature_extension(bytes).is_err());
        }

        let dir = TestDir::new("bluesky");
        let (url, server) = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 6\r\nConnection: close\r\n\r\nGIF89a".into(),
        );
        let filename = fetch(&url, dir.path()).unwrap();
        server.join().unwrap();
        assert_eq!(filename, "image-0.gif");
        assert_eq!(std::fs::read(dir.path().join(filename)).unwrap(), b"GIF89a");
    }

    #[test]
    fn image_fetch_saves_mime_extension_and_reuses_existing_asset_without_network() {
        let dir = TestDir::new("bluesky");
        let (url, server) = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Type: image/png; charset=binary\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata".into(),
        );
        let filename = fetch(&url, dir.path()).unwrap();
        server.join().unwrap();
        assert_eq!(filename, "image-0.png");
        assert_eq!(std::fs::read(dir.path().join(&filename)).unwrap(), b"data");
        let filename = fetch("not a URL", dir.path()).unwrap();
        assert_eq!(std::fs::read(dir.path().join(filename)).unwrap(), b"data");
    }

    #[test]
    fn image_fetch_rejects_invalid_or_oversized_responses_without_files() {
        for response in [
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 11\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nConnection: close\r\n\r\n12345678901",
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops",
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops",
            "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata",
        ] {
            let dir = TestDir::new("bluesky");
            let (url, server) = serve_once(response.into());
            assert!(fetch(&url, dir.path()).is_err());
            server.join().unwrap();
            assert_eq!(entries(dir.path()), 0);
        }
    }
}
