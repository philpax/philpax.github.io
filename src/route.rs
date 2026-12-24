//! Where everything on the site is.

use std::path::{Path, PathBuf};

use paxhtml::RoutePath;
use paxsite_content::{CONFIG, DocumentType, Location, SitePage, Stream, Tag};

use crate::section::Section;

/// A page.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    Front,
    /// The list of a stream's posts.
    Stream(Stream),
    /// The notes' own page, which every other note is under.
    Notes,
    Tags,
    Tag(Tag),
    Credits,
    /// GitHub Pages serves this for unknown paths.
    NotFound,
    /// A post, an update or a note.
    Document(Location),
}

impl Route {
    /// The page that shows the document at `location`.
    pub fn of(location: &Location) -> Self {
        match location.document_type {
            DocumentType::Note if location.id.is_empty() => Self::Notes,
            DocumentType::Post(_) | DocumentType::Note => Self::Document(location.clone()),
            DocumentType::Page(SitePage::About) => Self::Front,
            DocumentType::Page(SitePage::Credits) => Self::Credits,
        }
    }

    /// The part of the site that it belongs to.
    pub fn section(&self) -> Option<Section> {
        match self {
            Self::Front | Self::NotFound => None,
            Self::Stream(stream) => Some(Section::Stream(*stream)),
            Self::Notes => Some(Section::Notes),
            Self::Tags | Self::Tag(_) => Some(Section::Tags),
            Self::Credits => Some(Section::Credits),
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
            Self::Stream(stream) => ("pages", stream.dir_name().to_string()),
            Self::Tags => ("pages", "tags".to_string()),
            Self::Credits => ("pages", "credits".to_string()),
            Self::NotFound => ("pages", "404".to_string()),
            Self::Tag(tag) => ("tags", tag.clone()),
            Self::Notes => (Section::Notes.directory(), "index".to_string()),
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
        let directory = |section: Section| RoutePath::new([section.directory()], None);
        match self {
            Self::Front => RoutePath::new([], None),
            Self::Stream(stream) => directory(Section::Stream(*stream)),
            Self::Notes => directory(Section::Notes),
            Self::Tags => directory(Section::Tags),
            Self::Tag(tag) => RoutePath::new([Section::Tags.directory(), tag], None),
            Self::Credits => directory(Section::Credits),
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
        assert_eq!(of("content/credits.md"), Route::Credits);
        assert_eq!(of("content/notes/index.md"), Route::Notes);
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
