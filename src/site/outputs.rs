//! What a file of the output is made from, and how the parts of the site say which files they have.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, btree_map::Entry as MapEntry},
    path::{Path, PathBuf},
};

use paxsite_content::{Stream, Tag};
use paxsite_engine::{Artifact, Make};

use super::documents::DocumentFile;
use crate::{
    diagnostics::{Diagnostic, Severity},
    paths::INDEX,
    route::Route,
    section::Section,
};

/// What a file is made from.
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

    /// The files that it is copied or made from, from the site root. What a text shows is known to
    /// the queries that write it.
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

/// A file that is written as text. All of them are asked for in the same way, whatever they are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TextOutput {
    Page(Page),
    /// A page's elements as JSON, beside the page.
    #[cfg(feature = "dump_tree")]
    Tree(Page),
    Feed(Stream),
    Stylesheet,
    Script,
    /// This, whatever else the site has in it.
    Fixed(String),
}

/// A page of the site.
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
    /// Its own address. One that only leads to another page has none.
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

/// The text of an output, and what was found to be wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rendered {
    /// `None` if there are errors.
    pub text: Option<String>,
    /// A page's elements as JSON.
    #[cfg(feature = "dump_tree")]
    pub tree: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Rendered {
    /// `text`, unless any of what was found in making it is an error: then it can't be published.
    pub fn new(text: String, diagnostics: Vec<Diagnostic>) -> Self {
        let has_errors = diagnostics.iter().any(Diagnostic::is_error);
        Self {
            text: (!has_errors).then_some(text),
            #[cfg(feature = "dump_tree")]
            tree: None,
            diagnostics,
        }
    }

    pub fn failed(error: Diagnostic) -> Self {
        Self::new(String::new(), vec![error])
    }
}

impl From<Result<String, Diagnostic>> for Rendered {
    fn from(result: Result<String, Diagnostic>) -> Self {
        match result {
            Ok(text) => Self::new(text, vec![]),
            Err(error) => Self::failed(error),
        }
    }
}

/// A part of the site: the files that it has in the output, and what is wrong with it. Whoever
/// decides which files there are is the one to know when it can't tell, and says so here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Part {
    /// By their paths from the root of the output.
    files: BTreeMap<PathBuf, Entry>,
    problems: Vec<Problem>,
}

/// Which of two files at one path is published: the one whose rank comes first. Two of the same
/// rank can't both have been meant to be there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// Belongs at its path and nowhere else, such as a page.
    Own,
    /// Leads to a document from the address that its title gives, unless another page is there. It
    /// comes before every file, as all pages do: which there are is known without the files.
    Alternate,
    /// Put there by hand, in `static/`.
    Static,
    /// Is beside a document, or made from what is.
    Document,
    /// Put there by another program.
    Baked,
    /// Is there if nothing else is.
    Default,
}

impl Part {
    /// Adds a file. `source` is what it comes from, which is to blame if it is in the way of
    /// another. A file of the site as a whole has none.
    pub fn add(&mut self, path: PathBuf, rank: Rank, output: Output, source: Option<&Path>) {
        let entry = Entry {
            rank,
            output,
            source: source.map(Path::to_path_buf),
        };
        self.insert(path, entry);
    }

    /// Adds a page at its own address, which it must have.
    pub fn add_page(&mut self, page: Page, source: Option<&Path>) {
        let route = page.route().expect("the page has an address of its own");
        self.add(route.output(), Rank::Own, Output::page(page), source);
    }

    /// Something is wrong, but every file that should be in this part is.
    pub fn problem(&mut self, diagnostic: Diagnostic) {
        self.problems.push(Problem {
            diagnostic,
            hides_files: false,
        });
    }

    /// Something is wrong, and files can be missing because of it.
    pub fn gap(&mut self, diagnostic: Diagnostic) {
        self.problems.push(Problem {
            diagnostic,
            hides_files: true,
        });
    }

    /// Adds everything that is in another part.
    pub fn merge(&mut self, other: &Self) {
        for (path, entry) in &other.files {
            self.insert(path.clone(), entry.clone());
        }
        self.problems.extend(other.problems.iter().cloned());
    }

    pub fn outputs(&self) -> impl Iterator<Item = (&PathBuf, &Output)> {
        self.files.iter().map(|(path, entry)| (path, &entry.output))
    }

    pub fn diagnostics(&self) -> impl Iterator<Item = &Diagnostic> {
        self.problems.iter().map(|problem| &problem.diagnostic)
    }

    /// Whether every file that should be there is.
    pub fn is_complete(&self) -> bool {
        !self.problems.iter().any(|problem| problem.hides_files)
    }
}

// --- Private implementation details ---

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    rank: Rank,
    output: Output,
    source: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
struct Problem {
    diagnostic: Diagnostic,
    /// Whether there can be files missing because of it.
    hides_files: bool,
}

impl Part {
    fn insert(&mut self, path: PathBuf, entry: Entry) {
        match self.files.entry(path) {
            MapEntry::Vacant(place) => _ = place.insert(entry),
            MapEntry::Occupied(mut place) => match entry.rank.cmp(&place.get().rank) {
                Ordering::Less => _ = place.insert(entry),
                Ordering::Greater => {}
                // Two documents can have the same file.
                Ordering::Equal if entry.output == place.get().output => {}
                Ordering::Equal => {
                    let collision = collision(&url_of(place.key()), place.get(), &entry);
                    self.problem(collision);
                }
            },
        }
    }
}

/// What is wrong if `second` is to have the URL that `first` has.
fn collision(url: &str, first: &Entry, second: &Entry) -> Diagnostic {
    let owner = match &first.source {
        Some(source) => source.display().to_string(),
        None => "another part of the site".to_string(),
    };
    let (severity, message) = match second.rank {
        // Nobody chose the address, and both documents can be read at their own.
        Rank::Alternate => (
            Severity::Warning,
            format!("{url}, the address that its title gives, already leads to {owner}"),
        ),
        _ => (Severity::Error, format!("{url} is already used by {owner}")),
    };
    Diagnostic {
        severity,
        source: second.source.clone(),
        message,
    }
}

/// The address of a file in the output.
fn url_of(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = match path.strip_suffix(INDEX) {
        Some(directory) if directory.is_empty() || directory.ends_with('/') => directory,
        _ => &path,
    };
    format!("/{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Output {
        Output::File(name.into())
    }

    fn found(part: &Part) -> Vec<String> {
        part.diagnostics().map(ToString::to_string).collect()
    }

    #[test]
    fn the_first_rank_is_published_whichever_comes_first() {
        let ranks = [Rank::Own, Rank::Static, Rank::Document, Rank::Default];
        for order in [ranks, [ranks[3], ranks[1], ranks[2], ranks[0]]] {
            let mut part = Part::default();
            for rank in order {
                part.add("a".into(), rank, file(&format!("{rank:?}")), None);
            }
            let outputs: Vec<_> = part.outputs().collect();
            assert_eq!(outputs, [(&PathBuf::from("a"), &file("Own"))]);
            assert_eq!(found(&part), [""; 0]);
        }
    }

    #[test]
    fn two_files_that_both_belong_at_a_path_are_an_error() {
        let part = |source: &str| {
            let mut part = Part::default();
            let path = "blog/a/index.html".into();
            part.add(path, Rank::Own, file(source), Some(Path::new(source)));
            part
        };
        let mut both = part("one.md");
        // The same file twice is in nobody's way.
        both.merge(&part("one.md"));
        assert_eq!(found(&both), [""; 0]);
        both.merge(&part("two.md"));
        assert_eq!(
            found(&both),
            ["error: two.md: /blog/a/ is already used by one.md"]
        );
        // There is a file at the path, if only one of them.
        assert!(both.is_complete());
    }

    #[test]
    fn a_part_with_a_gap_is_not_complete_nor_is_what_it_is_merged_into() {
        let error = |message: &str| Diagnostic::error("a", message);
        let mut part = Part::default();
        part.problem(error("odd"));
        assert!(part.is_complete());
        let mut inner = Part::default();
        inner.gap(error("unreadable"));
        part.merge(&inner);
        assert!(!part.is_complete());
        assert_eq!(found(&part), ["error: a: odd", "error: a: unreadable"]);
    }

    #[test]
    fn addresses_of_files() {
        for (path, url) in [
            ("index.html", "/"),
            ("notes/a/index.html", "/notes/a/"),
            ("404.html", "/404.html"),
            ("files/myindex.html", "/files/myindex.html"),
        ] {
            assert_eq!(url_of(Path::new(path)), url);
        }
    }
}
