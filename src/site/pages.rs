//! The pages. Each first gathers everything it shows, and then renders it in one go: the
//! elements of a page live in an arena, which can't be held while waiting for something.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;
use paxsite_content::{DocumentType, HERO_IMAGE, HERO_TEXT};
use paxsite_engine::{Cx, Query};

use super::{
    Dir, Head, Settings,
    documents::{DocumentBody, Raw},
    files::Text,
    level,
    links::resolve,
    listings::{Collection, NoteChildren, NoteFolders, listed},
    summaries::DocumentSummary,
};
use crate::{
    diagnostics::{Diagnostic, Diagnostics},
    resolved::Resolved,
    views::{
        self, ViewContext, ViewContextBase,
        data::{DocumentPage, needs_of_list},
    },
};

/// A page of the site.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Page {
    Blog,
    Updates,
    /// A post or an update, by the path of its file.
    Document(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rendered {
    /// `None` if there are errors: such a page can't be published.
    pub html: Option<String>,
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
            Page::Blog => index(&cx, DocumentType::Blog).await,
            Page::Updates => index(&cx, DocumentType::Update).await,
            Page::Document(path) => document(&cx, path).await,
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

/// The list of posts or updates.
async fn index<Q: Query>(cx: &Cx<Q>, document_type: DocumentType) -> Rendered {
    let documents = listed(cx, &cx.get(Collection(document_type)).await).await;
    let resolved = resolve(cx, needs_of_list(&documents)).await;
    render(cx, &resolved, vec![], |context| match document_type {
        DocumentType::Update => views::updates::index(context, &documents),
        _ => views::blog::index(context, &documents),
    })
}

/// A document's own page. If it can't be read, that is all there is to say.
async fn document<Q: Query>(cx: &Cx<Q>, path: PathBuf) -> Rendered {
    if let Err(error) = &*cx.get(Raw(path.clone())).await {
        return Rendered {
            diagnostics: vec![Diagnostic::error(path, error)],
            ..Default::default()
        };
    }
    let (hero_alt, errors) = match hero_alt(cx, &path).await {
        Ok(alt) => (alt, vec![]),
        Err(error) => (None, vec![error]),
    };
    let children = cx.get(NoteChildren(path.clone())).await;
    let children = children.iter().cloned().map(DocumentSummary).collect();
    let page = DocumentPage {
        summary: cx.get(DocumentSummary(path.clone())).await,
        body: cx.get(DocumentBody(path.clone())).await,
        hero_alt,
        folders: cx.get(NoteFolders(path)).await,
        children: cx.all(children).await,
    };
    let resolved = resolve(cx, page.needs()).await;
    render(cx, &resolved, errors, |context| {
        match page.summary.document_type() {
            DocumentType::Update => views::updates::post(context, &page),
            _ => views::blog::post(context, &page),
        }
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
        html: publishable.then_some(html),
        #[cfg(feature = "dump_tree")]
        tree: serde_json::to_string_pretty(&document).ok(),
        diagnostics,
    }
}
