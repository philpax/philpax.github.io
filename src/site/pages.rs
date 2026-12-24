//! The pages. Each first gathers everything it shows, and then renders it in one go: the
//! elements of a page live in an arena, which can't be held while waiting for something.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;
use paxsite_content::{
    DocumentType, HERO_IMAGE, HERO_TEXT, Location, Stream, Tag, about_path, credits_path,
};
use paxsite_engine::{Cx, Query};

use super::{
    Dir, Head, Settings, Stamp,
    documents::{DocumentBody, Raw},
    files::Text,
    level,
    links::{RedirectTarget, resolve},
    listings::{
        Collection, DocumentPaths, NoteChildren, NoteFolders, NotePaths, RailTree, RecentNotes,
        TagIndex, TagMembers, listed, redirects,
    },
    music::MostListened,
    summaries::{CanonicalTag, DocumentSummary, TagDescription, TagsFile},
};
use crate::{
    Route, RoutePath,
    diagnostics::{Diagnostic, Diagnostics},
    resolved::Resolved,
    views::{
        self, ViewContext, ViewContextBase,
        data::{DocumentPage, FrontPage, TagPage, needs_of_list},
    },
};

/// A page of the site.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Page {
    Front,
    Blog,
    Updates,
    Tags,
    Tag(Tag),
    /// Leads from an old name of a tag to the tag.
    TagAlias(Tag),
    /// A post, an update or a note, by the path of its file.
    Document(PathBuf),
    /// Leads from the address that a document's title gives to its own.
    Alternate(PathBuf),
    /// A note that only redirects.
    Redirect(PathBuf),
    Credits,
    NotFound,
    /// Leads to the front page, from where a page about the site used to be.
    About,
}

/// Every page, by the path of its file from the root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Pages;

impl Query for Pages {
    type Output = BTreeMap<PathBuf, Page>;
    const LEVEL: u32 = level::LIST + 2;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(DocumentPaths).await;
        let tags = cx.get(TagIndex).await;
        let aliases = &cx.get(TagsFile).await.config.aliases;
        let note_redirects = redirects(&*cx.get(NotePaths).await);
        let summaries = cx
            .all(paths.iter().cloned().map(DocumentSummary).collect())
            .await;

        // Where two share a path, the first is kept. A redirect must not take the place of
        // what it could lead to.
        let mut pages = BTreeMap::new();
        let mut add = |route: RoutePath, page| {
            let path = route.file_path(Path::new(""));
            pages.entry(path).or_insert(page);
        };
        for (route, page) in [
            (Route::Index, Page::Front),
            (Route::Blog, Page::Blog),
            (Route::Updates, Page::Updates),
            (Route::Tags, Page::Tags),
            (Route::Credits, Page::Credits),
            (Route::NotFound, Page::NotFound),
            (Route::DeprecatedAbout, Page::About),
        ] {
            add(route.route_path(), page);
        }
        for tag in tags.keys() {
            let route = Route::Tag {
                tag_id: tag.clone(),
            };
            add(route.route_path(), Page::Tag(tag.clone()));
        }
        // The pages about the site and its credits are above.
        let documents =
            (summaries.iter()).filter(|summary| summary.document_type() != DocumentType::Page);
        for summary in documents.clone() {
            let page = Page::Document(summary.source_path.clone());
            add(summary.location.route_path(), page);
        }

        for (alias, tag) in aliases {
            if tags.contains_key(tag) {
                let route = Route::Tag {
                    tag_id: alias.clone(),
                };
                add(route.route_path(), Page::TagAlias(alias.clone()));
            }
        }
        for path in note_redirects {
            if let Some(location) = Location::of(&path) {
                add(location.route_path(), Page::Redirect(path));
            }
        }
        for summary in documents {
            if let Some(id) = summary.location.alternate_id(&summary.title) {
                let alternate = Location {
                    id,
                    ..summary.location.clone()
                };
                let page = Page::Alternate(summary.source_path.clone());
                add(alternate.route_path(), page);
            }
        }
        pages
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rendered {
    /// The HTML, or a feed's XML. `None` if there are errors: such a page can't be published.
    pub text: Option<String>,
    /// The page's elements as JSON.
    #[cfg(feature = "dump_tree")]
    pub tree: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Query for Page {
    type Output = Rendered;
    const LEVEL: u32 = level::PAGE;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match self {
            Page::Front => front(&cx).await,
            Page::Blog => index(&cx, Stream::Blog).await,
            Page::Updates => index(&cx, Stream::Updates).await,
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
                render(&cx, &Resolved::default(), vec![], |context| {
                    views::tags::tag_alias_redirect(context, &tag)
                })
            }
            Page::Document(path) => document(&cx, path).await,
            Page::Alternate(path) => match Location::of(&path) {
                Some(target) => redirect(&cx, &target),
                None => failed(Diagnostic::error(path, "no document can be here")),
            },
            Page::Redirect(path) => match &*cx.get(RedirectTarget(path.clone())).await {
                Ok(target) => redirect(&cx, target),
                Err(error) => failed(Diagnostic::error(path, error)),
            },
            Page::Credits => {
                let path = credits_path();
                let page = document_page(&cx, path.clone(), None).await;
                let resolved = resolve(&cx, page.needs()).await;
                let errors = unreadable(&cx, path).await;
                render(&cx, &resolved, errors, |context| {
                    views::credits::index(context, &page)
                })
            }
            Page::NotFound => {
                let resolved = Resolved::default();
                render(&cx, &resolved, vec![], views::not_found::index)
            }
            Page::About => render(&cx, &Resolved::default(), vec![], |context| {
                let home = Route::Index.url_path();
                views::redirect(context.bump, context.website_base_url, &home, None)
            }),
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

/// The list of a stream's posts.
async fn index<Q: Query>(cx: &Cx<Q>, stream: Stream) -> Rendered {
    let documents = listed(cx, &cx.get(Collection(stream)).await).await;
    let resolved = resolve(cx, needs_of_list(&documents)).await;
    render(cx, &resolved, vec![], |context| match stream {
        Stream::Blog => views::blog::index(context, &documents),
        Stream::Updates => views::updates::index(context, &documents),
    })
}

async fn front<Q: Query>(cx: &Cx<Q>) -> Rendered {
    let newest = async |stream, count: usize| {
        let all = cx.get(Collection(stream)).await;
        listed(cx, &all[..all.len().min(count)]).await
    };
    // At once: reading the music library takes longer than most pages do.
    let (listening, about, posts, updates, notes) = futures_util::join!(
        cx.get(MostListened),
        cx.get(DocumentBody(about_path())),
        newest(Stream::Blog, 3),
        newest(Stream::Updates, 5),
        async { listed(cx, &cx.get(RecentNotes).await).await }
    );
    let page = FrontPage {
        about,
        posts,
        updates,
        notes,
        listening,
    };
    let resolved = resolve(cx, page.needs()).await;
    let errors = unreadable(cx, about_path()).await;
    render(cx, &resolved, errors, |context| {
        views::frontpage::index(context, &page)
    })
}

/// A post's, an update's or a note's own page.
async fn document<Q: Query>(cx: &Cx<Q>, path: PathBuf) -> Rendered {
    let errors = unreadable(cx, path.clone()).await;
    if !errors.is_empty() {
        return Rendered {
            diagnostics: errors,
            ..Default::default()
        };
    }
    let (hero_alt, errors) = match hero_alt(cx, &path).await {
        Ok(alt) => (alt, vec![]),
        Err(error) => (None, vec![error]),
    };
    let page = document_page(cx, path, hero_alt).await;
    let resolved = resolve(cx, page.needs()).await;
    match page.summary.document_type() {
        DocumentType::Note => {
            let rail = cx.get(RailTree).await;
            render(cx, &resolved, errors, |context| {
                views::notes::note(context, &page, &rail)
            })
        }
        DocumentType::Post(Stream::Updates) => render(cx, &resolved, errors, |context| {
            views::updates::post(context, &page)
        }),
        DocumentType::Post(Stream::Blog) | DocumentType::Page => {
            render(cx, &resolved, errors, |context| {
                views::blog::post(context, &page)
            })
        }
    }
}

async fn document_page<Q: Query>(
    cx: &Cx<Q>,
    path: PathBuf,
    hero_alt: Option<String>,
) -> DocumentPage {
    let children = cx.get(NoteChildren(path.clone())).await;
    let children = children.iter().cloned().map(DocumentSummary).collect();
    DocumentPage {
        summary: cx.get(DocumentSummary(path.clone())).await,
        body: cx.get(DocumentBody(path.clone())).await,
        hero_alt,
        folders: cx.get(NoteFolders(path)).await,
        children: cx.all(children).await,
    }
}

/// Why a document can't be read, if it's there. That one is missing is not its page's error.
async fn unreadable<Q: Query>(cx: &Cx<Q>, path: PathBuf) -> Vec<Diagnostic> {
    if cx.input(Stamp(path.clone())).is_none() {
        return vec![];
    }
    match &*cx.get(Raw(path.clone())).await {
        Ok(_) => vec![],
        Err(error) => vec![Diagnostic::error(path, error)],
    }
}

fn failed(error: Diagnostic) -> Rendered {
    Rendered {
        diagnostics: vec![error],
        ..Default::default()
    }
}

/// A page that leads to a document, and shows its preview image.
fn redirect<Q: Query>(cx: &Cx<Q>, target: &Location) -> Rendered {
    render(cx, &Resolved::default(), vec![], |context| {
        let base_url = context.website_base_url;
        let image = format!("{base_url}{}", target.og_image_path());
        views::redirect(context.bump, base_url, &target.url_path(), Some(&image))
    })
}

/// The description of the image that heads a document's page, if there is one beside it.
async fn hero_alt<Q: Query>(cx: &Cx<Q>, path: &Path) -> Result<Option<String>, Diagnostic> {
    let directory = path.parent().unwrap_or(Path::new(""));
    let beside = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
    if !beside.contains_key(HERO_IMAGE) {
        return Ok(None);
    }
    match &*cx.get(Text(directory.join(HERO_TEXT))).await {
        Ok(alt) => Ok(Some(alt.clone())),
        Err(error) => Err(Diagnostic::error(
            path,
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
    let base = ViewContextBase::new(resolved, generation_date(cx));
    let document = view(base.with_bump(&bump, &found));
    let html = document
        .write_to_string()
        .expect("writing to memory succeeds");
    let diagnostics = [errors, found.take()].concat();
    let publishable = !diagnostics.iter().any(Diagnostic::is_error);
    Rendered {
        text: publishable.then_some(html),
        #[cfg(feature = "dump_tree")]
        tree: serde_json::to_string_pretty(&document).ok(),
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    /// Each of these posts has the title that is the other's address.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_redirect_does_not_take_the_place_of_a_page() {
        let post = |title: &str| {
            format!("+++\ntitle = \"{title}\"\ndatetime = 2025-01-01T00:00:00Z\n+++\nText.")
        };
        let site = TestSite::of(&[
            ("content/blog/a/index.md", &post("B")),
            ("content/blog/b/index.md", &post("A")),
            ("content/blog/c/index.md", &post("Another")),
        ]);
        let pages = site.get(Pages).await;
        let at = |path: &str| pages.get(Path::new(path)).cloned();
        let document = |path: &str| Some(Page::Document(path.into()));
        assert_eq!(at("blog/a/index.html"), document("content/blog/a/index.md"));
        assert_eq!(at("blog/b/index.html"), document("content/blog/b/index.md"));
        assert_eq!(
            at("blog/another/index.html"),
            Some(Page::Alternate("content/blog/c/index.md".into()))
        );
    }
}
