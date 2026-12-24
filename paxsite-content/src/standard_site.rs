//! What is published to [standard.site](https://standard.site/): where, and what of a post.
//!
//! Site identity lives in [`CONFIG`]; there is no on-disk standard.site
//! config. The publication is a singleton at a fixed rkey, so its AT-URI is
//! derived from the (hardcoded) DID alone — nothing needs to be persisted.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

use crate::{
    config::CONFIG, document::ParsedDocument, location::Location, md::markdown_to_plaintext,
    tags::Tag,
};

/// Collection NSID for the publication record.
pub const PUBLICATION_NSID: &str = "site.standard.publication";
/// Collection NSID for document records.
pub const DOCUMENT_NSID: &str = "site.standard.document";
/// Fixed rkey for the publication singleton, in TID form.
///
/// The published `site.standard.publication` lexicon declares `"key": "tid"`, and
/// a PDS validates record keys against that schema on write: any other key is
/// rejected with `Invalid record key for site.standard.publication: Invalid TID
/// string format`. The key is a TID derived from the time the record was first
/// created, and it lives here rather than being minted at publish time so the
/// publication's AT-URI stays derivable from the DID alone. `paxsite-cli`'s tests
/// check that it parses as a [`Tid`](https://atproto.com/specs/tid) — note that a
/// TID is base32-sortable (no `0`, `1`, `8` or `9`), so a plausible-looking string
/// is not enough.
pub const PUBLICATION_RKEY: &str = "3myqz2xqtxv22";

/// The AT-URI of the publication's record.
pub fn publication_uri() -> String {
    let did = CONFIG.atproto_did;
    format!("at://{did}/{PUBLICATION_NSID}/{PUBLICATION_RKEY}")
}

/// What is published of a post, as a `site.standard.document` record. Both the record on the PDS
/// and the hash that says whether that is out of date are made from this, and nothing else.
#[derive(Debug, Clone)]
pub struct Record<'a> {
    /// The AT-URI of the publication that the post is in.
    pub site: String,
    pub title: &'a str,
    pub published_at: Option<DateTime<Utc>>,
    /// Gives the record its path.
    pub location: &'a Location,
    pub description: Option<&'a str>,
    pub tags: &'a [Tag],
    /// The Markdown before the separator and after it, which give the record its text.
    pub markdown: (&'a str, Option<&'a str>),
}

impl<'a> Record<'a> {
    /// The record of a post in the site's publication. Its tags have to go by their own names.
    pub fn of(location: &'a Location, document: &'a ParsedDocument) -> Self {
        let metadata = &document.metadata;
        let tags = metadata.taxonomies.as_ref();
        Self {
            site: publication_uri(),
            title: &metadata.title,
            published_at: metadata.datetime,
            location,
            description: metadata.short.as_deref(),
            tags: tags.map_or(&[], |taxonomies| &taxonomies.tags),
            markdown: (
                &document.description_raw,
                document.rest_of_content_raw.as_deref(),
            ),
        }
    }

    /// The whole post as plain text.
    pub fn text(&self) -> String {
        let (description, rest) = self.markdown;
        let parts = [description].into_iter().chain(rest);
        markdown_to_plaintext(&parts.collect::<Vec<_>>().join("\n\n"))
    }

    /// Changes whenever the record would. It is kept in the post's frontmatter when the record
    /// is written, so another one means that the record is out of date.
    pub fn hash(&self) -> String {
        // In full, so that a new field has to be dealt with here.
        let Self {
            site,
            title,
            published_at,
            location,
            description: _,
            tags,
            markdown: (markdown, rest),
        } = self;
        let published_at = published_at.map(|date| date.to_rfc3339());

        let mut parts = vec![title.to_string(), published_at.unwrap_or_default()];
        parts.push(location.id.join("/"));
        parts.extend(tags.iter().cloned());
        parts.extend([String::new(), markdown.to_string()]);
        parts.extend(rest.map(str::to_string));
        parts.push(site.to_string());
        // A known gap: the description and the stream, which is in the record's path, are not
        // covered, so nobody is told that the record is out of date after a change to only
        // those. Covering them changes every hash, and then every post has to be published
        // again. When that is due anyway, this line is all that is missing:
        // parts.extend([self.description.unwrap_or_default().to_string(), location.url_path()]);

        let hash = Sha256::digest(parts.join("\0"));
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Source;

    const POST: &str = "+++\ntitle = \"A post\"\nshort = \"Short\"\ndatetime = 2025-02-02T00:00:00Z\n\
                        [taxonomies]\ntags = [\"a\", \"b\"]\n+++\n\nOne *two*.\n\n<!-- more -->\n\n\
                        Three.\n";

    fn with_record<T>(path: &str, text: &str, f: impl FnOnce(Record) -> T) -> T {
        let location = Location::of(Path::new(path)).unwrap();
        let Source::Document(document) = Source::parse(text, &location).unwrap() else {
            panic!("it redirects");
        };
        let site = "at://a/b".to_string();
        f(Record {
            site,
            ..Record::of(&location, &document)
        })
    }

    fn hash(text: &str) -> String {
        with_record("content/blog/a-post/index.md", text, |record| record.hash())
    }

    /// The hashes of published posts are in their frontmatter, so they can't come to be made in
    /// another way by accident. These were made before there was a `Record`.
    #[test]
    fn hashes_stay_as_they_were() {
        assert_eq!(
            hash(POST),
            "c793569a8d50062ca4d3816a82c0eb76f3b1f7dbfecca066a788e9e47465d46f"
        );
        assert_eq!(
            hash("+++\ntitle = \"A\"\n+++\n<!-- more -->"),
            "08237eb191ffcb01070e30b4909cb88886bbd3a4f1238f953ca92b5caf75e30f"
        );
    }

    #[test]
    fn hashes_change_with_the_record() {
        let original = hash(POST);
        for (from, to) in [
            ("A post", "Another"),
            ("2025-02-02", "2025-02-03"),
            ("\"b\"", "\"c\""),
            ("two", "2"),
            ("Three", "3"),
        ] {
            assert_ne!(hash(&POST.replace(from, to)), original, "{from}");
        }
        let elsewhere = "content/blog/another/index.md";
        assert_ne!(
            with_record(elsewhere, POST, |record| record.hash()),
            original
        );
        let other_site = with_record("content/blog/a-post/index.md", POST, |record| {
            let site = "at://a/c".to_string();
            Record { site, ..record }.hash()
        });
        assert_ne!(other_site, original);
        // Whether it has been published is not a part of the record.
        let published = POST.replace(
            "+++\n\nOne",
            "[standard_site]\nuri = \"u\"\nhash = \"h\"\n+++\n\nOne",
        );
        assert_eq!(hash(&published), original);
    }

    #[test]
    fn the_text_is_all_of_the_post_without_its_markup() {
        let text = with_record("content/blog/a-post/index.md", POST, |record| record.text());
        assert_eq!(text, markdown_to_plaintext("One *two*.\n\nThree."));
        assert!(text.contains("One two.") && text.contains("Three."));
    }
}
