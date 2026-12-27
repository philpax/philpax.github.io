//! One renderer for posts, updates and notes. What is beside them on their pages is up to
//! `posts.rs` and `notes.rs`.

use std::sync::Arc;

use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::{
    Body, DocumentFile, HERO_IMAGE, HERO_TEXT, Kind, SectionId, Summary, document_body,
    document_summary,
    notes::{ParentFolder, note_children, note_folders},
    tree::plain_text,
};
use paxsite_engine::{Cx, Diagnostic, files};

use super::{
    components::{A, AProps, Heading, HeadingProps, document_meta, gap, link_or_text, notes_index},
    frame::PageInfo,
    listings::Listed,
    tree::{Origin, OutlineEntry, Text, prepare, prepare_line},
};
use crate::site::route::Route;

/// What the page of a document shows.
pub struct DocumentPage {
    pub summary: Arc<Summary>,
    pub title: Text,
    pub short: Option<Text>,
    pub text: Text,
    /// For search engines and link previews, without markup.
    pub description: String,
    pub word_count: usize,
    /// The description of the image that heads the page, if there is one.
    pub hero_alt: Option<String>,
    /// Those that a note is in, outermost first.
    pub folders: Arc<Vec<ParentFolder>>,
    /// The notes listed at its end.
    pub children: Vec<Listed>,
}

impl DocumentPage {
    pub async fn load(cx: &Cx, document: &DocumentFile) -> Self {
        let (summary, body, folders, children) = futures_util::join!(
            cx.get(document_summary(document)),
            cx.get(document_body(document)),
            cx.get(note_folders(document)),
            cx.get(note_children(document)),
        );
        let Body {
            root, description, ..
        } = &*body;
        let path = document.path();
        let line = |markdown| prepare_line(cx, markdown, Origin::any_page(path));
        let (title, text, hero_alt, children) = futures_util::join!(
            line(&summary.title_markdown),
            prepare(cx, root, Origin::own_page(path)),
            hero_alt(cx, document),
            Listed::load_all(cx, &children),
        );
        Self {
            title,
            short: match &summary.short {
                Some(short) => Some(line(short).await),
                None => None,
            },
            text,
            description: plain_text(summary.short.as_ref().unwrap_or(description)),
            word_count: body.word_count,
            hero_alt,
            folders,
            children,
            summary,
        }
    }

    pub fn info(&self) -> PageInfo {
        let summary = &self.summary;
        PageInfo {
            tags: summary.tags.as_ref().map(|tags| tags.join(", ")),
            published: (!summary.location.is_of(Kind::Notes)).then_some(summary.datetime),
            modified: summary.last_modified,
            is_draft: summary.draft,
            record: summary.standard_site_uri.clone(),
            ..PageInfo::new(
                Route::from(&summary.location),
                Some(summary.title.clone()),
                self.description.clone(),
            )
        }
    }
}

/// The heading of a document's contents, in the aside, the disclosure and the notes rail.
pub const CONTENTS: &str = "Contents";

/// A document, for its page to arrange.
pub struct Rendered<'a> {
    /// Its heading and its body. On narrow pages, its contents are between them.
    pub article: Element<'a>,
    /// Its contents, to put beside it, if it has enough headings.
    pub contents: Option<Element<'a>>,
}

pub fn render<'a>(bump: &'a Bump, document: &DocumentPage) -> Rendered<'a> {
    let text = document.text.blocks(bump);
    let contents = contents(bump, document);
    let disclosure = contents.clone().map(|contents| {
        html! { in bump;
            <details class="document-toc">
                <summary>{CONTENTS}</summary>
                {contents}
            </details>
        }
    });
    let article = html! { in bump;
        <article class="document-content page-column">
            {head(bump, document)}
            {disclosure}
            <div class="document-body prose">
                {text}
                {notes_index(bump, &document.children)}
            </div>
        </article>
    };
    Rendered { article, contents }
}

// --- Private implementation details ---

/// The description of the image that heads a document's page, if there is one beside it.
async fn hero_alt(cx: &Cx, document: &DocumentFile) -> Option<String> {
    let directory = document.directory();
    if !*cx.get(files::exists(directory.join(HERO_IMAGE))).await {
        return None;
    }
    match &*cx.get(files::text(directory.join(HERO_TEXT))).await {
        Ok(alt) => Some(alt.clone()),
        Err(error) => {
            let error = format!("no description of {HERO_IMAGE} in {HERO_TEXT}: {error}");
            cx.report(Diagnostic::error(document.path(), error));
            None
        }
    }
}

fn head<'a>(bump: &'a Bump, document: &DocumentPage) -> Element<'a> {
    let summary = &document.summary;
    let title = document.title.line(bump);
    let short = document.short.as_ref();
    let short = short.map(|short| html! { in bump; <p>{short.line(bump)}</p> });
    let hero = document.hero_alt.as_deref().map(|alt| {
        let url = summary
            .location
            .route_path()
            .with_filename(HERO_IMAGE)
            .url_path();
        html! { in bump; <img src={url} alt={alt} /> }
    });
    let location = &summary.location;
    let in_folders = location
        .section
        .filter(|_| location.is_of(Kind::Notes) && !location.is_section_page());
    let breadcrumb = in_folders.map(|section| breadcrumb(bump, section, &document.folders));
    html! { in bump;
        <header class="document-header">
            {breadcrumb}
            <hgroup>
                <Heading level={1} id={"page-title".to_string()}>{title}</Heading>
                {short}
            </hgroup>
            {document_meta(bump, summary, document.word_count)}
            {hero}
        </header>
    }
}

/// Posts need more than one heading to have contents. Notes, which have no aside, need one.
fn contents<'a>(bump: &'a Bump, document: &DocumentPage) -> Option<Element<'a>> {
    let headings = document.text.outline(bump);
    let minimum = match document.summary.location.is_of(Kind::Notes) {
        true => 1,
        false => 2,
    };
    (count(&headings) >= minimum).then(|| {
        let introduction = if headings.iter().all(|h| h.text.to_lowercase() == h.text) {
            "introduction"
        } else {
            "Introduction"
        };
        let introduction = html! { in bump; <li><a href="#">{introduction}</a></li> };
        html! { in bump;
            <nav ariaLabel="Table of contents" class="toc">
                {toc_list(bump, Some(introduction), &headings)}
            </nav>
        }
    })
}

fn count(headings: &[OutlineEntry]) -> usize {
    headings.iter().map(|h| 1 + count(&h.children)).sum()
}

fn toc_list<'a>(
    bump: &'a Bump,
    first: Option<Element<'a>>,
    headings: &[OutlineEntry<'a>],
) -> Element<'a> {
    html! { in bump;
        <ol class="stack" style={gap("1")}>
            {first}
            #{headings.iter().map(|h| html! { in bump;
                <li>
                    <a href={format!("#{}", h.id)}>{h.element.clone()}</a>
                    {(!h.children.is_empty()).then(|| toc_list(bump, None, &h.children))}
                </li>
            })}
        </ol>
    }
}

fn breadcrumb<'a>(bump: &'a Bump, section: SectionId, folders: &[ParentFolder]) -> Element<'a> {
    html! { in bump;
        <nav ariaLabel="Breadcrumb" class="breadcrumb">
            <ol>
                <li><A href={Route::Section(section).url()}>{section.title}</A></li>
                #{folders.iter().map(|folder| html! { in bump;
                    <li>{link_or_text(bump, folder.url.as_deref(), &folder.name)}</li>
                })}
            </ol>
        </nav>
    }
}

#[cfg(test)]
mod tests {
    use crate::site::tests::TestSite;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_of_a_folder_lists_its_notes_after_its_text() {
        let site = TestSite::of(&[
            (
                "content/notes/Projects/index.md",
                "Intro.\n\n<!-- more -->\n\n# Final heading\n\nThe final paragraph.",
            ),
            (
                "content/notes/Projects/blackbird.md",
                "A < B & C. More.\n\n<!-- more -->\n\nBody.",
            ),
        ]);
        let body = async |note: &str| {
            let html = site
                .page(&format!("content/notes/Projects/{note}.md"))
                .await;
            let start = html.find("<div class=\"document-body prose\"").unwrap();
            html[start..].to_string()
        };
        let html = body("index").await;
        assert_eq!(html.matches("class=\"notes-index-entry\"").count(), 1);
        assert!(!html.contains("class=\"metadata"));
        assert!(html.contains("href=\"/notes/projects/blackbird/\""));
        assert!(html.contains("<p>A &lt; B &amp; C.</p>"));
        let index_start = html.find("<nav class=\"notes-index embed\"").unwrap();
        assert!(html.find("The final paragraph.").unwrap() < index_start);
        assert!(html[..index_start].trim_end().ends_with("</section>"));

        let html = body("blackbird").await;
        assert!(!html.contains("notes-index") && html.contains("Body."));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_says_when_it_was_published_and_a_note_when_it_was_changed() {
        let site = TestSite::fixture();
        for (path, published, modified) in [
            ("content/blog/first-post/index.md", 1, 0),
            ("content/notes/Projects/Engine.md", 0, 1),
        ] {
            let html = site.page(path).await;
            let count = |name: &str| html.matches(&format!("\"article:{name}_time\"")).count();
            let counts = (count("published"), count("modified"));
            assert_eq!(counts, (published, modified), "{path}");
        }
    }
}
