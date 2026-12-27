//! What Bluesky's public API says about a post.

use anyhow::Context;
use reqwest::blocking::Client;
use serde::Deserialize;

use super::url::PostUrl;

pub fn get_post(client: &Client, post: PostUrl) -> anyhow::Result<PostView> {
    #[derive(Deserialize)]
    struct Response {
        posts: Vec<PostView>,
    }

    let did = resolve_handle(client, post.author)?;
    let at_uri = format!("at://{did}/app.bsky.feed.post/{}", post.rkey);
    let url = post.url;
    let response: Response = client
        .get(format!("{PUBLIC_API}/app.bsky.feed.getPosts"))
        .query(&[("uris", at_uri)])
        .send()
        .with_context(|| format!("failed to fetch post {url}"))?
        .error_for_status()?
        .json()?;
    let post = response.posts.into_iter().next();
    post.with_context(|| format!("no post returned for {url}"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostView {
    pub author: Author,
    pub record: Record,
    pub like_count: Option<u64>,
    pub reply_count: Option<u64>,
    pub repost_count: Option<u64>,
    pub quote_count: Option<u64>,
    pub embed: Option<Embed>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub handle: String,
    pub display_name: Option<String>,
    pub avatar: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub text: String,
    pub created_at: String,
    pub facets: Option<Vec<Facet>>,
}

#[derive(Deserialize)]
pub struct Facet {
    pub index: FacetIndex,
    pub features: Vec<FacetFeature>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FacetIndex {
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Deserialize)]
#[serde(tag = "$type")]
pub enum FacetFeature {
    #[serde(rename = "app.bsky.richtext.facet#link")]
    Link { uri: String },
    #[serde(rename = "app.bsky.richtext.facet#mention")]
    Mention { did: String },
    #[serde(rename = "app.bsky.richtext.facet#tag")]
    Tag { tag: String },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(tag = "$type")]
pub enum Embed {
    #[serde(rename = "app.bsky.embed.images#view")]
    Images { images: Vec<Image> },
    #[serde(rename = "app.bsky.embed.video#view")]
    Video(Video),
    #[serde(rename = "app.bsky.embed.recordWithMedia#view")]
    RecordWithMedia { media: Media },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(tag = "$type")]
pub enum Media {
    #[serde(rename = "app.bsky.embed.images#view")]
    Images { images: Vec<Image> },
    #[serde(rename = "app.bsky.embed.video#view")]
    Video(Video),
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub fullsize: String,
    #[serde(default)]
    pub alt: String,
    pub aspect_ratio: Option<AspectRatio>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Video {
    pub playlist: String,
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub alt: String,
    pub aspect_ratio: Option<AspectRatio>,
}

#[derive(Clone, Copy, Deserialize)]
pub struct AspectRatio {
    pub width: u32,
    pub height: u32,
}

// --- Private implementation details ---

const PUBLIC_API: &str = "https://public.api.bsky.app/xrpc";

/// Resolves a handle to a DID. The address of a post can also have the DID itself.
fn resolve_handle(client: &Client, handle: &str) -> anyhow::Result<String> {
    if handle.starts_with("did:") {
        return Ok(handle.to_string());
    }
    #[derive(Deserialize)]
    struct Response {
        did: String,
    }

    let response: Response = client
        .get(format!("{PUBLIC_API}/com.atproto.identity.resolveHandle"))
        .query(&[("handle", handle)])
        .send()
        .with_context(|| format!("failed to resolve handle {handle}"))?
        .error_for_status()?
        .json()?;
    Ok(response.did)
}
