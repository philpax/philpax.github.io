//! [standard.site](https://standard.site/) protocol constants.
//!
//! Site identity lives in [`CONFIG`]; there is no on-disk standard.site
//! config. The publication is a singleton at a fixed rkey, so its AT-URI is
//! derived from the (hardcoded) DID alone — nothing needs to be persisted.

use sha2::{Digest, Sha256};

use crate::{config::CONFIG, document::ParsedDocument, location::Location};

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

/// The AT-URI of the publication's record. `None` if standard.site is disabled.
pub fn publication_uri() -> Option<String> {
    let did = CONFIG.atproto_did?;
    Some(format!("at://{did}/{PUBLICATION_NSID}/{PUBLICATION_RKEY}"))
}

/// Stable fingerprint of the content that maps into a `site.standard.document`
/// record. Used to detect when a published record has gone stale relative to the
/// source. Covers everything that would change the record: title, publish date,
/// the document's path (id), tags, the raw markdown body, and the publication the
/// record belongs to. Deliberately excludes `last_modified` (derived from Git) so
/// the hash is reproducible.
pub fn fingerprint(location: &Location, document: &ParsedDocument) -> String {
    let mut hasher = Sha256::new();
    hasher.update(document.metadata.title.as_bytes());
    hasher.update([0]);
    if let Some(dt) = document.metadata.datetime {
        hasher.update(dt.to_rfc3339().as_bytes());
    }
    hasher.update([0]);
    hasher.update(location.id.join("/").as_bytes());
    hasher.update([0]);
    if let Some(taxonomies) = &document.metadata.taxonomies {
        for tag in &taxonomies.tags {
            hasher.update(tag.as_bytes());
            hasher.update([0]);
        }
    }
    hasher.update([0]);
    hasher.update(document.description_raw.as_bytes());
    if let Some(rest) = &document.rest_of_content_raw {
        hasher.update([0]);
        hasher.update(rest.as_bytes());
    }
    // The record's `site` field, so moving the publication to a new AT-URI
    // repoints every document rather than leaving stale references behind.
    hasher.update([0]);
    if let Some(publication_uri) = publication_uri() {
        hasher.update(publication_uri.as_bytes());
    }

    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
