//! The pages. Each first gathers everything it shows, and then renders it in one go: the
//! elements of a page live in an arena, which can't be held while waiting for something.

use std::{collections::BTreeMap, path::PathBuf};

use paxhtml::bumpalo::Bump;
use paxsite_content::{HERO_IMAGE, HERO_TEXT, Location, SitePage, Stream};
use paxsite_engine::{Cx, Query, files, query};

use super::{
    catalogue::catalogue,
    context::generation_date,
    documents::{DocumentFile, declared, document_body},
    links::redirect_target,
    listings::{listed, rail_tree, recent_notes},
    music::most_listened,
    notes::{note_children, note_folders},
    outputs::{File, Output, Page, Rendered, by_path},
    posts::posts,
    resolve::resolve,
    summaries::document_summary,
    tags::{tag_description, tag_index, tag_members, tag_pages},
};
use crate::{
    diagnostics::{Diagnostic, Diagnostics},
    markdown,
    route::Route,
    views::{
        self, ViewContext,
        data::{DocumentPage, FrontPage, Gathered, NotePage, StreamPage, TagPage, TagsPage},
    },
};

/// Every page, by the path of its file from the root of the output. Unlike
/// [`super::outputs::outputs`], this doesn't wait for the other files.
#[query]
pub async fn pages(cx: &Cx) -> BTreeMap<PathBuf, File> {
    let (documents, tags) = futures_util::join!(cx.get(document_pages()), cx.get(tag_pages()));
    let others = documents.iter().chain(&*tags).cloned();
    by_path(cx, site_pages().into_iter().chain(others))
}

impl Query for Page {
    type Output = Rendered;

    async fn run(self, cx: &Cx) -> Self::Output {
        match self {
            Page::Front => front(cx).await,
            Page::Stream(stream) => index(cx, stream).await,
            Page::Tags => {
                let index = cx.get(tag_index()).await;
                let tags: Vec<_> = (index.iter())
                    .map(|(tag, documents)| (tag.clone(), documents.len()))
                    .collect();
                render(cx, TagsPage(tags), views::tags::index).await
            }
            Page::Tag(tag) => {
                let documents = cx.get(tag_members(tag.clone())).await;
                let page = TagPage {
                    description: Option::clone(&*cx.get(tag_description(tag.clone())).await),
                    documents: listed(cx, &documents).await,
                    tag,
                };
                render(cx, page, views::tags::tag).await
            }
            Page::Document(file) => document(cx, file).await,
            Page::Credits => {
                let credits = DocumentFile::of_page(SitePage::Credits);
                let page = document_page(cx, credits, None).await;
                render(cx, page, views::credits::index).await
            }
            Page::NotFound => render(cx, (), views::not_found::index).await,
            Page::Moved(route) => render(cx, route, views::page::redirect).await,
        }
    }
}

// --- Private implementation details ---

/// The pages that are there whatever documents there are.
fn site_pages() -> Vec<File> {
    let others = [Page::Front, Page::Tags, Page::Credits, Page::NotFound];
    let pages = Stream::ALL.map(Page::Stream).into_iter().chain(others);
    let about = Output::page(Page::Moved(Route::Front));
    pages
        .map(|page| File::page(page, None))
        .chain([File::new(OLD_ABOUT, about, None)])
        .collect()
}

/// The page of each document in a section, and what leads to it from elsewhere: notes that only
/// redirect, and the address that its title gives if that is another.
#[query]
async fn document_pages(cx: &Cx) -> Vec<File> {
    let documents = cx.get(catalogue()).await;
    let own = documents.in_sections.iter();
    let own =
        own.map(|document| File::page(Page::Document(document.clone()), Some(document.path())));
    let mut pages: Vec<_> = own.collect();
    let targets = cx
        .all(documents.redirects.iter().map(redirect_target))
        .await;
    for (redirect, target) in documents.redirects.iter().zip(targets) {
        if let Some(target) = &*target {
            let page = Output::page(Page::Moved(target.clone()));
            let path = redirect.route().output();
            pages.push(File::new(path, page, Some(redirect.path())));
        }
    }
    let summaries = cx
        .all(documents.in_sections.iter().map(document_summary))
        .await;
    for (document, summary) in documents.in_sections.iter().zip(summaries) {
        if let Some(id) = document.location().alternate_id(&summary.title) {
            let alternate = Location {
                id,
                ..document.location().clone()
            };
            let page = Output::page(Page::Moved(document.route()));
            pages.push(File {
                yields: true,
                ..File::new(Route::of(&alternate).output(), page, Some(document.path()))
            });
        }
    }
    pages
}

/// Where a page about the site used to be, which is now on the front page.
const OLD_ABOUT: &str = "about/index.html";

async fn index(cx: &Cx, stream: Stream) -> Rendered {
    let posts = listed(cx, &cx.get(posts(stream)).await).await;
    let page = StreamPage { stream, posts };
    render(cx, page, views::stream::index).await
}

async fn front(cx: &Cx) -> Rendered {
    let about = DocumentFile::of_page(SitePage::About);
    let newest = async |stream, count: usize| {
        let all = cx.get(posts(stream)).await;
        listed(cx, &all[..all.len().min(count)]).await
    };
    // At once: reading the music library takes longer than most pages do.
    let (listening, introduction, posts, updates, notes) = futures_util::join!(
        cx.get(most_listened()),
        cx.get(document_body(about)),
        newest(Stream::Blog, 3),
        newest(Stream::Updates, 5),
        async { listed(cx, &cx.get(recent_notes()).await).await }
    );
    let page = FrontPage {
        about: introduction,
        posts,
        updates,
        notes,
        listening,
    };
    render(cx, page, views::frontpage::index).await
}

async fn document(cx: &Cx, file: DocumentFile) -> Rendered {
    if cx.get(declared(&file)).await.is_none() {
        return Rendered::default();
    }
    let hero_alt = match hero_alt(cx, &file).await {
        Ok(alt) => alt,
        Err(error) => {
            cx.report(error);
            return Rendered::default();
        }
    };
    let is_note = file.is_note();
    let page = document_page(cx, file, hero_alt).await;
    match is_note {
        true => {
            let tree = cx.get(rail_tree()).await;
            let page = NotePage { note: page, tree };
            render(cx, page, views::notes::note).await
        }
        false => render(cx, page, views::stream::post).await,
    }
}

async fn document_page(cx: &Cx, file: DocumentFile, hero_alt: Option<String>) -> DocumentPage {
    let children = cx.get(note_children(&file)).await;
    DocumentPage {
        summary: cx.get(document_summary(&file)).await,
        body: cx.get(document_body(&file)).await,
        hero_alt,
        folders: cx.get(note_folders(file)).await,
        children: cx.all(children.iter().map(document_summary)).await,
    }
}

/// The description of the image that heads a document's page, if there is one beside it.
async fn hero_alt(cx: &Cx, file: &DocumentFile) -> Result<Option<String>, Diagnostic> {
    let directory = file.directory();
    if !*cx.get(files::exists(directory.join(HERO_IMAGE))).await {
        return Ok(None);
    }
    match &*cx.get(files::text(directory.join(HERO_TEXT))).await {
        Ok(alt) => Ok(Some(alt.clone())),
        Err(error) => Err(Diagnostic::error(
            file.path(),
            format!("no description of {HERO_IMAGE} in {HERO_TEXT}: {error}"),
        )),
    }
}

/// Renders a page from what was `gathered` for it. The view is no closure, so it can only show what
/// is in there, which is what is looked up.
async fn render<G: Gathered>(
    cx: &Cx,
    gathered: G,
    view: for<'a> fn(ViewContext<'a>, &G) -> paxhtml::Document<'a>,
) -> Rendered {
    let resolved = resolve(cx, &gathered).await;
    let generation_date = generation_date(cx).await;
    let bump = Bump::new();
    let found = Diagnostics::default();
    let context = ViewContext {
        bump: &bump,
        markdown: markdown::Context {
            diagnostics: &found,
            resolved: &resolved,
        },
        generation_date,
    };
    let html = view(context, &gathered)
        .write_to_string()
        .expect("writing to memory succeeds");
    Rendered::checked(cx, html, found.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        outputs,
        tests::{TestSite, document, errors_after, post, problems, report},
    };

    /// Each of the first two has the title that is the other's address.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_redirect_does_not_take_the_place_of_a_page() {
        let site = TestSite::fixture();
        for (slug, title) in [("a", "B"), ("b", "A"), ("c", "Another"), ("d", "Another")] {
            site.save(
                format!("content/blog/{slug}/index.md"),
                post(title, 1, "draft = true"),
            );
        }
        let outputs = site.get(outputs()).await;
        let at = |path: &str| outputs[&PathBuf::from(path)].clone();
        let of = |slug: &str| document(&format!("content/blog/{slug}/index.md"));
        for slug in ["a", "b"] {
            let page = Output::page(Page::Document(of(slug)));
            assert_eq!(at(&format!("blog/{slug}/index.html")), page);
        }
        let moved = Output::page(Page::Moved(of("c").route()));
        assert_eq!(at("blog/another/index.html"), moved);
        // Only the two whose titles give the same address are reported.
        assert_eq!(
            report(&site).await,
            [
                "warning: content/blog/d/index.md: /blog/another/, the address that its title gives, \
                 already leads to content/blog/c/index.md"
            ]
        );
    }

    /// Every page that shows a document or a tag has something of each to look up.
    #[tokio::test(flavor = "multi_thread")]
    async fn whatever_markdown_refers_to_is_looked_up_on_every_page() {
        let site = TestSite::fixture();
        let markdown = "`rs:Some(1)` and [a link](Gone.md)";
        let more = format!("short = '{markdown}'\n[taxonomies]\ntags = [\"news\"]");
        for path in ["blog", "updates"] {
            let path = format!("content/{path}/new/index.md");
            site.save(path, post(markdown, 31, &more));
        }
        let credits = format!("+++\ntitle = '{markdown}'\n+++\n{markdown}");
        site.save("content/credits.md", credits);
        site.save(
            "content/about.md",
            format!("+++\ntitle = \"About\"\n+++\n{markdown}"),
        );
        let tags = site.files().text("content/tags.toml");
        site.save("content/tags.toml", tags.replace("Short reports", markdown));

        for page in [
            Page::Front,
            Page::Stream(Stream::Blog),
            Page::Stream(Stream::Updates),
            Page::Tag("news".into()),
            Page::Document(document("content/blog/new/index.md")),
            Page::Credits,
        ] {
            let rendered = site.get(page.clone()).await;
            assert_eq!(problems(&site, page.clone()).await, [""; 0], "{page:?}");
            let html = rendered.text.unwrap();
            assert!(html.contains("Gone.md") && html.contains("<a-"), "{page:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn redirects_that_lead_nowhere() {
        for (target, error) in [
            ("Gone.md", "where there is no page"),
            (
                "Projects/Engine.md#parts",
                "but can only lead to a whole page",
            ),
        ] {
            let redirect = format!("#REDIRECT={target}");
            let errors = errors_after(|site| site.save("content/notes/Old.md", redirect)).await;
            let error = format!("it redirects to {target:?}, {error}");
            assert_eq!(errors, [format!("error: content/notes/Old.md: {error}")]);
        }
    }
}
