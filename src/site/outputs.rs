//! What a file of the output is made from, and all of the files that there are. Nothing else says
//! what exists: a build deletes whatever this leaves out.

use std::{
    collections::{BTreeMap, btree_map::Entry as MapEntry},
    path::{Path, PathBuf},
    sync::Arc,
};

use futures_util::{FutureExt as _, future::join_all};
use paxsite_content::{Stream, Tag, standard_site};
use paxsite_engine::{Artifact, Cx, Make, Query, query};

use super::{
    attachments::attachments,
    bundles,
    cards::cards,
    documents::DocumentFile,
    embeds::embed_media,
    feeds,
    fonts::{fonts, stylesheet},
    gardens::gardens,
    icons::icons,
    pages::pages,
    previews::previews,
    static_files::static_files,
};
use crate::{
    diagnostics::{Diagnostic, Severity},
    paths::INDEX,
    route::Route,
    section::Section,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Text(TextOutput),
    /// What slow work makes.
    Made(Artifact),
    /// A copy of a file, given from the site root.
    File(PathBuf),
}

impl Output {
    pub fn page(page: Page) -> Self {
        Self::Text(TextOutput::Page(page))
    }

    pub fn made(make: impl Make) -> Self {
        Self::Made(Artifact::new(make))
    }

    /// The files that it is copied or made from, from the site root. A text has none: the queries
    /// that write it report what they can't read.
    pub fn sources(&self) -> Vec<&Path> {
        match self {
            Self::Text(_) => vec![],
            Self::Made(artifact) => {
                let sources = artifact.sources().into_iter();
                sources.map(|source| &*source.path).collect()
            }
            Self::File(path) => vec![path],
        }
    }
}

/// A file that a query writes as text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TextOutput {
    Page(Page),
    Feed(Stream),
    Stylesheet,
    Script,
    /// This text, which depends on nothing.
    Fixed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Page {
    Front,
    /// The list of a stream's posts.
    Stream(Stream),
    Tags,
    Tag(Tag),
    /// A post, an update or a note.
    Document(DocumentFile),
    Credits,
    NotFound,
    /// Leads to another page, from an address that is not in use or not the page's own.
    Moved(Route),
}

impl Page {
    /// `None` if it only leads to another page.
    pub fn route(&self) -> Option<Route> {
        Some(match self {
            Self::Front => Route::Front,
            Self::Stream(stream) => Route::Section(Section::Stream(*stream)),
            Self::Tags => Route::Section(Section::Tags),
            Self::Tag(tag) => Route::Tag(tag.clone()),
            Self::Document(document) => document.route(),
            Self::Credits => Route::Section(Section::Credits),
            Self::NotFound => Route::NotFound,
            Self::Moved(_) => return None,
        })
    }
}

/// What a query has written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rendered {
    /// `None` if there are errors, which the query has reported.
    pub text: Option<String>,
}

impl Rendered {
    pub fn new(text: impl Into<String>) -> Self {
        let text = Some(text.into());
        Self { text }
    }

    /// Reports what was found while writing `text`, and drops it if any of that is an error, so
    /// that it can't be published.
    pub fn checked(cx: &Cx, text: String, found: Vec<Diagnostic>) -> Self {
        let has_errors = found.iter().any(Diagnostic::is_error);
        for diagnostic in found {
            cx.report(diagnostic);
        }
        Self {
            text: (!has_errors).then_some(text),
        }
    }
}

/// A file in the output.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    /// From the root of the output.
    pub path: PathBuf,
    pub output: Output,
    /// What it comes from, which is to blame if it is in the way of another. A file of the site as
    /// a whole has none.
    pub source: Option<PathBuf>,
    /// Whether any other file at the path comes before this one. It leads to a document from the
    /// address that its title gives, which nobody chose.
    pub yields: bool,
}

impl File {
    pub fn new(path: impl Into<PathBuf>, output: Output, source: Option<&Path>) -> Self {
        Self {
            path: path.into(),
            output,
            source: source.map(Path::to_path_buf),
            yields: false,
        }
    }

    pub fn as_page(&self) -> Option<&Page> {
        match &self.output {
            Output::Text(TextOutput::Page(page)) => Some(page),
            _ => None,
        }
    }

    /// A page at its own address. Panics if it only leads to another page.
    pub fn page(page: Page, source: Option<&Path>) -> Self {
        let route = page.route().expect("the page has an address of its own");
        Self::new(route.output(), Output::page(page), source)
    }
}

/// Every file of the site, by its path from the root of the output.
#[query]
pub async fn outputs(cx: &Cx) -> BTreeMap<PathBuf, Output> {
    let others = [
        cx.get(fonts()).boxed(),
        cx.get(cards()).boxed(),
        cx.get(static_files()).boxed(),
        cx.get(attachments()).boxed(),
        cx.get(previews()).boxed(),
        cx.get(embed_media()).boxed(),
        cx.get(icons()).boxed(),
        cx.get(gardens()).boxed(),
    ];
    let (pages, others) = futures_util::join!(cx.get(pages()), join_all(others));
    let mut files: Vec<_> = pages.values().cloned().collect();
    files.extend(feeds::files());
    files.extend(bundles::files());
    // Points at the publication's standard.site record.
    let path = Path::new(".well-known").join(standard_site::PUBLICATION_NSID);
    let uri = Output::Text(TextOutput::Fixed(standard_site::publication_uri()));
    files.push(File::new(path, uri, None));
    files.extend(others.iter().flat_map(|files| files.iter().cloned()));
    let files = by_path(cx, files);
    files
        .into_iter()
        .map(|(path, file)| (path, file.output))
        .collect()
}

/// Files by their paths. Reports each that is in the way of another.
pub fn by_path(cx: &Cx, files: impl IntoIterator<Item = File>) -> BTreeMap<PathBuf, File> {
    let mut all = BTreeMap::<PathBuf, File>::new();
    for file in files {
        match all.entry(file.path.clone()) {
            MapEntry::Vacant(place) => _ = place.insert(file),
            MapEntry::Occupied(mut place) => match (place.get().yields, file.yields) {
                (true, false) => _ = place.insert(file),
                (false, true) => {}
                // Two documents can have the same file, such as the picture of an author.
                _ if place.get().output == file.output => {}
                _ => cx.report(collision(place.get(), &file)),
            },
        }
    }
    all
}

/// Shared with the query that rendered it, since a page can be large.
impl Query for TextOutput {
    type Output = Arc<Rendered>;

    async fn run(self, cx: &Cx) -> Self::Output {
        match self {
            Self::Page(page) => cx.get(page).await,
            Self::Feed(stream) => cx.get(feeds::feed(stream)).await,
            Self::Stylesheet => cx.get(stylesheet()).await,
            Self::Script => cx.get(bundles::script()).await,
            Self::Fixed(text) => Arc::new(Rendered::new(text)),
        }
    }
}

// --- Private implementation details ---

/// What is wrong if `second` is to be where `first` is.
fn collision(first: &File, second: &File) -> Diagnostic {
    let owner = match &first.source {
        Some(source) => source.display().to_string(),
        None => "another part of the site".to_string(),
    };
    let url = url_of(&second.path);
    let (severity, message) = match second.yields {
        // Both documents can be read at their own addresses.
        true => (
            Severity::Warning,
            format!("{url}, the address that its title gives, already leads to {owner}"),
        ),
        false => (Severity::Error, format!("{url} is already used by {owner}")),
    };
    Diagnostic {
        severity,
        source: second.source.clone(),
        message,
    }
}

fn url_of(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = match path.strip_suffix(INDEX) {
        Some(directory) if directory.is_empty() || directory.ends_with('/') => directory,
        _ => &path,
    };
    format!("/{path}")
}
