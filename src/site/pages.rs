//! The pages. Each first gathers everything it shows, and then renders it in one go: the
//! elements of a page live in an arena, which can't be held while waiting for something.

use std::{collections::BTreeMap, path::PathBuf};

use paxhtml::bumpalo::Bump;
use paxsite_content::{HERO_IMAGE, HERO_TEXT, Location, SitePage, Stream};
use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    documents::{Declared, DocumentBody, DocumentFile},
    files::Text,
    inputs::{Dir, Stamp, generation_date},
    links::RedirectTarget,
    listings::{LISTED_LEVEL, RailTree, RecentNotes, listed},
    music::MostListened,
    notes::{NoteChildren, NoteFolders},
    outputs::{Output, Page, Part, Rank, Rendered, TextOutput},
    posts::Posts,
    resolve::{RESOLVE_LEVEL, resolve},
    summaries::DocumentSummary,
    tags::{TagDescription, TagIndex, TagMembers, TagPages},
};
use crate::{
    diagnostics::{Diagnostic, Diagnostics},
    markdown,
    route::Route,
    section::Section,
    views::{
        self, ViewContext,
        data::{DocumentPage, FrontPage, Gathered, NotePage, StreamPage, TagPage, TagsPage},
    },
};

/// Every page, by the path of its file from the root of the output. It is known before all of the
/// other files are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Pages;

impl Query for Pages {
    type Output = BTreeMap<PathBuf, Page>;
    const LEVEL: Level = Level::above(&[AllPages::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let pages = cx.get(AllPages).await;
        let pages = pages.outputs().filter_map(|(path, output)| match output {
            Output::Text(TextOutput::Page(page)) => Some((path.clone(), page.clone())),
            _ => None,
        });
        pages.collect()
    }
}

/// The pages, before they are put together with the rest of the site.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AllPages;

impl Query for AllPages {
    type Output = Part;
    const LEVEL: Level = Level::above(&[DocumentPages::LEVEL, TagPages::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let (documents, tags) = futures_util::join!(cx.get(DocumentPages), cx.get(TagPages));
        let mut pages = site_pages();
        pages.merge(&documents);
        pages.merge(&tags);
        #[cfg(feature = "dump_tree")]
        {
            let mut trees = Part::default();
            for (path, output) in pages.outputs() {
                if let Output::Text(TextOutput::Page(page)) = output {
                    let tree = Output::Text(TextOutput::Tree(page.clone()));
                    trees.add(path.with_extension("json"), Rank::Own, tree, None);
                }
            }
            pages.merge(&trees);
        }
        pages
    }
}

impl Query for Page {
    type Output = Rendered;
    const LEVEL: Level = Level::above(&[
        TagIndex::LEVEL,
        TagMembers::LEVEL,
        TagDescription::LEVEL,
        Posts::LEVEL,
        MostListened::LEVEL,
        RecentNotes::LEVEL,
        DocumentBody::LEVEL,
        DocumentSummary::LEVEL,
        Declared::LEVEL,
        Text::LEVEL,
        RailTree::LEVEL,
        NoteChildren::LEVEL,
        NoteFolders::LEVEL,
        LISTED_LEVEL,
        RESOLVE_LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match self {
            Page::Front => front(&cx).await,
            Page::Stream(stream) => index(&cx, stream).await,
            Page::Tags => {
                let index = cx.get(TagIndex).await;
                let tags: Vec<_> = (index.iter())
                    .map(|(tag, documents)| (tag.clone(), documents.len()))
                    .collect();
                render(&cx, vec![], TagsPage(tags), views::tags::index).await
            }
            Page::Tag(tag) => {
                let documents = cx.get(TagMembers(tag.clone())).await;
                let page = TagPage {
                    description: Option::clone(&*cx.get(TagDescription(tag.clone())).await),
                    documents: listed(&cx, &documents).await,
                    tag,
                };
                render(&cx, vec![], page, views::tags::tag).await
            }
            Page::Document(file) => document(&cx, file).await,
            Page::Credits => {
                let credits = DocumentFile::of_page(SitePage::Credits);
                let errors = unreadable(&cx, &credits).await;
                let page = document_page(&cx, credits, None).await;
                render(&cx, errors, page, views::credits::index).await
            }
            Page::NotFound => render(&cx, vec![], (), views::not_found::index).await,
            Page::Moved(route) => render(&cx, vec![], route, views::page::redirect).await,
        }
    }
}

// --- Private implementation details ---

/// The pages that are there whatever documents there are.
fn site_pages() -> Part {
    let mut pages = Part::default();
    let streams = Stream::ALL.map(|stream| {
        let route = Route::Section(Section::Stream(stream));
        (route, Page::Stream(stream))
    });
    let others = [
        (Route::Front, Page::Front),
        (Route::Section(Section::Tags), Page::Tags),
        (Route::Section(Section::Credits), Page::Credits),
        (Route::NotFound, Page::NotFound),
    ];
    for (route, page) in streams.into_iter().chain(others) {
        pages.add(route.output(), Rank::Own, Output::page(page), None);
    }
    let about = Output::page(Page::Moved(Route::Front));
    pages.add(OLD_ABOUT.into(), Rank::Own, about, None);
    pages
}

/// The page of each document in a section, and what leads to it from elsewhere: notes that only
/// redirect, and the address that its title gives if that is another.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DocumentPages;

impl Query for DocumentPages {
    type Output = Part;
    const LEVEL: Level = Level::above(&[
        Catalogue::LEVEL,
        RedirectTarget::LEVEL,
        DocumentSummary::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut pages = Part::default();
        let documents = cx.get(Catalogue).await;
        for document in &documents.in_sections {
            let page = Output::page(Page::Document(document.clone()));
            let path = document.route().output();
            pages.add(path, Rank::Own, page, Some(document.path()));
        }
        let targets = documents.redirects.iter().cloned().map(RedirectTarget);
        let targets = cx.all(targets).await;
        for (redirect, target) in documents.redirects.iter().zip(targets) {
            match &*target {
                Ok(target) => {
                    let page = Output::page(Page::Moved(target.clone()));
                    let path = redirect.route().output();
                    pages.add(path, Rank::Own, page, Some(redirect.path()));
                }
                Err(error) => pages.gap(Diagnostic::error(redirect.path(), error)),
            }
        }
        let summaries = documents.in_sections.iter().cloned().map(DocumentSummary);
        let summaries = cx.all(summaries).await;
        for (document, summary) in documents.in_sections.iter().zip(summaries) {
            if let Some(id) = document.location().alternate_id(&summary.title) {
                let alternate = Location {
                    id,
                    ..document.location().clone()
                };
                let path = Route::of(&alternate).output();
                let page = Output::page(Page::Moved(document.route()));
                pages.add(path, Rank::Alternate, page, Some(document.path()));
            }
        }
        pages
    }
}

/// Where a page about the site used to be, which is now on the front page.
const OLD_ABOUT: &str = "about/index.html";

/// The list of a stream's posts.
async fn index<Q: Query>(cx: &Cx<Q>, stream: Stream) -> Rendered {
    let posts = listed(cx, &cx.get(Posts(stream)).await).await;
    let page = StreamPage { stream, posts };
    render(cx, vec![], page, views::stream::index).await
}

async fn front<Q: Query>(cx: &Cx<Q>) -> Rendered {
    let about = DocumentFile::of_page(SitePage::About);
    let newest = async |stream, count: usize| {
        let all = cx.get(Posts(stream)).await;
        listed(cx, &all[..all.len().min(count)]).await
    };
    // At once: reading the music library takes longer than most pages do.
    let (listening, introduction, posts, updates, notes) = futures_util::join!(
        cx.get(MostListened),
        cx.get(DocumentBody(about.clone())),
        newest(Stream::Blog, 3),
        newest(Stream::Updates, 5),
        async { listed(cx, &cx.get(RecentNotes).await).await }
    );
    let page = FrontPage {
        about: introduction,
        posts,
        updates,
        notes,
        listening,
    };
    let errors = unreadable(cx, &about).await;
    render(cx, errors, page, views::frontpage::index).await
}

/// A post's, an update's or a note's own page.
async fn document<Q: Query>(cx: &Cx<Q>, file: DocumentFile) -> Rendered {
    let errors = unreadable(cx, &file).await;
    if !errors.is_empty() {
        return Rendered::new(String::new(), errors);
    }
    let (hero_alt, errors) = match hero_alt(cx, &file).await {
        Ok(alt) => (alt, vec![]),
        Err(error) => (None, vec![error]),
    };
    let is_note = file.is_note();
    let page = document_page(cx, file, hero_alt).await;
    match is_note {
        true => {
            let tree = cx.get(RailTree).await;
            let page = NotePage { note: page, tree };
            render(cx, errors, page, views::notes::note).await
        }
        false => render(cx, errors, page, views::stream::post).await,
    }
}

async fn document_page<Q: Query>(
    cx: &Cx<Q>,
    file: DocumentFile,
    hero_alt: Option<String>,
) -> DocumentPage {
    let children = cx.get(NoteChildren(file.clone())).await;
    let children = children.iter().cloned().map(DocumentSummary);
    DocumentPage {
        summary: cx.get(DocumentSummary(file.clone())).await,
        body: cx.get(DocumentBody(file.clone())).await,
        hero_alt,
        folders: cx.get(NoteFolders(file)).await,
        children: cx.all(children).await,
    }
}

/// Why a document can't be read, if it's there. That one is missing is not its page's error.
async fn unreadable<Q: Query>(cx: &Cx<Q>, file: &DocumentFile) -> Vec<Diagnostic> {
    if cx.input(Stamp(file.path().to_path_buf())).is_none() {
        return vec![];
    }
    match &*cx.get(Declared(file.clone())).await {
        Ok(_) => vec![],
        Err(error) => vec![Diagnostic::error(file.path(), error)],
    }
}

/// The description of the image that heads a document's page, if there is one beside it.
async fn hero_alt<Q: Query>(cx: &Cx<Q>, file: &DocumentFile) -> Result<Option<String>, Diagnostic> {
    let directory = file.directory();
    let beside = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
    if !beside.contains_key(HERO_IMAGE) {
        return Ok(None);
    }
    match &*cx.get(Text(directory.join(HERO_TEXT))).await {
        Ok(alt) => Ok(Some(alt.clone())),
        Err(error) => Err(Diagnostic::error(
            file.path(),
            format!("no description of {HERO_IMAGE} in {HERO_TEXT}: {error}"),
        )),
    }
}

/// Renders a page from what was `gathered` for it, and from the `errors` met in doing so. The view
/// is no closure, so it can only show what is in there, which is what is looked up.
async fn render<Q: Query, G: Gathered>(
    cx: &Cx<Q>,
    errors: Vec<Diagnostic>,
    gathered: G,
    view: for<'a> fn(ViewContext<'a>, &G) -> paxhtml::Document<'a>,
) -> Rendered {
    let resolved = resolve(cx, &gathered).await;
    let bump = Bump::new();
    let found = Diagnostics::default();
    let context = ViewContext {
        bump: &bump,
        markdown: markdown::Context {
            diagnostics: &found,
            resolved: &resolved,
        },
        generation_date: generation_date(cx),
    };
    let document = view(context, &gathered);
    let html = document
        .write_to_string()
        .expect("writing to memory succeeds");
    Rendered {
        #[cfg(feature = "dump_tree")]
        tree: serde_json::to_string_pretty(&document).ok(),
        ..Rendered::new(html, [errors, found.take()].concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        Outputs,
        testing::{TestSite, document, errors_after, post, report},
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
        let outputs = site.get(Outputs).await;
        let at = |path: &str| outputs[&PathBuf::from(path)].clone();
        let of = |slug: &str| document(&format!("content/blog/{slug}/index.md"));
        for slug in ["a", "b"] {
            let page = Output::page(Page::Document(of(slug)));
            assert_eq!(at(&format!("blog/{slug}/index.html")), page);
        }
        let moved = Output::page(Page::Moved(of("c").route()));
        assert_eq!(at("blog/another/index.html"), moved);
        // Only of the two that would lead somewhere from one address is anything said.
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
        let tags = site.io().text("content/tags.toml");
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
            assert_eq!(rendered.diagnostics, [], "{page:?}");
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
