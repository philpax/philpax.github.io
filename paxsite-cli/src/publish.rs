//! standard.site publishing: drafts → PDS records, plus the pre-push staleness gate.

use std::path::Path;

use anyhow::Context;
use inquire::{Confirm, Select};
use paxsite_content::{
    CONFIG, TagConfig, markdown_to_plaintext,
    standard_site::{PUBLICATION_RKEY, fingerprint, publication_uri},
    tags_path,
};

use crate::{
    atproto::{self, Datetime, Document as PdsDocument, Publication, Str, UriValue},
    content::{Content, Document},
    util::edit_frontmatter,
};

pub(crate) async fn publish_content(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root)?;
    let drafts: Vec<&Document> = content
        .posts()
        .filter(|post| post.parsed.metadata.draft)
        .collect();

    if drafts.is_empty() {
        println!("No drafts to publish.");
        return Ok(());
    }

    let labels = drafts.iter().map(|draft| draft.label()).collect();
    let selected = Select::new("Select a draft to publish:", labels).raw_prompt()?;
    publish_doc(root, drafts[selected.index]).await
}

async fn publish_doc(root: &Path, doc: &Document) -> anyhow::Result<()> {
    edit_frontmatter(&root.join(&doc.path), |post| {
        post.set_draft(false);
        post.set_datetime(chrono::Utc::now());
        Ok(())
    })?;
    println!("Published {}", doc.path.display());

    // Mirror to the PDS as a standard.site document, if configured. Re-read the
    // document so the record reflects the just-written publish date.
    if let Some(mut session) = StandardSiteSession::open(root).await? {
        let tags = TagConfig::read(&root.join(tags_path()))?;
        let doc = Document::read(root, doc.path.clone(), &tags)?;
        let doc = doc.context("the post is gone")?;
        session.publish_document(root, &doc).await?;
    }

    Ok(())
}

/// An authenticated standard.site session plus the resolved publication URI,
/// established once and reused across one or more document upserts.
struct StandardSiteSession {
    publisher: atproto::Publisher,
    publication_uri: String,
}

impl StandardSiteSession {
    /// Logs in and ensures the publication record matches the config. Returns
    /// `Ok(None)` when standard.site is disabled (no DID configured in [`CONFIG`]).
    async fn open(root: &Path) -> anyhow::Result<Option<Self>> {
        let (Some(publisher), Some(publication_uri)) =
            (standard_site_login(root).await?, publication_uri())
        else {
            return Ok(None);
        };

        // Idempotently ensure the publication singleton matches the config.
        publisher.upsert_publication(&publication_record()?).await?;

        Ok(Some(Self {
            publisher,
            publication_uri,
        }))
    }

    /// Upserts the document's standard.site record and writes the resulting
    /// AT-URI and content fingerprint back into its frontmatter.
    async fn publish_document(&mut self, root: &Path, doc: &Document) -> anyhow::Result<()> {
        let existing = doc
            .parsed
            .metadata
            .standard_site
            .as_ref()
            .map(|s| s.uri.clone());
        let record = document_record(&self.publication_uri, doc)?;
        let uri = self
            .publisher
            .upsert_document(existing.as_deref(), &record)
            .await
            .with_context(|| format!("failed to publish {}", doc.location.id.join("/")))?;

        edit_frontmatter(&root.join(&doc.path), |post| {
            post.set_standard_site(&uri, &fingerprint(&doc.location, &doc.parsed))
        })?;

        println!("  → standard.site: {uri}");
        Ok(())
    }
}

/// Logs into the PDS for standard.site work, or `Ok(None)` if disabled (no DID).
async fn standard_site_login(root: &Path) -> anyhow::Result<Option<atproto::Publisher>> {
    let Some(did) = CONFIG.atproto_did else {
        return Ok(None);
    };
    let store_path = root.join(".standard-site-session.json");
    Ok(Some(atproto::login(&store_path, did).await?))
}

/// The publication record derived from the current site config.
fn publication_record() -> anyhow::Result<Publication<Str>> {
    Ok(Publication::new()
        .url(uri(CONFIG.base_url)?)
        .name(CONFIG.name)
        .description(Str::from(CONFIG.description))
        .build())
}

/// Parses a string into a validated AT Protocol URI value.
fn uri(s: &str) -> anyhow::Result<UriValue<Str>> {
    UriValue::<Str>::new_owned(s).map_err(|e| anyhow::anyhow!("invalid uri {s:?}: {e}"))
}

/// Pushes the publication record (name/description/url from [`CONFIG`]) to the
/// PDS, showing the before/after so config-only changes can be applied without
/// touching a post.
pub(crate) async fn update_publication(root: &Path) -> anyhow::Result<()> {
    let Some(publisher) = standard_site_login(root).await? else {
        anyhow::bail!("standard.site is not configured (no DID set in paxsite_content::CONFIG)");
    };

    let before = publisher.get_publication().await?;
    match &before {
        Some(p) => {
            println!("Current publication:");
            println!("  name:        {}", p.name);
            println!("  description: {}", p.description.as_deref().unwrap_or(""));
            println!("  url:         {}", p.url.as_ref());
        }
        None => println!("No existing publication record (it will be created)."),
    }

    let new = publication_record()?;
    let uri = publisher.upsert_publication(&new).await?;

    let changed = before
        .as_ref()
        .is_none_or(|b| b.name != new.name || b.description != new.description || b.url != new.url);
    if changed {
        println!("\nUpdated publication ({uri}):");
        println!("  name:        {}", new.name);
        println!(
            "  description: {}",
            new.description.as_deref().unwrap_or("")
        );
        println!("  url:         {}", new.url.as_ref());
    } else {
        println!("\nPublication already up to date ({uri}).");
    }
    Ok(())
}

/// Deletes publication records for this site that sit at a rkey other than the
/// current [`PUBLICATION_RKEY`], so that a publication which moved leaves no
/// second record describing the same site. Records for other sites on the same
/// account are left alone.
pub(crate) async fn clean_up_publications(root: &Path) -> anyhow::Result<()> {
    let Some(publisher) = standard_site_login(root).await? else {
        anyhow::bail!("standard.site is not configured (no DID set in paxsite_content::CONFIG)");
    };

    let publications = publisher.list_publications().await?;
    if publications.is_empty() {
        println!("No publication records.");
        return Ok(());
    }

    println!("Publication records:");
    for (rkey, record) in &publications {
        let suffix = if rkey == PUBLICATION_RKEY {
            "  (current)"
        } else {
            ""
        };
        println!(
            "  {rkey}: {} — {}{suffix}",
            record.url.as_str(),
            record.name
        );
    }

    // Older records for this site are the ones to retire; a publication
    // belonging to another site is not our business.
    let stale: Vec<(String, String)> = publications
        .iter()
        .filter(|(rkey, record)| rkey != PUBLICATION_RKEY && same_site(record.url.as_str()))
        .map(|(rkey, record)| (rkey.clone(), record.url.as_str().to_string()))
        .collect();

    if stale.is_empty() {
        println!("\nNothing to clean up.");
        return Ok(());
    }

    println!(
        "\n{} record(s) for {} at an outdated key:",
        stale.len(),
        CONFIG.base_url
    );
    for (rkey, _) in &stale {
        println!("  {rkey}");
    }
    let confirmed = Confirm::new("Delete these publication records?")
        .with_default(false)
        .prompt()?;
    if !confirmed {
        println!("Cancelled.");
        return Ok(());
    }

    for (rkey, _) in stale {
        publisher
            .delete_publication(&rkey)
            .await
            .with_context(|| format!("failed to delete publication {rkey}"))?;
        println!("Deleted {rkey}");
    }
    Ok(())
}

/// Whether a publication record's `url` is this site's base URL, ignoring
/// trailing slashes (the lexicon asks publishers not to use them, and not every
/// publisher conforms).
fn same_site(url: &str) -> bool {
    url.trim_end_matches('/') == CONFIG.base_url.trim_end_matches('/')
}

/// Builds the `site.standard.document` record for a document.
fn document_record(publication_uri: &str, doc: &Document) -> anyhow::Result<PdsDocument<Str>> {
    let document = &doc.parsed;
    // Concatenate the raw markdown (intro + body) and render it to plain text via
    // the shared canonical operation.
    let mut markdown = document.description_raw.clone();
    if let Some(rest) = &document.rest_of_content_raw {
        markdown.push_str("\n\n");
        markdown.push_str(rest);
    }
    let text = markdown_to_plaintext(&markdown);

    let tags: Vec<Str> = document
        .metadata
        .taxonomies
        .as_ref()
        .map(|t| t.tags.iter().map(|s| Str::from(s.as_str())).collect())
        .unwrap_or_default();
    let published_at = document
        .metadata
        .datetime
        .unwrap_or_else(chrono::Utc::now)
        .fixed_offset();

    Ok(PdsDocument::new()
        .site(uri(publication_uri)?)
        .title(document.metadata.title.as_str())
        .published_at(Datetime::from(published_at))
        // Canonical site-relative path, shared with the SSG (no desync).
        .path(Str::from(doc.location.url_path().as_str()))
        .maybe_description(document.metadata.short.as_deref().map(Str::from))
        .maybe_tags((!tags.is_empty()).then_some(tags))
        .maybe_text_content((!text.is_empty()).then(|| Str::from(text.as_str())))
        .build())
}

/// Publishes a single chosen non-draft blog/update post to standard.site.
/// Handy for testing the flow or re-publishing one post on demand.
pub(crate) async fn publish_one_standard_site(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root)?;
    let docs: Vec<&Document> = publishable_docs(&content).collect();
    if docs.is_empty() {
        println!("No published blog/update posts.");
        return Ok(());
    }

    let labels = docs.iter().map(|doc| {
        let status = match needs_publish(doc) {
            true => "",
            false => " (up to date)",
        };
        doc.label() + status
    });
    let selected = Select::new("Select a post to publish:", labels.collect()).raw_prompt()?;

    let Some(mut session) = StandardSiteSession::open(root).await? else {
        anyhow::bail!("standard.site is not configured (no DID set in paxsite_content::CONFIG)");
    };
    session.publish_document(root, docs[selected.index]).await
}

/// Publishes every non-draft blog/update post that lacks an up-to-date record.
pub(crate) async fn backfill_standard_site(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root)?;
    let stale: Vec<&Document> = publishable_docs(&content)
        .filter(|d| needs_publish(d))
        .collect();

    if stale.is_empty() {
        println!("All non-draft blog/update posts are already up to date.");
        return Ok(());
    }

    let Some(mut session) = StandardSiteSession::open(root).await? else {
        anyhow::bail!("standard.site is not configured (no DID set in paxsite_content::CONFIG)");
    };

    println!("Publishing {} document(s)...", stale.len());
    for doc in stale {
        println!("{}", doc.label());
        session.publish_document(root, doc).await?;
    }
    Ok(())
}

/// Pre-push gate: fails if any publishable post is missing or has a stale record.
pub(crate) fn check_standard_site(root: &Path) -> anyhow::Result<()> {
    // Feature not enabled → nothing to enforce.
    if CONFIG.atproto_did.is_none() {
        return Ok(());
    }

    let content = Content::read(root)?;
    let stale: Vec<&Document> = publishable_docs(&content)
        .filter(|d| needs_publish(d))
        .collect();

    if stale.is_empty() {
        return Ok(());
    }

    eprintln!(
        "standard.site: {} post(s) need publishing before push:",
        stale.len()
    );
    for doc in &stale {
        let reason = if doc.parsed.metadata.standard_site.is_none() {
            "never published"
        } else {
            "content changed since last publish"
        };
        let id = doc.location.id.join("/");
        eprintln!("  - [{}] {id} ({reason})", doc.type_name());
    }
    eprintln!("Run `paxsite-cli` → \"Backfill standard.site records\" (or publish) to fix.");
    std::process::exit(1);
}

/// Iterator over non-draft blog and update documents.
fn publishable_docs(content: &Content) -> impl Iterator<Item = &Document> {
    content.posts().filter(|post| !post.parsed.metadata.draft)
}

/// Whether a document has no record yet, or its content has drifted from the
/// last-published fingerprint.
fn needs_publish(doc: &Document) -> bool {
    match &doc.parsed.metadata.standard_site {
        None => true,
        Some(s) => s.hash != fingerprint(&doc.location, &doc.parsed),
    }
}
