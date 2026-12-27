//! Publishing posts, on the site and as standard.site records.

use std::path::Path;

use anyhow::Context;
use chrono::{DateTime, Utc};
use inquire::Confirm;
use paxsite_atproto::{
    publisher::{Publication, PublicationRecord, Publisher},
    standard_site::{PUBLICATION_RKEY, Record},
};
use paxsite_content::CONFIG;

use crate::{
    content::{Content, Document},
    prompts,
    util::edit_frontmatter,
};

/// What [`backfill_standard_site`] is called in the menu.
pub(crate) const BACKFILL: &str = "Backfill standard.site records";

/// Publishes a chosen draft, on the site and to standard.site.
pub(crate) async fn publish_content(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root).await?;
    let drafts = content.posts().filter(|post| post.parsed.metadata.draft);
    let drafts: Vec<_> = drafts.map(|draft| (draft.label(), draft)).collect();
    if drafts.is_empty() {
        println!("No drafts to publish.");
        return Ok(());
    }

    let draft = prompts::select("Select a draft to publish:", drafts)?;
    let post = end_draft(root, draft, Utc::now()).await?;
    println!("Published {}", post.path.display());
    publish_post(&open_publication(root).await?, root, &post).await
}

/// Publishes a chosen post that isn't a draft to standard.site, even if its record is up to date.
pub(crate) async fn publish_one_standard_site(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root).await?;
    let posts = published(&content).map(|post| {
        let status = match needs_publish(post) {
            true => "",
            false => " (up to date)",
        };
        (post.label() + status, post)
    });
    let posts: Vec<_> = posts.collect();
    if posts.is_empty() {
        println!("No published blog/update posts.");
        return Ok(());
    }

    let post = prompts::select("Select a post to publish:", posts)?;
    publish_post(&open_publication(root).await?, root, post).await
}

/// Publishes every non-draft blog/update post that lacks an up-to-date record.
pub(crate) async fn backfill_standard_site(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root).await?;
    let stale = stale_posts(&content);
    if stale.is_empty() {
        println!("All non-draft blog/update posts are already up to date.");
        return Ok(());
    }

    let publisher = open_publication(root).await?;
    println!("Publishing {} document(s)...", stale.len());
    for post in stale {
        println!("{}", post.label());
        publish_post(&publisher, root, post).await?;
    }
    Ok(())
}

/// Whether every post that isn't a draft has an up-to-date record. Prints those that don't.
pub(crate) async fn check_standard_site(root: &Path) -> anyhow::Result<bool> {
    let content = Content::read(root).await?;
    let stale = stale_posts(&content);
    if stale.is_empty() {
        return Ok(true);
    }

    eprintln!(
        "standard.site: {} post(s) need publishing before push:",
        stale.len()
    );
    for post in stale {
        let reason = match post.parsed.metadata.standard_site {
            None => "never published",
            Some(_) => "content changed since last publish",
        };
        let id = post.location.id.join("/");
        eprintln!("  - [{}] {id} ({reason})", post.section_name());
    }
    eprintln!("Run `paxsite-cli` → \"{BACKFILL}\" (or publish) to fix.");
    Ok(false)
}

/// Writes the publication record from [`CONFIG`] to the PDS, so that a change to the config can be
/// applied without publishing a post.
pub(crate) async fn update_publication(root: &Path) -> anyhow::Result<()> {
    let publisher = log_in(root).await?;

    let before = publisher.get_publication().await?;
    match &before {
        Some(before) => {
            println!("Current publication:");
            print_publication(before);
        }
        None => println!("No existing publication record (it will be created)."),
    }

    let new = publication();
    let uri = publisher.upsert_publication(&new).await?;
    if before.as_ref() == Some(&new) {
        println!("\nPublication already up to date ({uri}).");
    } else {
        println!("\nUpdated publication ({uri}):");
        print_publication(&new);
    }
    Ok(())
}

/// Deletes publication records for this site that sit at a rkey other than the
/// current [`PUBLICATION_RKEY`], so that a publication which moved leaves no
/// second record describing the same site. Records for other sites on the same
/// account are left alone.
pub(crate) async fn clean_up_publications(root: &Path) -> anyhow::Result<()> {
    let publisher = log_in(root).await?;

    let publications = publisher.list_publications().await?;
    if publications.is_empty() {
        println!("No publication records.");
        return Ok(());
    }

    println!("Publication records:");
    for PublicationRecord { rkey, publication } in &publications {
        let suffix = if rkey == PUBLICATION_RKEY {
            "  (current)"
        } else {
            ""
        };
        println!(
            "  {rkey}: {} — {}{suffix}",
            publication.url, publication.name
        );
    }

    let stale: Vec<&str> = publications
        .iter()
        .filter(|record| record.rkey != PUBLICATION_RKEY && same_site(&record.publication.url))
        .map(|record| record.rkey.as_str())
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
    for rkey in &stale {
        println!("  {rkey}");
    }
    let confirmed = Confirm::new("Delete these publication records?")
        .with_default(false)
        .prompt()?;
    if !confirmed {
        println!("Cancelled.");
        return Ok(());
    }

    for rkey in stale {
        publisher
            .delete_publication(rkey)
            .await
            .with_context(|| format!("failed to delete publication {rkey}"))?;
        println!("Deleted {rkey}");
    }
    Ok(())
}

// --- Private implementation details ---

/// Turns a draft into a post published `now`. The post is read back from its file, which has no
/// fractions of a second in its date.
async fn end_draft(root: &Path, draft: &Document, now: DateTime<Utc>) -> anyhow::Result<Document> {
    edit_frontmatter(&root.join(&draft.path), |post| {
        post.set_draft(false);
        post.set_datetime(now);
        Ok(())
    })?;
    Content::read(root).await?.into_document(&draft.path)
}

/// Logs in, and writes the publication that posts refer to, so that it exists and matches the
/// config.
async fn open_publication(root: &Path) -> anyhow::Result<Publisher> {
    let publisher = log_in(root).await?;
    publisher.upsert_publication(&publication()).await?;
    Ok(publisher)
}

async fn publish_post(publisher: &Publisher, root: &Path, post: &Document) -> anyhow::Result<()> {
    let record = Record::of(&post.location, &post.parsed);
    let existing = post.parsed.metadata.standard_site.as_ref();
    let uri = publisher
        .upsert_document(existing.map(|s| s.uri.as_str()), &record)
        .await
        .with_context(|| format!("failed to publish {}", post.location.id.join("/")))?;
    note_record(root, post, &uri)?;
    println!("  → standard.site: {uri}");
    Ok(())
}

/// Writes the record's AT-URI and hash into the frontmatter of the post.
fn note_record(root: &Path, post: &Document, uri: &str) -> anyhow::Result<()> {
    let hash = Record::of(&post.location, &post.parsed).hash();
    edit_frontmatter(&root.join(&post.path), |post| {
        post.set_standard_site(uri, &hash)
    })
}

fn published(content: &Content) -> impl Iterator<Item = &Document> {
    content.posts().filter(|post| !post.parsed.metadata.draft)
}

fn stale_posts(content: &Content) -> Vec<&Document> {
    published(content)
        .filter(|post| needs_publish(post))
        .collect()
}

/// Whether a post has no record, or one that is out of date.
fn needs_publish(post: &Document) -> bool {
    let record = Record::of(&post.location, &post.parsed);
    match &post.parsed.metadata.standard_site {
        None => true,
        Some(published) => published.hash != record.hash(),
    }
}

async fn log_in(root: &Path) -> anyhow::Result<Publisher> {
    let store_path = root.join(".standard-site-session.json");
    Publisher::log_in(&store_path, CONFIG.atproto_did).await
}

fn publication() -> Publication {
    Publication {
        url: CONFIG.base_url.to_string(),
        name: CONFIG.name.to_string(),
        description: Some(CONFIG.description.to_string()),
    }
}

fn print_publication(publication: &Publication) {
    println!("  name:        {}", publication.name);
    let description = publication.description.as_deref();
    println!("  description: {}", description.unwrap_or_default());
    println!("  url:         {}", publication.url);
}

/// Whether a publication record's `url` is this site's base URL, ignoring
/// trailing slashes (the lexicon asks publishers not to use them, and not every
/// publisher conforms).
fn same_site(url: &str) -> bool {
    url.trim_end_matches('/') == CONFIG.base_url.trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_site::TestSite;

    const PATH: &str = "content/blog/a-post/index.md";

    async fn post(site: &TestSite) -> Document {
        let content = Content::read(site.root()).await.unwrap();
        content.documents.into_iter().next().unwrap()
    }

    /// All that publishing does to the site, without what goes to the PDS.
    #[tokio::test]
    async fn a_post_is_up_to_date_from_its_record_to_its_next_change() {
        let draft = "+++\n# Soon.\ntitle = \"A post\"\ndraft = true\n+++\n\nText.\n";
        let site = TestSite::of(&[(PATH, draft), ("content/notes/A.md", "A note.")]);
        let is_up_to_date = async || check_standard_site(site.root()).await.unwrap();
        // Drafts and notes need no record.
        assert!(is_up_to_date().await);

        // The file has no fractions of a second, and the record must not have any either.
        let now = DateTime::from_timestamp(1_738_454_400, 987_654_321).unwrap();
        let published = end_draft(site.root(), &post(&site).await, now)
            .await
            .unwrap();
        assert!(!is_up_to_date().await);

        note_record(site.root(), &published, "at://a/b/c").unwrap();
        assert_eq!(
            post(&site).await.parsed.metadata.standard_site.unwrap().uri,
            "at://a/b/c"
        );
        assert!(is_up_to_date().await);

        let text = site.read(PATH);
        assert!(text.contains("# Soon.\ntitle = \"A post\"\ndatetime = 2025-02-02T00:00:00Z\n"));
        site.write(PATH, &text.replace("Text.", "Other text."));
        assert!(!is_up_to_date().await);
    }

    #[test]
    fn a_publication_of_this_site_can_have_a_slash() {
        assert!(same_site(CONFIG.base_url));
        assert!(same_site(&format!("{}/", CONFIG.base_url)));
        assert!(!same_site("https://example.test"));
    }
}
