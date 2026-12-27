//! What the site has to do with the AT Protocol: the Bluesky posts that it shows, and the records of
//! its own posts on [standard.site](https://standard.site/). The types and the requests of
//! both are those of `jacquard`.

pub mod bluesky;
#[cfg(feature = "publish")]
pub mod publisher;
pub mod standard_site;
