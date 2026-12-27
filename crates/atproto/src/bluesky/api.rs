//! Asks Bluesky's public API about a post.

use anyhow::Context;
use jacquard_api::{
    app_bsky::feed::{PostView, get_posts::GetPosts, post::Post},
    com_atproto::identity::resolve_handle::ResolveHandle,
};
use jacquard_common::{
    DefaultStr,
    deps::fluent_uri::Uri,
    types::{aturi::AtUri, did::Did, handle::Handle, value::from_data},
    xrpc::{CallOptions, XrpcRequest, XrpcResp, build_http_request, process_response},
};
use reqwest::blocking::Client;
use serde::{Serialize, de::DeserializeOwned};

use super::url::PostUrl;

pub fn get_post(client: &Client, post: PostUrl) -> anyhow::Result<PostView> {
    let url = post.url;
    let did = resolve_handle(client, post.author)?;
    let uri = AtUri::new_owned(format!("at://{did}/app.bsky.feed.post/{}", post.rkey))?;
    let request = GetPosts::new().uris(vec![uri]).build();
    let found = send(client, &request).with_context(|| format!("failed to fetch post {url}"))?;
    let post = found.posts.into_iter().next();
    post.with_context(|| format!("no post returned for {url}"))
}

/// What the author wrote. The API leaves open what kind of record it is.
pub fn record(view: &PostView) -> anyhow::Result<Post> {
    from_data(&view.record).context("can't read the record of the post")
}

// --- Private implementation details ---

const PUBLIC_API: &str = "https://public.api.bsky.app";

/// Resolves a handle to a DID. The address of a post can also have the DID itself.
fn resolve_handle(client: &Client, handle: &str) -> anyhow::Result<Did> {
    if handle.starts_with("did:") {
        return Ok(Did::new_owned(handle)?);
    }
    let request = ResolveHandle::new()
        .handle(Handle::new_owned(handle)?)
        .build();
    let resolved = send(client, &request);
    let resolved = resolved.with_context(|| format!("failed to resolve handle {handle}"))?;
    Ok(resolved.did)
}

/// Sends a request with the client that also downloads the images. That one waits for each answer,
/// while those of `jacquard` are async.
fn send<R>(
    client: &Client,
    request: &R,
) -> anyhow::Result<<R::Response as XrpcResp>::Output<DefaultStr>>
where
    R: XrpcRequest + Serialize,
    <R::Response as XrpcResp>::Output<DefaultStr>: DeserializeOwned,
{
    let request = build_http_request(&Uri::parse(PUBLIC_API)?, request, &CallOptions::default())?;
    let response = client.execute(request.try_into()?)?;
    let status = response.status();
    let mut answer = http::Response::new(response.bytes()?.to_vec());
    *answer.status_mut() = status;
    let output = process_response::<R::Response>(answer)?.into_output();
    output.map_err(|error| anyhow::anyhow!("{error}"))
}
