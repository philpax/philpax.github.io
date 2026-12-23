//! The notes section: a rail beside every note, doubling as the index. The tree and
//! (on narrow pages) the rail itself open and close without script, via checkboxes, as
//! does hiding the rail on wide pages; script adds the filter and note ages, and
//! remembers whether the rail is hidden.

use paxhtml::bumpalo::Bump;

use paxsite_content::DocumentId;

use super::{
    data::{Branch, DocumentPage},
    *,
};
use crate::views::{
    components::display_timestamp,
    document::{self, Body},
};

/// A note beside the rail, which has `tree` in it.
pub fn note<'a>(
    context: ViewContext<'a>,
    note: &DocumentPage,
    tree: &[Branch],
) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let summary = &note.summary;
    if !note.body.has_separator {
        context.diagnostics.error(
            &summary.source_path,
            format!(
                "no {} to end the note's description",
                paxsite_content::MORE_SEPARATOR
            ),
        );
    }

    let body = Body::new(context, note);
    let rail = rail(context, note, tree, body.toc.clone());

    layout(
        context,
        SocialMeta {
            title: Some(summary.title.clone()),
            description: Some(crate::markdown::plain_text(&note.body.description)),
            url: Some(
                summary
                    .location
                    .route_path()
                    .abs_url(context.website_base_url),
            ),
            type_: Some("website".to_string()),
            article_modified_time: summary.datetime,
            article_tag: summary.tags.as_ref().map(|tags| tags.join(", ")),
            ..Default::default()
        }
        .with_preview(context.website_base_url, &summary.location.og_image_path()),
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
fn rail<'a>(
    context: ViewContext<'a>,
    current: &DocumentPage,
    tree: &[Branch],
    toc: Option<Element<'a>>,
) -> Element<'a> {
    let bump = context.bump;
    // Notes with child pages keep the tree open on narrow screens.
    let open = (!current.children.is_empty()).then(|| paxhtml::Attribute::boolean(bump, "checked"));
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
                {level(bump, tree, &current.summary.location.id)}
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
    use crate::views::testing::{self, document_page, render_document};

    #[test]
    fn a_note_without_a_more_separator_is_an_error() {
        let page = document_page(testing::note(&["A"]), "All of it.", None);
        let (html, errors) = render_document(|context| note(context, &page, &[]));
        assert!(html.contains("All of it."));
        assert_eq!(
            errors,
            ["error: content/notes/A.md: no <!-- more --> to end the note's description"]
        );
    }
}
