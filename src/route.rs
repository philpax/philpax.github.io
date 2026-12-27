//! The URLs and output paths of the site's pages, and of its other files at fixed addresses.

use std::path::{Path, PathBuf};

use paxhtml::RoutePath;
use paxsite_content::{
    CONFIG, DocumentFile, Kind, Location, SectionId,
    tags::{Tag, tags_section},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    Front,
    /// The own page of a section. It can be a document.
    Section(SectionId),
    Tag(Tag),
    /// GitHub Pages serves this for unknown paths.
    NotFound,
    /// A document in a section.
    Document(Location),
}

impl From<&Location> for Route {
    fn from(location: &Location) -> Self {
        match location.section {
            None => Self::Front,
            Some(section) if location.is_section_page() => Self::Section(section),
            Some(_) => Self::Document(location.clone()),
        }
    }
}

impl From<&DocumentFile> for Route {
    fn from(document: &DocumentFile) -> Self {
        document.location().into()
    }
}

impl Route {
    pub fn section(&self) -> Option<SectionId> {
        match self {
            Self::Front | Self::NotFound => None,
            Self::Section(section) => Some(*section),
            Self::Tag(_) => Some(tags_section()),
            Self::Document(location) => location.section,
        }
    }

    pub fn url(&self) -> String {
        self.path().url_path()
    }

    /// The page's file, from the root of the output.
    pub fn output(&self) -> PathBuf {
        self.path().file_path(Path::new(""))
    }

    /// `None` for the not-found page, which is served at any address.
    pub fn canonical_url(&self) -> Option<String> {
        (*self != Self::NotFound).then(|| absolute(&self.url()))
    }

    /// The image shown for the page where it is shared.
    pub fn preview_url(&self) -> String {
        let (directory, name) = match self {
            Self::Front => ("pages", "index".to_string()),
            Self::NotFound => ("pages", "404".to_string()),
            Self::Section(section) => match section.kind {
                Kind::Notes => (section.name, "index".to_string()),
                Kind::Posts | Kind::Tags | Kind::Page => ("pages", section.name.to_string()),
            },
            Self::Tag(tag) => (tags_section().name, tag.clone()),
            Self::Document(location) => {
                let directory = location.section.map_or("pages", |section| section.name);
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
    Feed(SectionId),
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

/// The full address of `url`, which is from the root of the site, for use outside the site.
pub fn absolute(url: &str) -> String {
    format!("{}{url}", CONFIG.base_url)
}

// --- Private implementation details ---

impl Route {
    fn path(&self) -> RoutePath {
        match self {
            Self::Front => RoutePath::new([], None),
            Self::Section(section) => RoutePath::new([section.name], None),
            Self::Tag(tag) => RoutePath::new([tags_section().name, tag], None),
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
            Self::Feed(section) => format!("{}.rss", section.name),
        };
        RoutePath::new([], name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_on_the_page_that_shows_it() {
        let of = |path: &str| Route::from(&Location::of(Path::new(path)).unwrap());
        let section = |name| Route::Section(SectionId::named(name));
        let urls = |route: Route| (route.url(), route.preview_url());
        let expected = |url: &str, preview: &str| (url.to_string(), preview.to_string());
        assert_eq!(of("content/about.md"), Route::Front);
        assert_eq!(of("content/credits.md"), section("credits"));
        assert_eq!(of("content/notes/index.md"), section("notes"));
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
