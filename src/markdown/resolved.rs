//! What Markdown refers to outside itself. Rendering reads nothing: [`Needs`] walks the
//! Markdown that a page will show and lists what it refers to, and the page then looks each of
//! those up to make the [`Resolved`] that the converter works from.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{
    bluesky::BlueskyPostData,
    md::{Component, Node},
};
use paxsite_music::MusicLibrary;

use super::Url;
use crate::syntax::highlighter;

/// A URL as a document in `directory` writes it. Several documents can be rendered on one
/// page, and the same URL means something else in each directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Reference {
    pub directory: PathBuf,
    pub url: String,
}

/// Code in a language that can be highlighted.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Code {
    pub grammar: String,
    pub source: String,
}

/// What some Markdown refers to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// Links to other documents' files.
    pub links: BTreeSet<Reference>,
    /// Images that may have a preview.
    pub images: BTreeSet<Reference>,
    /// Bluesky posts, by their URL. Each directory keeps its own archive of one.
    pub embeds: BTreeSet<Reference>,
    pub code: BTreeSet<Code>,
    pub music_library: bool,
}

impl Needs {
    /// Adds everything that `node`, from the file at `source_path`, refers to.
    pub fn add(&mut self, node: &Node, source_path: &Path) {
        let directory = source_path.parent().unwrap_or(Path::new(""));
        for node in node.descendants() {
            self.add_node(node, directory);
        }
    }

    /// Adds what `node` refers to by itself.
    fn add_node(&mut self, node: &Node, directory: &Path) {
        let reference = |url: &str| Reference {
            directory: directory.to_path_buf(),
            url: url.to_string(),
        };
        match node {
            Node::Link(link) if matches!(Url::of(&link.url), Url::Document { .. }) => {
                self.links.insert(reference(&link.url));
            }
            Node::Image(image) if Url::of(&image.url).is_local_image() => {
                self.images.insert(reference(&image.url));
            }
            Node::Code(code) => self.add_code(code.language(), &code.value),
            Node::InlineCode(code) => {
                let (language, source) = highlighter().parse_inline_code(&code.value);
                self.add_code(language, source);
            }
            Node::Component(component) => match component {
                Component::BlueskyPost { url } => {
                    self.embeds.insert(reference(url));
                }
                Component::CityPoster { image, .. } if Url::of(image).is_local_image() => {
                    self.images.insert(reference(image));
                }
                Component::MusicLibrary => self.music_library = true,
                Component::CityPoster { .. }
                | Component::PrTimeline
                | Component::PrMeta(_)
                | Component::PullRequest { .. }
                | Component::MonthDayDate { .. }
                | Component::MonthDayDateRange { .. }
                | Component::Unknown { .. }
                | Component::Invalid { .. } => {}
            },
            _ => {}
        }
    }

    fn add_code(&mut self, language: Option<&str>, source: &str) {
        if let Some(grammar) = highlighter().grammar(language) {
            self.code.insert(Code {
                grammar: grammar.to_string(),
                source: source.to_string(),
            });
        }
    }
}

/// What the references in some [`Needs`] turned out to be.
#[derive(Default)]
pub struct Resolved {
    /// The URL to link to, with its fragment, or `None` if there is no such document.
    pub links: References<Option<String>>,
    /// Whether the image has previews.
    pub previews: References<bool>,
    pub embeds: References<Arc<Embed>>,
    /// HTML by grammar and then by source.
    pub code: HashMap<String, HashMap<String, Arc<Highlighted>>>,
    /// `Some(None)` if there is no library to show, which is an error of the whole site.
    pub music_library: Option<Option<Arc<MusicLibrary>>>,
}

/// The HTML of highlighted code, or why it could not be highlighted.
pub type Highlighted = Result<String, String>;

/// An embedded Bluesky post.
#[derive(Debug, Clone, PartialEq)]
pub enum Embed {
    Archived(Box<BlueskyPostData>),
    /// Nothing has been fetched yet.
    Missing,
    /// There can't be such a post, or its archive can't be read. This says why.
    Invalid(String),
}

impl Embed {
    /// What is wrong with the post at `url`, if anything is.
    pub fn error(&self, url: &str) -> Option<String> {
        match self {
            Self::Invalid(error) => Some(format!("the Bluesky post {url}: {error}")),
            Self::Archived(_) | Self::Missing => None,
        }
    }
}

/// Something for each [`Reference`].
pub struct References<V>(HashMap<PathBuf, HashMap<String, V>>);

impl<V> Default for References<V> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<V> References<V> {
    pub fn insert(&mut self, reference: Reference, value: V) {
        self.0
            .entry(reference.directory)
            .or_default()
            .insert(reference.url, value);
    }

    pub fn get(&self, directory: &Path, url: &str) -> Option<&V> {
        self.0.get(directory)?.get(url)
    }
}

impl Resolved {
    pub fn insert_code(&mut self, code: Code, html: Arc<Highlighted>) {
        self.code
            .entry(code.grammar)
            .or_default()
            .insert(code.source, html);
    }

    pub fn highlighted(&self, grammar: &str, source: &str) -> Option<&Highlighted> {
        self.code.get(grammar)?.get(source).map(Arc::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use paxsite_content::parse_markdown;

    use super::*;
    use crate::markdown::{
        Mode,
        testing::{origin, render_with},
    };

    #[test]
    fn everything_the_converter_looks_up_is_listed() {
        let markdown = r#"
[one](other.md#part), [two](/blog/), [three](https://example.com/a.md) and `rs:Option<T>`, `plain`.[^n]

- ![deep](deep.png) ![video](clip.mp4) ![far](https://example.com/a.png)

```toml
a = 1
```

```text
b
```

<CityPoster image="city.jpg">

[in a caption](caption.md)

</CityPoster>

<BlueskyPost post="https://bsky.app/profile/a.test/post/1" />

<MusicLibrary />

[^n]: A note with [a link](note.md).
"#;
        let root = parse_markdown(markdown);
        let mut needs = Needs::default();
        needs.add(&root, origin().source_path());
        let mut resolved = Resolved::default();
        for link in needs.links {
            resolved.links.insert(link, None);
        }
        for image in needs.images {
            resolved.previews.insert(image, false);
        }
        for post in needs.embeds {
            resolved.embeds.insert(post, Arc::new(Embed::Missing));
        }
        resolved.music_library = needs.music_library.then_some(None);
        let (_, problems) = render_with(resolved, &root, origin(), Mode::Blocks);
        assert_eq!(
            problems,
            [
                "warning: the Bluesky post https://bsky.app/profile/a.test/post/1 has not been fetched yet"
            ]
        );
    }
}
