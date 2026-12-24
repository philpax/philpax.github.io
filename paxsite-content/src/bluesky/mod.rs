//! Posts from Bluesky, each archived beside the documents that embed it.

mod api;
mod archive;
mod fetch;
mod url;

pub use archive::{
    ARCHIVE_DIRECTORY, BlueskyImage, BlueskyPostData, BlueskyVideo, Facet, FacetFeature,
    archive_path, parse_archive,
};
pub use fetch::archive_post;
pub use url::{PostUrl, hashtag_url, profile_url};
