/// The site's identity, and that of its AT Protocol account, for publishing to standard.site. The
/// DID is hardcoded so that the publication's AT-URI can be derived without any config on disk.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub author: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Who the author is. The descriptions of the site and of its feeds end in this.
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
