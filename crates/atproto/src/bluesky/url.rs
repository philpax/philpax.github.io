use anyhow::Context;

/// The address of a post. Its parts are safe in queries and as the names of files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostUrl<'a> {
    pub(super) url: &'a str,
    /// The author's handle or DID.
    pub(super) author: &'a str,
    pub(super) rkey: &'a str,
}

impl<'a> PostUrl<'a> {
    pub fn parse(url: &'a str) -> anyhow::Result<Self> {
        let (author, rkey) = url
            .strip_prefix(&profile_url(""))
            .and_then(|path| path.split_once("/post/"))
            .filter(|(author, rkey)| {
                let is_safe = |text: &str, others: &[u8]| {
                    !matches!(text, "" | "." | "..")
                        && text
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || others.contains(&c))
                };
                is_safe(author, b".-:_") && is_safe(rkey, b".-_~")
            })
            .with_context(|| format!("invalid Bluesky URL: {url}"))?;
        Ok(Self { url, author, rkey })
    }
}

/// The profile of an account, by its handle or its DID.
pub fn profile_url(account: &str) -> String {
    format!("{WEB}/profile/{account}")
}

pub fn hashtag_url(tag: &str) -> String {
    format!("{WEB}/hashtag/{tag}")
}

// --- Private implementation details ---

const WEB: &str = "https://bsky.app";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_components_cannot_write_outside_the_archive_directory() {
        let url = "https://bsky.app/profile/example.test/post/3test";
        let post = PostUrl::parse(url).unwrap();
        assert_eq!((post.author, post.rkey), ("example.test", "3test"));
        assert!(PostUrl::parse("https://bsky.app/profile/did:plc:test/post/3test").is_ok());
        for url in [
            "https://bsky.app/profile/./post/3test",
            "https://bsky.app/profile/../post/3test",
            "https://bsky.app/profile/%2e%2e/post/3test",
            "https://bsky.app/profile/example\\test/post/3test",
            "https://bsky.app/profile/example.test/post/../outside",
            "https://bsky.app/profile/example.test/post/.",
            "https://bsky.app/profile/example.test/post/..",
            "https://bsky.app/profile/example.test/post/",
            "https://bsky.app/profile/example.test/post/key?query",
            "https://example.test/profile/example.test/post/3test",
        ] {
            assert!(PostUrl::parse(url).is_err(), "{url}");
        }
    }
}
