//! What Markdown refers to outside itself. Rendering reads nothing: [`Needs`] walks the
//! Markdown that a page will show and lists what it refers to, and the page then looks each of
//! those up to make the [`Resolved`] that the converter works from.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxhtml::bumpalo::Bump;
use paxsite_content::{bluesky::BlueskyPostData, md::Node};
use paxsite_music::MusicLibrary;

use crate::{
    markdown::is_document_link, previews::is_local_image, syntax::highlighter,
    views::components::PrMeta,
};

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
    /// `<PrMeta>` tags.
    pub pr_metas: BTreeSet<String>,
    pub music_library: bool,
}

impl Needs {
    /// Adds everything that `node`, from the file at `source_path`, refers to.
    pub fn add(&mut self, node: &Node, source_path: &Path) {
        let directory = source_path.parent().unwrap_or(Path::new(""));
        self.walk(node, directory);
    }

    fn walk(&mut self, node: &Node, directory: &Path) {
        let reference = |url: &str| Reference {
            directory: directory.to_path_buf(),
            url: url.to_string(),
        };
        match node {
            Node::Link(link) if is_document_link(&link.url) => {
                self.links.insert(reference(&link.url));
            }
            Node::Image(image) if is_local_image(&image.url) => {
                self.images.insert(reference(&image.url));
            }
            Node::Code(code) => self.add_code(code.language(), &code.value),
            Node::InlineCode(code) => {
                let (language, source) = highlighter().parse_inline_code(&code.value);
                self.add_code(language, source);
            }
            Node::Html(html) if PrMeta::opens(&html.value) => {
                self.pr_metas.insert(html.value.clone());
            }
            Node::Html(html) => match component(&html.value) {
                Some(Component::BlueskyPost { url }) => {
                    self.embeds.insert(reference(&url));
                }
                Some(Component::CityPoster { image }) if is_local_image(&image) => {
                    self.images.insert(reference(&image));
                }
                Some(Component::MusicLibrary) => self.music_library = true,
                Some(Component::CityPoster { .. }) | None => {}
            },
            _ => {}
        }
        for child in node.children() {
            self.walk(child, directory);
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
    /// By the HTML of the tag.
    pub pr_metas: HashMap<String, Arc<Option<PrMeta>>>,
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

    /// What a `<PrMeta>` tag says, or `None` if its HTML is wrong.
    pub fn pr_meta(&self, html: &str) -> Arc<Option<PrMeta>> {
        let known = self.pr_metas.get(html).cloned();
        known.unwrap_or_else(|| Arc::new(PrMeta::parse(html)))
    }

    pub fn highlighted(&self, grammar: &str, source: &str) -> Option<&Highlighted> {
        self.code.get(grammar)?.get(source).map(Arc::as_ref)
    }
}

/// A component that shows something from outside its document.
#[derive(Debug, PartialEq, Eq)]
pub enum Component {
    BlueskyPost { url: String },
    CityPoster { image: String },
    MusicLibrary,
}

/// The component that an HTML node opens, if its tag has what it requires.
pub fn component(html: &str) -> Option<Component> {
    let html = html.trim();
    // Most HTML is none of these, and parsing it takes longer than this.
    if !["<BlueskyPost", "<CityPoster", "<MusicLibrary"]
        .iter()
        .any(|tag| html.starts_with(tag))
    {
        return None;
    }
    let bump = Bump::new();
    let element = paxhtml::parse_element_with_children(&bump, html, []).ok()?;
    let attribute = |name: &str| Some(element.attr(name)?.value_as_str()?.to_string());
    match element.tag()? {
        "BlueskyPost" => Some(Component::BlueskyPost {
            url: attribute("post")?,
        }),
        "CityPoster" => Some(Component::CityPoster {
            image: attribute("image")?,
        }),
        "MusicLibrary" => Some(Component::MusicLibrary),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use paxsite_content::parse_markdown;

    use super::*;

    #[test]
    fn everything_the_converter_looks_up_is_found() {
        let markdown = r#"
[one](other.md#part), [two](/blog/), [three](https://example.com/a.md) and `rs:Option<T>`, `plain`.[^n]

- ![deep](deep.png) ![video](clip.mp4) ![far](https://example.com/a.png)

```toml
a = 1
```

```unknown
b
```

<CityPoster image="city.jpg">

[in a caption](caption.md)

</CityPoster>

<BlueskyPost post="https://bsky.app/profile/a.test/post/1" />

<MusicLibrary />

[^n]: A note with [a link](note.md).
"#;
        let mut needs = Needs::default();
        needs.add(&parse_markdown(markdown), Path::new("content/notes/a.md"));
        let urls = |references: &BTreeSet<Reference>| -> Vec<String> {
            assert!(
                references
                    .iter()
                    .all(|r| r.directory == Path::new("content/notes"))
            );
            references.iter().map(|r| r.url.clone()).collect()
        };
        assert_eq!(
            urls(&needs.links),
            ["caption.md", "note.md", "other.md#part"]
        );
        assert_eq!(urls(&needs.images), ["city.jpg", "deep.png"]);
        assert_eq!(
            urls(&needs.embeds),
            ["https://bsky.app/profile/a.test/post/1"]
        );
        let code: Vec<_> = needs.code.iter().map(|c| c.grammar.as_str()).collect();
        assert_eq!(code, ["rust", "toml"]);
        assert!(needs.music_library);
    }
}
