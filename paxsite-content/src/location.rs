//! Where the site's documents are: their files, and from those their places on the site.

use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

use paxhtml::util::slugify;

pub type DocumentId = Vec<String>;

pub const CONTENT_DIR: &str = "content";
pub const INDEX_FILENAME: &str = "index.md";
pub const MD_EXTENSION: &str = "md";
/// Holds the archives of the Bluesky posts that the documents beside it embed. No document can be
/// in it.
pub const ARCHIVE_DIRECTORY: &str = "_bluesky";
/// An image beside a document that heads its page, and the file with its description.
pub const HERO_IMAGE: &str = "hero.jpg";
pub const HERO_TEXT: &str = "hero.txt";

/// The tags' descriptions and old names.
pub fn tags_path() -> PathBuf {
    Path::new(CONTENT_DIR).join(TAGS_FILENAME)
}

/// Where the notes are, from the site root.
pub fn notes_dir() -> PathBuf {
    Path::new(CONTENT_DIR).join(NOTES_DIR)
}

/// A dated series of posts, with an index and a feed of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stream {
    Blog,
    Updates,
}

impl Stream {
    pub const ALL: [Self; 2] = [Self::Blog, Self::Updates];

    /// The name of its directory, both among the content and on the site.
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::Blog => "blog",
            Self::Updates => "updates",
        }
    }

    /// Where its posts are, from the site root.
    pub fn content_dir(self) -> PathBuf {
        Path::new(CONTENT_DIR).join(self.dir_name())
    }

    /// The file for a post with a title, from the site root. Fails if the title gives no address.
    pub fn post_path(self, title: &str) -> anyhow::Result<PathBuf> {
        let folder = self.content_dir().join(slugify(title));
        let path = folder.join(INDEX_FILENAME);
        anyhow::ensure!(
            Location::of(&path).is_some(),
            "a post can't be called {title:?}"
        );
        Ok(path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DocumentType {
    Post(Stream),
    Note,
    /// One of the pages about the site, which are in no directory.
    Page(SitePage),
}

impl DocumentType {
    /// The directory that holds all of this type, among the content and on the site. A page
    /// has none.
    pub fn dir_name(self) -> Option<&'static str> {
        match self {
            Self::Post(stream) => Some(stream.dir_name()),
            Self::Note => Some(NOTES_DIR),
            Self::Page(_) => None,
        }
    }
}

/// A page about the site itself, outside the streams and the notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SitePage {
    /// Introduces the site, as a part of the front page.
    About,
    Credits,
}

impl SitePage {
    pub const ALL: [Self; 2] = [Self::About, Self::Credits];

    /// Its file, from the site root.
    pub fn path(self) -> PathBuf {
        Path::new(CONTENT_DIR).join(self.filename())
    }

    fn filename(self) -> &'static str {
        match self {
            Self::About => "about.md",
            Self::Credits => "credits.md",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::About => "About",
            Self::Credits => "Credits",
        }
    }
}

/// Where a document is on the site, which follows from the path of its file alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    pub document_type: DocumentType,
    pub id: DocumentId,
    /// The names of the folders it is in, then its own.
    pub display_path: Vec<String>,
}

impl Location {
    /// The location of the document at `source_path`, given from the site root. `None` if
    /// there can't be a document there.
    pub fn of(source_path: &Path) -> Option<Self> {
        let relative = source_path.strip_prefix(CONTENT_DIR).ok()?;
        for page in SitePage::ALL {
            if relative == Path::new(page.filename()) {
                return Some(Self {
                    document_type: DocumentType::Page(page),
                    id: vec![slugify(page.title())],
                    display_path: vec![page.title().to_string()],
                });
            }
        }
        for stream in Stream::ALL {
            if let Ok(post) = relative.strip_prefix(stream.dir_name()) {
                let (folder, file) = (post.parent()?, post.file_name()?);
                if file != INDEX_FILENAME || folder.components().count() != 1 {
                    return None;
                }
                let slug = folder.to_string_lossy().into_owned();
                return Some(Self {
                    document_type: DocumentType::Post(stream),
                    id: vec![slug.clone()],
                    display_path: vec![slug],
                });
            }
        }
        let note = relative.strip_prefix(NOTES_DIR).ok()?;
        if note.extension()? != MD_EXTENSION || note.iter().any(|part| part == ARCHIVE_DIRECTORY) {
            return None;
        }
        // A folder's index is the folder's own page.
        let named = match note.file_name()? == INDEX_FILENAME {
            true => note.parent()?.to_path_buf(),
            false => note.with_extension(""),
        };
        let name = |name: &OsStr| filename_to_display_name(&name.to_string_lossy());
        let names: Vec<String> = named.iter().map(name).collect();
        Some(Self {
            document_type: DocumentType::Note,
            id: names.iter().map(|name| slugify(name)).collect(),
            display_path: match names.is_empty() {
                true => vec![HOME_NAME.to_string()],
                false => names,
            },
        })
    }

    /// Whether this is one of the pages about the site. What is done for every post and note, such
    /// as listing it by its tags, is not done for those.
    pub fn is_site_page(&self) -> bool {
        matches!(self.document_type, DocumentType::Page(_))
    }

    /// The document's place in the output: its id in the directory of its type, if that has one.
    pub fn route_path(&self) -> paxhtml::RoutePath {
        let directory = self.document_type.dir_name().into_iter();
        paxhtml::RoutePath::new(directory.chain(self.id.iter().map(String::as_str)), None)
    }

    /// The document's URL from the site root, such as `/blog/hello-again/`.
    pub fn url_path(&self) -> String {
        self.route_path().url_path()
    }

    /// The id that the title gives, if it isn't the document's own. The page there redirects
    /// to this one.
    pub fn alternate_id(&self, title: &str) -> Option<DocumentId> {
        let (_, folders) = self.id.split_last()?;
        let alternate: DocumentId = folders.iter().cloned().chain([slugify(title)]).collect();
        (alternate != self.id).then_some(alternate)
    }

    /// The title of a note, whose file doesn't give one. For any other document, the best
    /// that can be done without reading it.
    pub fn title(&self) -> String {
        match self.id.is_empty() {
            true => NOTES_ROOT_TITLE.to_string(),
            false => self.display_path.last().cloned().unwrap_or_default(),
        }
    }
}

/// The file of the note that is shown as `display_path`, from the site root. [`Location::of`]
/// leads back from it. Fails if no note can be called that.
pub fn note_path(display_path: &[String]) -> anyhow::Result<PathBuf> {
    let mut path = path_in_notes(display_path).into_os_string();
    path.push(".");
    path.push(MD_EXTENSION);
    let path = PathBuf::from(path);
    ensure_shown_as(&path, display_path)?;
    Ok(path)
}

/// Like [`note_path`], for a folder of notes, whose own page is the index in it. The one that
/// holds all of them has no names.
pub fn note_folder(display_path: &[String]) -> anyhow::Result<PathBuf> {
    let path = path_in_notes(display_path);
    if !display_path.is_empty() {
        ensure_shown_as(&path.join(INDEX_FILENAME), display_path)?;
    }
    Ok(path)
}

/// Whether a file beside a document, by its name, is served along with the document.
pub fn is_document_asset(name: &str) -> bool {
    let extension = Path::new(name).extension();
    extension.is_none_or(|extension| extension != MD_EXTENSION)
}

/// Converts a display name to a filename by replacing spaces with underscores.
pub fn display_name_to_filename(name: &str) -> String {
    name.replace(' ', "_")
}

/// Normalizes a path by resolving `..` and `.` components.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                components.pop();
            }
            Component::CurDir => {}
            c => components.push(c),
        }
    }
    components.iter().collect()
}

// --- Private implementation details ---

const NOTES_DIR: &str = "notes";
const HOME_NAME: &str = "Home";
/// The notes section's own page (`notes/index.md`) is titled after the section.
const NOTES_ROOT_TITLE: &str = "Notes";
const TAGS_FILENAME: &str = "tags.toml";

/// The inverse of [`display_name_to_filename`], without the extension.
fn filename_to_display_name(filename: &str) -> String {
    filename.replace('_', " ")
}

fn path_in_notes(display_path: &[String]) -> PathBuf {
    let mut path = notes_dir();
    path.extend(
        display_path
            .iter()
            .map(|name| display_name_to_filename(name)),
    );
    path
}

/// Fails if the note at `path` would be shown as something else, or would have no address.
fn ensure_shown_as(path: &Path, display_path: &[String]) -> anyhow::Result<()> {
    let is_shown = Location::of(path).is_some_and(|location| {
        // An underscore is a space in the name of a file, so it is one here too.
        let names = display_path
            .iter()
            .map(|name| filename_to_display_name(name));
        location.display_path.into_iter().eq(names) && !location.id.iter().any(String::is_empty)
    });
    anyhow::ensure!(
        is_shown,
        "a note can't be called {:?}",
        display_path.join("/")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_follow_from_paths() {
        let of = |path: &str| {
            Location::of(Path::new(path)).map(|location| {
                (
                    location.url_path(),
                    location.display_path.join("/"),
                    location.title(),
                )
            })
        };
        let some = |url: &str, path: &str, title: &str| {
            Some((url.to_string(), path.to_string(), title.to_string()))
        };
        assert_eq!(of("content/about.md"), some("/about/", "About", "About"));
        assert_eq!(
            of("content/credits.md"),
            some("/credits/", "Credits", "Credits")
        );
        assert_eq!(
            of("content/blog/a-b/index.md"),
            some("/blog/a-b/", "a-b", "a-b")
        );
        assert_eq!(
            of("content/updates/x/index.md"),
            some("/updates/x/", "x", "x")
        );
        assert_eq!(
            of("content/notes/index.md"),
            some("/notes/", "Home", "Notes")
        );
        assert_eq!(
            of("content/notes/AI/index.md"),
            some("/notes/ai/", "AI", "AI")
        );
        assert_eq!(
            of("content/notes/AI/Large_models.md"),
            some("/notes/ai/large-models/", "AI/Large models", "Large models")
        );
        // Only a file has an extension, and only the section's page is without an id.
        assert_eq!(
            of("content/notes/v1.2/index.md"),
            some("/notes/v12/", "v1.2", "v1.2")
        );
        assert_eq!(
            of("content/notes/Home.md"),
            some("/notes/home/", "Home", "Home")
        );
        for path in [
            "content/other.md",
            "content/blog/index.md",
            "content/blog/a/notes.md",
            "content/blog/a/b/index.md",
            "content/notes/image.png",
            "content/notes/_bluesky/1/post.md",
            "content/notes/_bluesky/index.md",
            "static/notes/a.md",
            "content",
        ] {
            assert_eq!(of(path), None, "{path}");
        }
    }

    #[test]
    fn note_paths_lead_back_to_their_names() {
        let names = |path: &str| -> Vec<String> { path.split('/').map(String::from).collect() };
        for (shown, file) in [
            ("AI", "content/notes/AI.md"),
            ("AI/Large models", "content/notes/AI/Large_models.md"),
            ("v1.2/C++ 2.0", "content/notes/v1.2/C++_2.0.md"),
            ("Home", "content/notes/Home.md"),
        ] {
            let path = note_path(&names(shown)).unwrap();
            assert_eq!(path, Path::new(file));
            assert_eq!(Location::of(&path).unwrap().display_path, names(shown));

            let folder = note_folder(&names(shown)).unwrap();
            assert_eq!(folder, Path::new(file).with_extension(""));
            let index = folder.join(INDEX_FILENAME);
            assert_eq!(Location::of(&index).unwrap().display_path, names(shown));
        }
        assert_eq!(note_folder(&[]).unwrap(), notes_dir());
        assert_eq!(
            note_path(&["Large_models".into()]).unwrap(),
            Path::new("content/notes/Large_models.md")
        );
    }

    #[test]
    fn notes_cannot_have_names_that_lead_elsewhere() {
        for name in ["", "a/b", "/tmp/a", "..", ".", "???", "_bluesky"] {
            let path = ["AI".to_string(), name.to_string()];
            assert!(note_path(&path).is_err() || name == "_bluesky", "{name}");
            assert!(note_folder(&path).is_err(), "{name}");
        }
        // This would be the page of the folder.
        assert!(note_path(&["AI".into(), "index".into()]).is_err());
        assert!(note_path(&[]).is_err());
    }

    #[test]
    fn paths_are_normalized() {
        assert_eq!(
            normalize_path(Path::new("a/b/../c/d.md")),
            PathBuf::from("a/c/d.md")
        );
        assert_eq!(
            normalize_path(Path::new("a/./b/c.md")),
            PathBuf::from("a/b/c.md")
        );
        assert_eq!(
            normalize_path(Path::new("a/b/c/../../d.md")),
            PathBuf::from("a/d.md")
        );
    }

    #[test]
    fn urls_are_ids_in_the_directory_of_the_type() {
        let url = |document_type, id: &[&str]| {
            let location = Location {
                document_type,
                id: id.iter().map(ToString::to_string).collect(),
                display_path: vec![],
            };
            location.url_path()
        };
        let post = DocumentType::Post;
        assert_eq!(
            url(post(Stream::Blog), &["hello-world"]),
            "/blog/hello-world/"
        );
        assert_eq!(
            url(post(Stream::Updates), &["my-update"]),
            "/updates/my-update/"
        );
        assert_eq!(
            url(DocumentType::Note, &["programming", "rust"]),
            "/notes/programming/rust/"
        );
        assert_eq!(url(DocumentType::Note, &[]), "/notes/");
        // A page has no section, so its id is the whole path.
        let credits = DocumentType::Page(SitePage::Credits);
        assert_eq!(url(credits, &["credits"]), "/credits/");
    }
}
