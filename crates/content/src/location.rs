//! Where the site's documents are: their files, and from those their places on the site.

use std::path::{Path, PathBuf};

use crate::{CONFIG, Kind, SectionId};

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

/// The document that introduces the site, as a part of the front page.
pub fn introduction_path() -> PathBuf {
    Path::new(CONTENT_DIR).join("about.md")
}

/// Where a document is on the site, which follows from the path of its file alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    /// `None` for the introduction, which is on the front page.
    pub section: Option<SectionId>,
    /// Empty if it is the section's own page.
    pub id: DocumentId,
    /// The names of the folders it is in, then its own.
    pub display_path: Vec<String>,
}

impl Location {
    /// The location of the document at `source_path`, given from the site root. `None` if
    /// there can't be a document there.
    pub fn of(source_path: &Path) -> Option<Self> {
        if is_temporary(source_path) {
            return None;
        }
        if source_path == introduction_path() {
            return Some(Self {
                section: None,
                id: vec!["about".to_string()],
                display_path: vec!["About".to_string()],
            });
        }
        CONFIG
            .sections()
            .find_map(|section| section.kind.locate(section, source_path))
    }

    pub fn is_of(&self, kind: Kind) -> bool {
        self.section.is_some_and(|section| section.kind == kind)
    }

    /// Whether the document is the section's own page.
    pub fn is_section_page(&self) -> bool {
        self.section.is_some() && self.id.is_empty()
    }

    /// The document's place in the output: its id in the directory of its section.
    pub fn route_path(&self) -> paxhtml::RoutePath {
        let directory = self.section.map(|section| section.name).into_iter();
        paxhtml::RoutePath::new(directory.chain(self.id.iter().map(String::as_str)), None)
    }

    /// The document's URL from the site root, such as `/blog/hello-again/`.
    pub fn url_path(&self) -> String {
        self.route_path().url_path()
    }

    /// The location that the title gives, if it isn't the document's own. The page there redirects
    /// to this one.
    pub fn alternate(&self, title: &str) -> Option<Self> {
        self.section?;
        let (_, folders) = self.id.split_last()?;
        let id = folders.iter().cloned().chain([crate::slugify(title)]);
        let alternate = Self {
            id: id.collect(),
            ..self.clone()
        };
        (alternate.id != self.id).then_some(alternate)
    }

    /// The title that the path gives.
    pub fn title(&self) -> String {
        match self.section {
            Some(section) if self.id.is_empty() => section.title.to_string(),
            _ => self.display_path.last().cloned().unwrap_or_default(),
        }
    }
}

/// Whether a part of the path is named like an editor's own file beside one that is being edited,
/// or like what an interrupted write leaves. Nothing there belongs to the site.
pub fn is_temporary(path: &Path) -> bool {
    let names = path.iter().filter_map(|name| name.to_str());
    names.into_iter().any(paxsite_engine::is_temporary)
}

/// Whether a file beside a document, by its name, is served along with the document.
pub fn is_document_asset(name: &str) -> bool {
    let extension = Path::new(name).extension();
    extension.is_none_or(|extension| extension != MD_EXTENSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_follow_from_paths() {
        let of = |path: &str| {
            let location = Location::of(Path::new(path))?;
            let names = location.display_path.join("/");
            Some((location.url_path(), names, location.title()))
        };
        for (path, url, names, title) in [
            ("content/about.md", "/about/", "About", "About"),
            ("content/credits.md", "/credits/", "Credits", "Credits"),
            ("content/blog/a-b/index.md", "/blog/a-b/", "a-b", "a-b"),
            ("content/updates/x/index.md", "/updates/x/", "x", "x"),
            ("content/notes/index.md", "/notes/", "Home", "Notes"),
            ("content/notes/AI/index.md", "/notes/ai/", "AI", "AI"),
            (
                "content/notes/AI/Large_models.md",
                "/notes/ai/large-models/",
                "AI/Large models",
                "Large models",
            ),
            // Only a file has an extension, and only the section's page is without an id.
            ("content/notes/v1.2/index.md", "/notes/v12/", "v1.2", "v1.2"),
            ("content/notes/Home.md", "/notes/home/", "Home", "Home"),
        ] {
            let expected = (url.to_string(), names.to_string(), title.to_string());
            assert_eq!(of(path), Some(expected), "{path}");
        }
        for path in [
            "content/other.md",
            "content/blog/index.md",
            "content/blog/a/notes.md",
            "content/blog/a/b/index.md",
            "content/notes/image.png",
            "content/notes/_bluesky/1/post.md",
            "content/notes/_bluesky/index.md",
            "content/notes/AI/.#Large_models.md",
            "content/notes/AI~/index.md",
            "content/blog/4913/index.md",
            "content/tags.md",
            "static/notes/a.md",
            "content",
        ] {
            assert_eq!(of(path), None, "{path}");
        }
    }
}
