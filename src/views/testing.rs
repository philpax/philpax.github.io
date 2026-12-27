//! Plain data for tests of the views, and rendering without a site.

use std::{path::PathBuf, sync::Arc};

use chrono::TimeZone as _;
use paxhtml::{Document, Element, bumpalo::Bump};
use paxsite_content::{Location, Summary, notes::ParentFolder, parse_markdown};

use super::{ViewContext, listings::Listed, tree::Text};

pub fn render(view: impl for<'a> FnOnce(&'a Bump) -> Element<'a>) -> String {
    let bump = Bump::new();
    let document = Document::new(&bump, [view(&bump)]);
    document.write_to_string().unwrap()
}

/// Like [`render`], for a whole page.
pub fn render_page(view: impl for<'a> FnOnce(ViewContext<'a>) -> Element<'a>) -> String {
    render(|bump| {
        view(ViewContext {
            bump,
            generation_date: chrono::DateTime::UNIX_EPOCH,
        })
    })
}

/// A post at `content/blog/<slug>/index.md`, from 2025-01-01.
pub fn post(slug: &str) -> Summary {
    summary(format!("content/blog/{slug}/index.md").into())
}

/// `path` is the note's folders and then its name.
pub fn note(path: &[&str]) -> Summary {
    let file = path.join("/").replace(' ', "_");
    summary(format!("content/notes/{file}.md").into())
}

pub fn folder(name: &str, url: Option<&str>) -> ParentFolder {
    ParentFolder {
        name: name.into(),
        url: url.map(Into::into),
    }
}

/// A document in a list, by its title and its excerpt.
pub fn listed(summary: Summary, folders: &[ParentFolder]) -> Listed {
    Listed {
        title: Text::plain(summary.title.clone()),
        short: summary.excerpt.clone().map(Text::plain),
        folders: Arc::new(folders.to_vec()),
        summary: Arc::new(summary),
    }
}

// --- Private implementation details ---

/// The document at a path, from the site root. Its file need not exist.
fn summary(source_path: PathBuf) -> Summary {
    let location = Location::of(&source_path).expect("the path is a document's");
    let date = |day| chrono::Utc.with_ymd_and_hms(2025, 1, day, 0, 0, 0).unwrap();
    let title = location.title();
    Summary {
        source_path,
        location,
        title_markdown: parse_markdown(&title),
        title,
        short: None,
        excerpt: None,
        datetime: date(1),
        last_modified: Some(date(2)),
        tags: None,
        status: None,
        authored_by: None,
        draft: false,
        standard_site_uri: None,
    }
}
