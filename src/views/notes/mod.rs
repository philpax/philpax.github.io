//! The notes section: a rail beside every note, doubling as the index. The tree and
//! (on narrow pages) the rail itself open and close without script, via checkboxes, as
//! does hiding the rail on wide pages; script adds the filter and note ages, and
//! remembers whether the rail is hidden.

use paxhtml::bumpalo::Bump;

use super::*;
use crate::{
    content::{DocumentFolderNode, DocumentId, DocumentLeafNode, DocumentNode},
    views::{
        components::{display_timestamp, note_index_entries},
        document::{self, Body},
    },
};

pub fn note<'a>(context: ViewContext<'a>, note: &Document) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let title = note.metadata.title.clone();

    if note.rest_of_content.is_none() {
        context.diagnostics.error(
            &note.source_path,
            format!(
                "no {} to end the note's description",
                paxsite_content::MORE_SEPARATOR
            ),
        );
    }
    let description = crate::markdown::plain_text(&note.description);

    let og_image_url = format!("{}{}", context.website_base_url, note.og_image_path());

    let body = Body::new(context, note);
    let rail = rail(context, note, body.toc.clone());

    layout(
        context,
        SocialMeta {
            title: Some(title),
            description: Some(description),
            image: Some(og_image_url.clone()),
            url: Some(note.route_path().abs_url(context.website_base_url)),
            type_: Some("website".to_string()),
            twitter_card: Some("summary_large_image".to_string()),
            twitter_image: Some(og_image_url),
            article_modified_time: note.metadata.datetime,
            article_tag: note.tags().map(|tags| tags.join(", ")),
            ..Default::default()
        },
        CurrentPage::Notes,
        html! { in bump;
            <div class="frame page-grid notes-layout">
                // Wide pages only: hides the rail and centres the note. The script
                // after it restores the reader's last choice before the rail draws.
                <input r#type="checkbox" id="rail-hide" class="rail-hide-box sr-only" autocomplete="off" ariaLabel="Hide the notes index" />
                <script>{r#"try{if(localStorage.getItem('rail')==='hidden')document.getElementById('rail-hide').checked=true}catch(e){}"#}</script>
                <label r#for="rail-hide" class="rail-show" title="Show the notes index">
                    <span class="rail-icon" ariaHidden="true"></span>
                </label>
                {rail}
                {document::article(context, note, body)}
            </div>
        },
    )
}

// --- Private implementation details ---

/// The rail: index link, narrow-page toggle, filter, tree and the note's contents.
fn rail<'a>(context: ViewContext<'a>, current: &Document, toc: Option<Element<'a>>) -> Element<'a> {
    let bump = context.bump;
    let tree = branches(&context.content.notes.documents, &[]);
    // Notes with child pages keep the tree open on narrow screens.
    let open = (!note_index_entries(context.content, current).is_empty())
        .then(|| paxhtml::Attribute::boolean(bump, "checked"));
    html! { in bump;
        <nav ariaLabel={CurrentPage::Notes.name()} class="notes-rail stack">
            <div class="rail-heading">
                <A href={CurrentPage::Notes.url_path()}>"Index"</A>
                <label r#for="rail-hide" class="rail-hide" title="Hide the notes index">
                    <span class="rail-icon" ariaHidden="true"></span>
                </label>
            </div>

            // Narrow pages only; the tree folds behind it.
            <input r#type="checkbox" id="rail-toggle" class="rail-toggle-box sr-only" autocomplete="off" {open} />
            <label r#for="rail-toggle" class="rail-toggle">"Index"</label>

            <div id="notes-tree" class="rail-tree stack">
                // Needs script, which reveals it.
                <label hidden>
                    <span class="sr-only">"Filter notes by title or section"</span>
                    <input r#type="search" placeholder="title or section" class="rail-search" />
                </label>
                {level(bump, &tree, &current.id)}
                // Shown when the filter matches nothing.
                <p class="rail-empty" role="status" hidden>"nothing by that name"</p>
            </div>

            {toc.map(|toc| html! { in bump;
                <div class="notes-rail-toc">
                    // Not a heading: the rail precedes the page's h1.
                    <p class="aside-heading">{document::CONTENTS}</p>
                    {toc}
                </div>
            })}
        </nav>
    }
}

/// A rail row: a note, or a folder that may have its own page.
struct Branch {
    /// Ids of notes beneath a folder start with this; a note's is its id.
    path: DocumentId,
    label: String,
    route: Option<String>,
    /// Last touch of this note, or of the freshest note under this folder.
    at: Option<chrono::DateTime<chrono::Utc>>,
    children: Vec<Branch>,
}

/// A folder's children as branches: folders first, then notes, each by name.
/// A folder holding only its own page is a note.
fn branches(folder: &DocumentFolderNode, path: &[String]) -> Vec<Branch> {
    let mut branches: Vec<Branch> = folder
        .children
        .values()
        .filter_map(|node| match node {
            DocumentNode::Folder(f) if f.is_leaf() => match f.index.as_ref()? {
                DocumentLeafNode::Document(d) => Some(leaf(d)),
                DocumentLeafNode::Redirect(_) => None,
            },
            DocumentNode::Folder(f) => {
                if !f.has_visible_content() {
                    return None;
                }
                let path: DocumentId = path
                    .iter()
                    .cloned()
                    .chain([crate::util::slugify(&f.folder_name)])
                    .collect();
                let route = match &f.index {
                    Some(DocumentLeafNode::Document(d)) => Some(d.route_path().url_path()),
                    _ => None,
                };
                Some(Branch {
                    label: f.folder_name.clone(),
                    route,
                    at: f.all_documents().into_iter().filter_map(touched).max(),
                    children: branches(f, &path),
                    path,
                })
            }
            DocumentNode::Leaf(DocumentLeafNode::Document(d)) => Some(leaf(d)),
            DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => None,
        })
        .filter(|b| !b.label.trim().is_empty())
        .collect();
    branches.sort_by_cached_key(|b| (b.children.is_empty(), b.label.to_lowercase()));
    branches
}

fn leaf(document: &Document) -> Branch {
    Branch {
        path: document.id.clone(),
        label: document.metadata.title.clone(),
        route: Some(document.route_path().url_path()),
        at: touched(document),
        children: vec![],
    }
}

/// When a note was last touched.
fn touched(document: &Document) -> Option<chrono::DateTime<chrono::Utc>> {
    document
        .metadata
        .last_modified
        .or(document.metadata.datetime)
}

/// One level of the tree. Folders open via the checkbox before them (the label is the
/// chevron); folders leading to the current note start open.
fn level<'a>(bump: &'a Bump, branches: &[Branch], current: &DocumentId) -> Element<'a> {
    html! { in bump;
        <ul class="notes-level stack">
            #{branches.iter().map(|branch| {
                let is_current = branch.route.is_some() && branch.path == *current;
                let folder = !branch.children.is_empty();
                let id = format!("rail-{}", branch.path.join("/"));
                let open = current.starts_with(&branch.path);
                let row = match &branch.route {
                    Some(route) => html! { in bump;
                        <A href={route.clone()} class={"rail-row".to_string()} current={is_current}>
                            {row_inner(bump, branch)}
                        </A>
                    },
                    None => html! { in bump;
                        <label r#for={id.clone()} class="rail-row">{row_inner(bump, branch)}</label>
                    },
                };
                html! { in bump;
                    <li>
                        {folder.then(|| {
                            let checked = open.then(|| paxhtml::Attribute::boolean(bump, "checked"));
                            html! { in bump;
                                <input r#type="checkbox" id={id.clone()} class="rail-branch sr-only" autocomplete="off" {checked} />
                            }
                        })}
                        <div class="rail-row-wrap">
                            // Two controls: the chevron opens the branch, the row opens the page.
                            {folder.then(|| html! { in bump;
                                <label r#for={id.clone()} class="rail-chevron">
                                    <span class="sr-only">{branch.label.clone()}</span>
                                </label>
                            })}
                            {row}
                        </div>
                        {folder.then(|| level(bump, &branch.children, current))}
                    </li>
                }
            })}
        </ul>
    }
}

/// A row's name and age. The age is written as a month, which script turns into a
/// relative time; the full time is the tooltip.
fn row_inner<'a>(bump: &'a Bump, branch: &Branch) -> Element<'a> {
    let age = match branch.at {
        Some(at) => html! { in bump;
            <time datetime={at.to_rfc3339()} title={display_timestamp(at)} class="rail-age">
                {at.format("%Y-%m").to_string()}
            </time>
        },
        None => html! { in bump; <span></span> },
    };
    html! { in bump;
        <>
            <span class="rail-row-label">{branch.label.clone()}</span>
            {age}
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostics::Diagnostics, image_store::ImageStore, syntax::SyntaxHighlighter};

    #[test]
    fn a_note_without_a_more_separator_is_an_error() {
        let content = Content::empty();
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content: &content,
            image_store: &image_store,
            generation_date: chrono::DateTime::UNIX_EPOCH,
        };
        let mut document = Document::empty();
        document.base.document_type = crate::content::DocumentType::Note;
        document.base.source_path = "content/notes/A.md".into();
        document.base.metadata.datetime = Some(chrono::DateTime::UNIX_EPOCH);
        document.description = crate::content::parse_markdown("All of it.");
        let html = note(context.with_bump(&bump, &diagnostics), &document)
            .write_to_string()
            .unwrap();
        assert!(html.contains("All of it."));
        let errors: Vec<_> = diagnostics
            .into_vec()
            .iter()
            .map(|d| d.to_string())
            .collect();
        assert_eq!(
            errors,
            ["error: content/notes/A.md: no <!-- more --> to end the note's description"]
        );
    }
}
