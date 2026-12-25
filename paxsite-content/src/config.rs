//! Who the site belongs to and where it is.

/// Static site-wide configuration, the single source of truth for site identity
/// (shown by the views) and AT Protocol identity (used for
/// standard.site publishing). The DID is hardcoded so publishing is stateless:
/// the publication's AT-URI is fully derivable, needing no on-disk config.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub author: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Who the author is, as the end of the description of the site and of each part of it.
    pub tagline: &'static str,
    pub base_url: &'static str,
    /// DID of the account that owns the standard.site records.
    pub atproto_did: &'static str,
}

/// A macro, since `concat!` takes no constants.
macro_rules! tagline {
    () => {
        "your friendly neighbourhood polyglot programmer/engineer, cursed with more projects than time."
    };
}

pub const CONFIG: Config = Config {
    author: "Philpax",
    name: "Philpax",
    description: concat!("The blog of Philpax, ", tagline!()),
    tagline: tagline!(),
    base_url: "https://philpax.me",
    atproto_did: "did:plc:wamidydbgu3u6fk3yckaglnz",
};
