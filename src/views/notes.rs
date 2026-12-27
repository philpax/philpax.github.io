//! The notes section: a rail beside every note, doubling as the index. The tree and
//! (on narrow pages) the rail itself open and close without script, via checkboxes, as
//! does hiding the rail on wide pages; script adds the filter and note ages, and
//! remembers whether the rail is hidden.

use std::{collections::HashMap, sync::Arc};

use chrono::{DateTime, Utc};
use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::{
    DocumentFile, DocumentId, MORE_SEPARATOR, SectionId, Summary, document_body, document_summary,
    notes::{Child, Folder, Leaf, note_tree},
    slugify,
};
use paxsite_engine::{Cx, Diagnostic, query};

use super::{
    ViewContext,
    components::{A, AProps, display_timestamp},
    document::{self, CONTENTS, DocumentPage, Rendered},
    frame,
};
use crate::site::route::Route;

pub struct NotePage {
    pub section: SectionId,
    pub note: DocumentPage,
    /// The rail beside it.
    pub tree: Arc<Vec<Branch>>,
}

impl NotePage {
    pub async fn load(cx: &Cx, section: SectionId, note: &DocumentFile) -> Self {
        // The excerpt of a note comes from its description.
        if !cx.get(document_body(note)).await.has_separator {
            let error = format!("no {MORE_SEPARATOR} to end the note's description");
            cx.report(Diagnostic::error(note.path(), error));
        }
        let (note, tree) =
            futures_util::join!(DocumentPage::load(cx, note), cx.get(rail_tree(section)));
        Self {
            section,
            note,
            tree,
        }
    }
}

/// The rail beside every note. It has no excerpts, so that editing one doesn't render every
/// note again.
#[query]
pub async fn rail_tree(cx: &Cx, section: SectionId) -> Vec<Branch> {
    let tree = cx.get(note_tree(section)).await;
    let notes = tree.notes();
    let summaries = notes.iter().map(|note| document_summary(*note));
    let summaries = cx.all(summaries).await;
    branches(&tree, &[], &notes.into_iter().zip(summaries).collect())
}

pub fn note<'a>(context: ViewContext<'a>, page: &NotePage) -> Element<'a> {
    let bump = context.bump;
    let NotePage {
        section,
        note,
        tree,
    } = page;
    let Rendered { article, contents } = document::render(bump, note);
    let rail = rail(bump, *section, note, tree, contents);

    frame::page(
        context,
        note.info(),
        html! { in bump;
            <div class="frame page-grid notes-layout">
                // Wide pages only: hides the rail. The script after it restores the reader's last
                // choice before the rail draws.
                <input r#type="checkbox" id="rail-hide" class="rail-hide-box sr-only" autocomplete="off" ariaLabel="Hide the notes index" />
                <script>"restoreRail()"</script>
                <label r#for="rail-hide" class="rail-show" title="Show the notes index">
                    <span class="rail-icon" ariaHidden="true"></span>
                </label>
                {rail}
                {article}
            </div>
        },
    )
}

/// A row of the notes rail: a note, or a folder that may have its own page.
#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    /// Ids of notes beneath a folder start with this; a note's is its id.
    pub path: DocumentId,
    pub label: String,
    pub route: Option<String>,
    /// Last touch of this note, or of the freshest note under this folder.
    pub at: Option<DateTime<Utc>>,
    pub children: Vec<Branch>,
}

/// A folder's children as rows of the rail: folders first, then notes, each by name. A folder
/// holding only its own page is a note. `path` is the folder's own, as slugs, and `summaries`
/// has every note.
fn branches(
    folder: &Folder,
    path: &[String],
    summaries: &HashMap<&DocumentFile, Arc<Summary>>,
) -> Vec<Branch> {
    let leaf = |note: &DocumentFile| {
        let summary = &summaries[note];
        Branch {
            path: summary.location.id.clone(),
            label: summary.title.clone(),
            route: Some(summary.url_path()),
            at: Some(summary.date()),
            children: vec![],
        }
    };
    let mut branches: Vec<Branch> = folder
        .children
        .values()
        .filter_map(|child| match child {
            Child::Folder(folder) if folder.is_leaf() => folder.page().map(leaf),
            Child::Folder(folder) => {
                let notes = folder.notes();
                if notes.is_empty() {
                    return None;
                }
                let path = [path, &[slugify(&folder.name)]].concat();
                let dates = notes.iter().map(|note| summaries[*note].date());
                Some(Branch {
                    label: folder.name.clone(),
                    route: folder.page().map(|note| note.location().url_path()),
                    at: dates.max(),
                    children: branches(folder, &path, summaries),
                    path,
                })
            }
            Child::Leaf(Leaf::Note(note)) => Some(leaf(note)),
            Child::Leaf(Leaf::Redirect(_)) => None,
        })
        .filter(|b| !b.label.trim().is_empty())
        .collect();
    branches.sort_by_cached_key(|b| (b.children.is_empty(), b.label.to_lowercase()));
    branches
}

// --- Private implementation details ---

fn rail<'a>(
    bump: &'a Bump,
    section: SectionId,
    current: &DocumentPage,
    tree: &[Branch],
    contents: Option<Element<'a>>,
) -> Element<'a> {
    // Notes with child pages keep the tree open on narrow screens.
    let open = (!current.children.is_empty()).then(|| paxhtml::Attribute::boolean(bump, "checked"));
    html! { in bump;
        <nav ariaLabel={section.title} class="notes-rail stack">
            <div class="rail-heading">
                <A href={Route::Section(section).url()}>"Index"</A>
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
                {level(bump, tree, &current.summary.location.id)}
                // Shown when the filter matches nothing.
                <p class="rail-empty" role="status" hidden>"nothing by that name"</p>
            </div>

            {contents.map(|contents| html! { in bump;
                <div class="notes-rail-toc">
                    // Not a heading: the rail precedes the page's h1.
                    <p class="aside-heading">{CONTENTS}</p>
                    {contents}
                </div>
            })}
        </nav>
    }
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

/// The age is written as a month, which script turns into a relative time.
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
    use crate::site::tests::{TestSite, report};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_without_a_more_separator_is_an_error() {
        let site = TestSite::fixture();
        site.save("content/notes/A.md", "All of it.");
        assert_eq!(
            report(&site).await,
            ["error: content/notes/A.md: no <!-- more --> to end the note's description"]
        );
    }
}
