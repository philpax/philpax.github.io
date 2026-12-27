//! Posts from Bluesky, each archived beside the documents that embed it.

mod api;
mod archive;
mod embed;
mod fetch;
mod url;

pub use archive::{
    BlueskyImage, BlueskyPostData, BlueskyVideo, Facet, FacetFeature, archive_path, parse_archive,
};
pub use embed::{Embed, MissingPost, bluesky_post, missing_media};
pub use fetch::archive_post;
pub use url::{PostUrl, hashtag_url, profile_url};
