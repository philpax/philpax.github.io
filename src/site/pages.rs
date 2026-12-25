//! The pages. Each first gathers everything it shows, and then renders it in one go: the
//! elements of a page live in an arena, which can't be held while waiting for something.

use std::{collections::BTreeMap, path::PathBuf};

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;
use paxsite_content::{HERO_IMAGE, HERO_TEXT, Location, SitePage, Stream, Tag};
use paxsite_engine::{Cx, Level, Query};

use super::{
    Dir, Head, Rendered, Settings, Stamp,
    catalogue::Catalogue,
    documents::{Declared, DocumentBody, DocumentFile},
    files::Text,
    links::RedirectTarget,
    listings::{LISTED_LEVEL, RailTree, RecentNotes, listed},
    music::MostListened,
    notes::{NoteChildren, NoteFolders},
    posts::Posts,
    resolve::{RESOLVE_LEVEL, resolve},
    summaries::DocumentSummary,
    tags::{CanonicalTag, TagDescription, TagIndex, TagMembers, TagsFile},
};
use crate::{
    diagnostics::{Diagnostic, Diagnostics},
    markdown::{self, Resolved},
    route::Route,
    views::{
        self, ViewContext,
        data::{DocumentPage, FrontPage, TagPage, needs_of_list},
    },
};

/// A page of the site.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Page {
    Front,
    /// The list of a stream's posts.
    Stream(Stream),
    Tags,
    Tag(Tag),
    /// Leads from an old name of a tag to the tag.
    TagAlias(Tag),
    /// A post, an update or a note.
    Document(DocumentFile),
    /// Leads from the address that a document's title gives to its own.
    Alternate(DocumentFile),
    /// A note that only redirects.
    Redirect(DocumentFile),
    Credits,
    NotFound,
    /// Leads to the front page, from [`OLD_ABOUT`].
    About,
}

/// Every page, by the path of its file from the root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Pages;

impl Query for Pages {
    type Output = BTreeMap<PathBuf, Page>;
    const LEVEL: Level = Level::above(&[
        Catalogue::LEVEL,
        TagIndex::LEVEL,
        TagsFile::LEVEL,
        DocumentSummary::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let documents = cx.get(Catalogue).await;
        let tags = cx.get(TagIndex).await;
        let aliases = &cx.get(TagsFile).await.config.aliases;

        // Where two share a path, the first is kept. A redirect must not take the place of
        // what it could lead to.
        let mut pages = BTreeMap::new();
        let mut add = |path: PathBuf, page| {
            pages.entry(path).or_insert(page);
        };
        for stream in Stream::ALL {
            add(Route::Stream(stream).output(), Page::Stream(stream));
        }
        for (route, page) in [
            (Route::Front, Page::Front),
            (Route::Tags, Page::Tags),
            (Route::Credits, Page::Credits),
            (Route::NotFound, Page::NotFound),
        ] {
            add(route.output(), page);
        }
        add(OLD_ABOUT.into(), Page::About);
        for tag in tags.keys() {
            add(Route::Tag(tag.clone()).output(), Page::Tag(tag.clone()));
        }
        for document in &documents.in_sections {
            let page = Page::Document(document.clone());
            add(document.route().output(), page);
        }

        for (alias, tag) in aliases {
            if tags.contains_key(tag) {
                let route = Route::Tag(alias.clone());
                add(route.output(), Page::TagAlias(alias.clone()));
            }
        }
        for redirect in &documents.redirects {
            let page = Page::Redirect(redirect.clone());
            add(redirect.route().output(), page);
        }
        let summaries = documents.in_sections.iter().cloned().map(DocumentSummary);
        let summaries = cx.all(summaries).await;
        for (document, summary) in documents.in_sections.iter().zip(summaries) {
            if let Some(id) = document.location().alternate_id(&summary.title) {
                let alternate = Location {
                    id,
                    ..document.location().clone()
                };
                let page = Page::Alternate(document.clone());
                add(Route::of(&alternate).output(), page);
            }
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
        CanonicalTag::LEVEL,
        RedirectTarget::LEVEL,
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
                render(&cx, &Resolved::default(), vec![], |context| {
                    views::tags::index(context, &tags)
                })
            }
            Page::Tag(tag) => {
                let documents = cx.get(TagMembers(tag.clone())).await;
                let page = TagPage {
                    description: Option::clone(&*cx.get(TagDescription(tag.clone())).await),
                    documents: listed(&cx, &documents).await,
                    tag,
                };
                let resolved = resolve(&cx, page.needs()).await;
                render(&cx, &resolved, vec![], |context| {
                    views::tags::tag(context, &page)
                })
            }
            Page::TagAlias(alias) => {
                let tag = cx.get(CanonicalTag(alias)).await;
                redirect(&cx, &Route::Tag(tag.as_ref().clone()))
            }
            Page::Document(file) => document(&cx, file).await,
            Page::Alternate(file) => redirect(&cx, &file.route()),
            Page::Redirect(file) => match &*cx.get(RedirectTarget(file.clone())).await {
                Ok(target) => redirect(&cx, target),
                Err(error) => Rendered::failed(Diagnostic::error(file.path(), error)),
            },
            Page::Credits => {
                let credits = DocumentFile::of_page(SitePage::Credits);
                let page = document_page(&cx, credits.clone(), None).await;
                let resolved = resolve(&cx, page.needs()).await;
                let errors = unreadable(&cx, &credits).await;
                render(&cx, &resolved, errors, |context| {
                    views::credits::index(context, &page)
                })
            }
            Page::NotFound => {
                let resolved = Resolved::default();
                render(&cx, &resolved, vec![], views::not_found::index)
            }
            Page::About => redirect(&cx, &Route::Front),
        }
    }
}

/// When the site is from: the commit that is checked out, if there is one.
pub fn generation_date<Q: Query>(cx: &Cx<Q>) -> DateTime<Utc> {
    match cx.input(Head) {
        Some(head) => head.time,
        None => cx
            .input(Settings)
            .map_or(DateTime::UNIX_EPOCH, |settings| settings.started),
    }
}

// --- Private implementation details ---

/// Where a page about the site used to be, which is now on the front page.
const OLD_ABOUT: &str = "about/index.html";

/// The list of a stream's posts.
async fn index<Q: Query>(cx: &Cx<Q>, stream: Stream) -> Rendered {
    let documents = listed(cx, &cx.get(Posts(stream)).await).await;
    let resolved = resolve(cx, needs_of_list(&documents)).await;
    render(cx, &resolved, vec![], |context| {
        views::stream::index(context, stream, &documents)
    })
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
    let resolved = resolve(cx, page.needs()).await;
    let errors = unreadable(cx, &about).await;
    render(cx, &resolved, errors, |context| {
        views::frontpage::index(context, &page)
    })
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
    let resolved = resolve(cx, page.needs()).await;
    if is_note {
        let rail = cx.get(RailTree).await;
        return render(cx, &resolved, errors, |context| {
            views::notes::note(context, &page, &rail)
        });
    }
    render(cx, &resolved, errors, |context| {
        views::stream::post(context, &page)
    })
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

fn redirect<Q: Query>(cx: &Cx<Q>, to: &Route) -> Rendered {
    render(cx, &Resolved::default(), vec![], |context| {
        views::page::redirect(context.bump, to)
    })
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

/// Renders a page from what was gathered for it, and from the `errors` met in doing so.
fn render<Q: Query>(
    cx: &Cx<Q>,
    resolved: &Resolved,
    errors: Vec<Diagnostic>,
    view: impl for<'a> FnOnce(ViewContext<'a>) -> paxhtml::Document<'a>,
) -> Rendered {
    let bump = Bump::new();
    let found = Diagnostics::default();
    let document = view(ViewContext {
        bump: &bump,
        markdown: markdown::Context {
            diagnostics: &found,
            resolved,
        },
        generation_date: generation_date(cx),
    });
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
    use std::path::Path;

    use super::*;
    use crate::site::testing::{self, TestSite, post};

    /// Each of these posts has the title that is the other's address.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_redirect_does_not_take_the_place_of_a_page() {
        let site = TestSite::of(&[
            ("content/blog/a/index.md", &post("B", 1, "")),
            ("content/blog/b/index.md", &post("A", 1, "")),
            ("content/blog/c/index.md", &post("Another", 1, "")),
        ]);
        let pages = site.get(Pages).await;
        let at = |path: &str| pages.get(Path::new(path)).cloned();
        let document = |path: &str| Some(Page::Document(testing::document(path)));
        assert_eq!(at("blog/a/index.html"), document("content/blog/a/index.md"));
        assert_eq!(at("blog/b/index.html"), document("content/blog/b/index.md"));
        assert_eq!(
            at("blog/another/index.html"),
            Some(Page::Alternate(testing::document(
                "content/blog/c/index.md"
            )))
        );
    }
}
