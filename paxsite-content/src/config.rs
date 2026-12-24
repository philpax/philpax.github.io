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
    pub base_url: &'static str,
    /// DID of the account that owns the standard.site records.
    pub atproto_did: &'static str,
}

pub const CONFIG: Config = Config {
    author: "Philpax",
    name: "Philpax",
    description: concat!(
        "The blog of Philpax, ",
        "your friendly neighbourhood polyglot programmer/engineer, ",
        "cursed with more projects than time."
    ),
    base_url: "https://philpax.me",
    atproto_did: "did:plc:wamidydbgu3u6fk3yckaglnz",
};
