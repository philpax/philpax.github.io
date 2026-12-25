//! Where everything on the site is.

use std::path::{Path, PathBuf};

use paxhtml::RoutePath;
use paxsite_content::{CONFIG, DocumentType, Location, SitePage, Stream, Tag};

use crate::section::Section;

/// A page.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    Front,
    /// The page that a section opens with. That of the notes is a note, which every other is
    /// under.
    Section(Section),
    Tag(Tag),
    /// GitHub Pages serves this for unknown paths.
    NotFound,
    /// A post, an update or a note.
    Document(Location),
}

impl Route {
    /// The page that shows the document at `location`.
    pub fn of(location: &Location) -> Self {
        match location.document_type {
            DocumentType::Note if location.is_notes_root() => Self::Section(Section::Notes),
            DocumentType::Post(_) | DocumentType::Note => Self::Document(location.clone()),
            DocumentType::Page(SitePage::About) => Self::Front,
            DocumentType::Page(SitePage::Credits) => Self::Section(Section::Credits),
        }
    }

    /// The part of the site that it belongs to.
    pub fn section(&self) -> Option<Section> {
        match self {
            Self::Front | Self::NotFound => None,
            Self::Section(section) => Some(*section),
            Self::Tag(_) => Some(Section::Tags),
            Self::Document(location) => Section::of(location.document_type),
        }
    }

    pub fn url(&self) -> String {
        self.path().url_path()
    }

    /// The file of the page, from the root of the output.
    pub fn output(&self) -> PathBuf {
        self.path().file_path(Path::new(""))
    }

    /// The address that the page should be known by. The one for unknown paths is served at any,
    /// so it has none.
    pub fn canonical_url(&self) -> Option<String> {
        (*self != Self::NotFound).then(|| absolute(&self.url()))
    }

    /// The image that stands for the page where it is shared.
    pub fn preview_url(&self) -> String {
        let (directory, name) = match self {
            Self::Front => ("pages", "index".to_string()),
            Self::NotFound => ("pages", "404".to_string()),
            Self::Section(Section::Notes) => (Section::Notes.directory(), "index".to_string()),
            Self::Section(section) => ("pages", section.directory().to_string()),
            Self::Tag(tag) => (Section::Tags.directory(), tag.clone()),
            Self::Document(location) => {
                let directory = location.document_type.dir_name().unwrap_or("pages");
                (directory, location.id.join("-"))
            }
        };
        format!("/og-images/{directory}/{name}.png")
    }
}

/// A file at a fixed address that isn't a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Asset {
    Stylesheet,
    Script,
    Icon,
    Favicon,
    Feed(Stream),
}

impl Asset {
    pub fn url(self) -> String {
        self.path().url_path()
    }

    /// Its path from the root of the output.
    pub fn output(self) -> PathBuf {
        self.path().file_path(Path::new(""))
    }
}

/// A URL of the site for use outside it, where one that starts with a slash means nothing.
pub fn absolute(url: &str) -> String {
    format!("{}{url}", CONFIG.base_url)
}

// --- Private implementation details ---

impl Route {
    fn path(&self) -> RoutePath {
        match self {
            Self::Front => RoutePath::new([], None),
            Self::Section(section) => RoutePath::new([section.directory()], None),
            Self::Tag(tag) => RoutePath::new([Section::Tags.directory(), tag], None),
            Self::NotFound => RoutePath::new([], "404.html".to_string()),
            Self::Document(location) => location.route_path(),
        }
    }
}

impl Asset {
    fn path(self) -> RoutePath {
        let name = match self {
            Self::Stylesheet => "styles.css".to_string(),
            Self::Script => "scripts.js".to_string(),
            Self::Icon => "icon.png".to_string(),
            Self::Favicon => "favicon.ico".to_string(),
            Self::Feed(stream) => format!("{}.rss", stream.dir_name()),
        };
        RoutePath::new([], name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_on_the_page_that_shows_it() {
        let of = |path: &str| Route::of(&Location::of(Path::new(path)).unwrap());
        let urls = |route: Route| (route.url(), route.preview_url());
        let expected = |url: &str, preview: &str| (url.to_string(), preview.to_string());
        assert_eq!(of("content/about.md"), Route::Front);
        assert_eq!(of("content/credits.md"), Route::Section(Section::Credits));
        assert_eq!(of("content/notes/index.md"), Route::Section(Section::Notes));
        assert_eq!(
            urls(of("content/notes/A/B_c.md")),
            expected("/notes/a/b-c/", "/og-images/notes/a-b-c.png")
        );
        assert_eq!(
            urls(of("content/updates/new/index.md")),
            expected("/updates/new/", "/og-images/updates/new.png")
        );
    }
}
