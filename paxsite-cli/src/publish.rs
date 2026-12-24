//! Publishing posts, on the site and as standard.site records.

use std::path::Path;

use anyhow::Context;
use chrono::{DateTime, Utc};
use inquire::Confirm;
use paxsite_content::{
    CONFIG,
    standard_site::{PUBLICATION_RKEY, Record},
};

use crate::{
    atproto::{Publication, Publisher},
    content::{Content, Document, read_tags},
    prompts,
    util::edit_frontmatter,
};

/// What [`backfill_standard_site`] is called in the menu.
pub(crate) const BACKFILL: &str = "Backfill standard.site records";

/// Publishes a chosen draft, on the site and to standard.site.
pub(crate) async fn publish_content(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root)?;
    let drafts = content.posts().filter(|post| post.parsed.metadata.draft);
    let drafts: Vec<_> = drafts.map(|draft| (draft.label(), draft)).collect();
    if drafts.is_empty() {
        println!("No drafts to publish.");
        return Ok(());
    }

    let draft = prompts::select("Select a draft to publish:", drafts)?;
    let post = end_draft(root, draft, Utc::now())?;
    println!("Published {}", post.path.display());
    publish_post(&open_publication(root).await?, root, &post).await
}

/// Publishes a single chosen non-draft blog/update post to standard.site.
/// Handy for testing the flow or re-publishing one post on demand.
pub(crate) async fn publish_one_standard_site(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root)?;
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
    let content = Content::read(root)?;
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
pub(crate) fn check_standard_site(root: &Path) -> anyhow::Result<bool> {
    let content = Content::read(root)?;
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
        eprintln!("  - [{}] {id} ({reason})", post.type_name());
    }
    eprintln!("Run `paxsite-cli` → \"{BACKFILL}\" (or publish) to fix.");
    Ok(false)
}

/// Pushes the publication record (name/description/url from [`CONFIG`]) to the
/// PDS, showing the before/after so config-only changes can be applied without
/// touching a post.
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
    for (rkey, record) in &publications {
        let suffix = if rkey == PUBLICATION_RKEY {
            "  (current)"
        } else {
            ""
        };
        println!("  {rkey}: {} — {}{suffix}", record.url, record.name);
    }

    let stale: Vec<&str> = publications
        .iter()
        .filter(|(rkey, record)| rkey != PUBLICATION_RKEY && same_site(&record.url))
        .map(|(rkey, _)| rkey.as_str())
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

/// Makes a draft a post that was published `now`, and gives that as its file has it.
fn end_draft(root: &Path, draft: &Document, now: DateTime<Utc>) -> anyhow::Result<Document> {
    edit_frontmatter(&root.join(&draft.path), |post| {
        post.set_draft(false);
        post.set_datetime(now);
        Ok(())
    })?;
    let post = Document::read(root, draft.path.clone(), &read_tags(root)?)?;
    post.context("the post is gone")
}

/// Logs in, and makes sure that there is a publication for posts to be in, which says what the
/// config does.
async fn open_publication(root: &Path) -> anyhow::Result<Publisher> {
    let publisher = log_in(root).await?;
    publisher.upsert_publication(&publication()).await?;
    Ok(publisher)
}

/// Writes the standard.site record of a post.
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

/// Notes in the frontmatter of a post where its record is, and what is in it.
fn note_record(root: &Path, post: &Document, uri: &str) -> anyhow::Result<()> {
    let hash = Record::of(&post.location, &post.parsed).hash();
    edit_frontmatter(&root.join(&post.path), |post| {
        post.set_standard_site(uri, &hash)
    })
}

/// The posts that aren't drafts.
fn published(content: &Content) -> impl Iterator<Item = &Document> {
    content.posts().filter(|post| !post.parsed.metadata.draft)
}

fn stale_posts(content: &Content) -> Vec<&Document> {
    published(content)
        .filter(|post| needs_publish(post))
        .collect()
}

/// Whether a post has no record yet, or would now have another one.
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

/// The site's publication, as the config describes it.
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

    fn post(site: &TestSite) -> Document {
        let content = Content::read(site.root()).unwrap();
        content.documents.into_iter().next().unwrap()
    }

    /// All that publishing does to the site, without what goes to the PDS.
    #[test]
    fn a_post_is_up_to_date_from_its_record_to_its_next_change() {
        let draft = "+++\n# Soon.\ntitle = \"A post\"\ndraft = true\n+++\n\nText.\n";
        let site = TestSite::of(&[(PATH, draft), ("content/notes/A.md", "A note.")]);
        let is_up_to_date = || check_standard_site(site.root()).unwrap();
        // It has no record, but neither do drafts nor notes need one.
        assert!(is_up_to_date());

        // The file has no fractions of a second, and the record must not have any either.
        let now = DateTime::from_timestamp(1_738_454_400, 987_654_321).unwrap();
        let published = end_draft(site.root(), &post(&site), now).unwrap();
        assert!(!is_up_to_date());

        note_record(site.root(), &published, "at://a/b/c").unwrap();
        assert_eq!(
            post(&site).parsed.metadata.standard_site.unwrap().uri,
            "at://a/b/c"
        );
        assert!(is_up_to_date());

        let text = site.read(PATH);
        assert!(text.contains("# Soon.\ntitle = \"A post\"\ndatetime = 2025-02-02T00:00:00Z\n"));
        site.write(PATH, &text.replace("Text.", "Other text."));
        assert!(!is_up_to_date());
    }

    #[test]
    fn a_publication_of_this_site_can_have_a_slash() {
        assert!(same_site(CONFIG.base_url));
        assert!(same_site(&format!("{}/", CONFIG.base_url)));
        assert!(!same_site("https://example.test"));
    }
}
