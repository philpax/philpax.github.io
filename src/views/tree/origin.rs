//! What the URLs in a document become where it is shown.

use std::path::Path;

use paxsite_content::{Kind, Location, Url};
use paxsite_images::previews;

use crate::site::route::{Route, absolute};

/// Whether a URL is that of an image beside a document, of a kind that may have previews.
pub fn is_local_image(url: Url) -> bool {
    matches!(url, Url::File { path } if previews::may_have_previews(Path::new(path)))
}

/// The file that some Markdown is from and where it is shown, which decide what its URLs become.
#[derive(Debug, Clone, Copy)]
pub struct Origin<'p> {
    source_path: &'p Path,
    shown: Shown,
}

impl<'p> Origin<'p> {
    pub fn own_page(source_path: &'p Path) -> Self {
        let shown = Shown::OwnPage;
        Self { source_path, shown }
    }

    /// For Markdown that is shown on any page of the site, such as a list of documents.
    pub fn any_page(source_path: &'p Path) -> Self {
        let shown = Shown::AnyPage;
        Self { source_path, shown }
    }

    /// For Markdown in a feed, which is read away from the site, so its URLs have to be absolute.
    pub fn feed(source_path: &'p Path) -> Self {
        let shown = Shown::Feed;
        Self { source_path, shown }
    }

    pub fn source_path(self) -> &'p Path {
        self.source_path
    }

    /// The directory of the file, which its relative URLs start from.
    pub fn directory(self) -> &'p Path {
        self.source_path.parent().unwrap_or(Path::new(""))
    }

    /// Rewrites `url` to lead to the same place from where the document is shown. A document's file
    /// has no URL, so links to one have to be looked up first.
    pub fn resolve(self, url: &str) -> String {
        let is_fragment = match Url::of(url) {
            Url::External => return url.to_string(),
            Url::Fragment(_) if url.is_empty() => return String::new(),
            Url::Fragment(_) => true,
            Url::Document { .. } | Url::Site { .. } | Url::File { .. } => false,
        };
        let from_site = |url: &str| match self.shown {
            Shown::Feed => absolute(url),
            Shown::OwnPage | Shown::AnyPage => url.to_string(),
        };
        if url.starts_with('/') {
            return from_site(url);
        }
        // The files beside a document are served beside its page.
        let page = Location::of(self.source_path).filter(|page| match self.shown {
            Shown::AnyPage | Shown::Feed => true,
            // Relative URLs work on the document's own page. Those of a post's files are written in
            // full all the same.
            Shown::OwnPage => !is_fragment && page.is_of(Kind::Posts),
        });
        match page {
            Some(page) => {
                let url = url.strip_prefix("./").unwrap_or(url);
                from_site(&format!("{}{url}", Route::from(&page).url()))
            }
            None => url.to_string(),
        }
    }
}

// --- Private implementation details ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    OwnPage,
    AnyPage,
    Feed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_images_beside_a_document_are_local() {
        for (url, expected) in [
            ("a/PHOTO.JPG", true),
            ("clip.mp4", false),
            ("https://example.com/a.png", false),
            ("//example.com/a.png", false),
            ("", false),
        ] {
            assert_eq!(is_local_image(Url::of(url)), expected, "{url}");
        }
    }

    #[test]
    fn urls_lead_to_the_same_place_from_everywhere() {
        let post = Path::new("content/blog/a/index.md");
        let note = Path::new("content/notes/Some/Thing.md");
        let about = Path::new("content/about.md");
        let tags = Path::new("content/tags.toml");
        for (url, origin, expected) in [
            ("./b.png", Origin::own_page(note), "./b.png"),
            ("./b.png", Origin::own_page(post), "/blog/a/b.png"),
            ("./b.png", Origin::any_page(note), "/notes/some/thing/b.png"),
            ("b.png", Origin::any_page(about), "/b.png"),
            ("b.png", Origin::any_page(tags), "b.png"),
            (
                "b.png",
                Origin::feed(post),
                "https://philpax.me/blog/a/b.png",
            ),
            ("#part", Origin::own_page(post), "#part"),
            ("#part", Origin::any_page(post), "/blog/a/#part"),
            (
                "#part",
                Origin::feed(post),
                "https://philpax.me/blog/a/#part",
            ),
            ("/notes/", Origin::any_page(post), "/notes/"),
            ("/notes/", Origin::feed(post), "https://philpax.me/notes/"),
            ("mailto:a@b.c", Origin::feed(post), "mailto:a@b.c"),
            ("", Origin::feed(post), ""),
        ] {
            assert_eq!(origin.resolve(url), expected, "{url} {origin:?}");
        }
    }
}
