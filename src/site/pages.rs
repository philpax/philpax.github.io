//! The pages. Each first gathers everything it shows, and then renders it in one go: the
//! elements of a page live in an arena, which can't be held while waiting for something.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use futures_util::future::join_all;
use paxhtml::bumpalo::Bump;
use paxsite_content::{
    CONFIG, DocumentFile, HERO_IMAGE, HERO_TEXT, Kind, SectionId, catalogue, declared,
    document_body, document_summary, documents_of, generation_date, introduction_path, newest,
    notes::{note_children, note_folders, note_tree},
    posts::posts,
    redirect_target, redirects, redirects_path,
    tags::{Tag, tag_description, tag_index, tag_members, tags_file, tags_path},
};
use paxsite_engine::{Cx, Query, files, query};

use super::{
    listings::{listed, rail_tree},
    music::most_listened,
    outputs::{File, Output, Page, Rendered, by_path},
    resolve::resolve,
};
use crate::{
    diagnostics::{Diagnostic, Diagnostics},
    markdown,
    paths::INDEX,
    route::Route,
    views::{
        self, ViewContext,
        data::{Block, DocumentPage, FrontPage, Gathered, NotePage, PostsPage, TagPage, TagsPage},
    },
};

/// Every page, by the path of its file from the root of the output. Unlike
/// [`super::outputs::outputs`], this doesn't wait for the other files.
#[query]
pub async fn pages(cx: &Cx) -> BTreeMap<PathBuf, File> {
    let of_sections = cx.all(CONFIG.sections().map(section_pages)).await;
    let mut pages: Vec<_> = [Page::Front, Page::NotFound]
        .map(|page| File::page(page, None))
        .into();
    pages.extend(of_sections.iter().flat_map(|pages| pages.iter().cloned()));
    pages.extend(redirecting(cx, &pages).await);
    pages.extend(cx.get(alternates()).await.iter().cloned());
    by_path(cx, pages)
}

impl Query for Page {
    type Output = Rendered;

    async fn run(self, cx: &Cx) -> Self::Output {
        match self {
            Page::Front => front(cx).await,
            Page::Index(section) => index(cx, section).await,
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
            Page::NotFound => render(cx, (), views::not_found::index).await,
            Page::Moved(route) => render(cx, route, views::frame::redirect).await,
        }
    }
}

// --- Private implementation details ---

/// The pages of a section, and what leads to them from elsewhere.
#[query]
async fn section_pages(cx: &Cx, section: SectionId) -> Vec<File> {
    let documents = cx.get(documents_of(section)).await;
    let documents = documents.iter().map(|document| {
        let page = Page::Document(document.clone());
        File::page(page, Some(document.path()))
    });
    let mut pages: Vec<_> = documents.collect();
    match section.kind {
        Kind::Posts => pages.push(File::page(Page::Index(section), None)),
        Kind::Notes => {
            let tree = cx.get(note_tree(section)).await;
            let redirects = tree.redirects();
            let targets = redirects.iter().map(|note| redirect_target(*note));
            for (redirect, target) in redirects.iter().zip(cx.all(targets).await) {
                if let Some(target) = &*target {
                    let page = Output::page(Page::Moved(target.into()));
                    let path = Route::from(*redirect).output();
                    pages.push(File::new(path, page, Some(redirect.path())));
                }
            }
        }
        Kind::Tags => {
            pages.push(File::page(Page::Index(section), None));
            pages.extend(tag_pages(cx).await);
        }
        Kind::Page => {}
    }
    pages
}

/// The page of each tag, and where its old names lead.
async fn tag_pages(cx: &Cx) -> Vec<File> {
    let (index, tags) = futures_util::join!(cx.get(tag_index()), cx.get(tags_file()));
    let file = tags_path();
    let page = |tag: &Tag| File::page(Page::Tag(tag.clone()), Some(&file));
    let mut pages: Vec<_> = index.keys().map(page).collect();
    for (alias, tag) in tags.iter().flat_map(|tags| &tags.aliases) {
        if index.contains_key(tag) {
            let path = Route::Tag(alias.clone()).output();
            let page = Output::page(Page::Moved(Route::Tag(tag.clone())));
            pages.push(File::new(path, page, Some(&file)));
        }
    }
    pages
}

/// The addresses that the site lists as leading to one of its `pages`.
async fn redirecting(cx: &Cx, pages: &[File]) -> Vec<File> {
    let routes = pages.iter().filter_map(|page| page.as_page()?.route());
    let routes: HashMap<_, _> = routes.map(|route| (route.url(), route)).collect();
    let file = redirects_path();
    let mut redirecting = Vec::new();
    for (from, to) in cx.get(redirects()).await.iter() {
        let Some(route) = routes.get(to) else {
            let error = format!("{from:?} redirects to {to:?}, where there is no page");
            cx.report(Diagnostic::error(&file, error));
            continue;
        };
        let page = Output::page(Page::Moved(route.clone()));
        let path = PathBuf::from(from.trim_start_matches('/')).join(INDEX);
        redirecting.push(File::new(path, page, Some(&file)));
    }
    redirecting
}

/// The addresses that the titles of documents give, where those are not the documents' own.
#[query]
async fn alternates(cx: &Cx) -> Vec<File> {
    let documents = &cx.get(catalogue()).await.in_sections;
    let summaries = cx.all(documents.iter().map(document_summary)).await;
    let alternates = documents
        .iter()
        .zip(summaries)
        .filter_map(|(document, summary)| {
            let alternate = document.location().alternate(&summary.title)?;
            let page = Output::page(Page::Moved(document.into()));
            let path = Route::from(&alternate).output();
            Some(File {
                yields: true,
                ..File::new(path, page, Some(document.path()))
            })
        });
    alternates.collect()
}

async fn index(cx: &Cx, section: SectionId) -> Rendered {
    match section.kind {
        Kind::Posts => {
            let posts = listed(cx, &cx.get(posts(section)).await).await;
            render(cx, PostsPage { section, posts }, views::posts::index).await
        }
        Kind::Tags => {
            let index = cx.get(tag_index()).await;
            let tags = index
                .iter()
                .map(|(tag, documents)| (tag.clone(), documents.len()));
            let page = TagsPage {
                section,
                tags: tags.collect(),
            };
            render(cx, page, views::tags::index).await
        }
        Kind::Notes | Kind::Page => unreachable!("a document is the page of the section"),
    }
}

async fn front(cx: &Cx) -> Rendered {
    let introduction = DocumentFile::at(&introduction_path()).expect("it is a document");
    let blocks = CONFIG.sections().filter_map(|section| {
        let count = section.on_front_page.as_ref()?.count;
        Some(async move {
            Block {
                section,
                documents: listed(cx, &cx.get(newest(section, count)).await).await,
            }
        })
    });
    // At once: reading the music library takes longer than most pages do.
    let (listening, introduction, blocks) = futures_util::join!(
        cx.get(most_listened()),
        cx.get(document_body(introduction)),
        join_all(blocks),
    );
    let page = FrontPage {
        introduction,
        blocks,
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
    let children = cx.get(note_children(&file)).await;
    let page = DocumentPage {
        summary: cx.get(document_summary(&file)).await,
        body: cx.get(document_body(&file)).await,
        hero_alt,
        folders: cx.get(note_folders(&file)).await,
        children: cx.all(children.iter().map(document_summary)).await,
    };
    let section = file.location().section;
    let section = section.expect("the introduction has no page of its own");
    match section.kind {
        Kind::Posts => render(cx, page, views::posts::post).await,
        Kind::Notes => {
            let tree = cx.get(rail_tree(section)).await;
            let page = NotePage {
                section,
                note: page,
                tree,
            };
            render(cx, page, views::notes::note).await
        }
        Kind::Page => render(cx, page, views::page::page).await,
        Kind::Tags => unreachable!("a section of tags has no documents"),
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
        let moved = Output::page(Page::Moved((&of("c")).into()));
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
            Page::Index(SectionId::named("blog")),
            Page::Index(SectionId::named("updates")),
            Page::Tag("news".into()),
            Page::Document(document("content/blog/new/index.md")),
            Page::Document(document("content/credits.md")),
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

    #[tokio::test(flavor = "multi_thread")]
    async fn addresses_that_redirect_lead_to_pages() {
        let path = "content/redirects.toml";
        let site = TestSite::fixture();
        let outputs = site.get(outputs()).await;
        let about = &outputs[&PathBuf::from("about/index.html")];
        assert_eq!(*about, Output::page(Page::Moved(Route::Front)));
        let errors = errors_after(|site| site.save(path, "\"/old/\" = \"/gone/\"")).await;
        let error = "\"/old/\" redirects to \"/gone/\", where there is no page";
        assert_eq!(errors, [format!("error: {path}: {error}")]);
    }
}
