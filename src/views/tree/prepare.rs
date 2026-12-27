//! From a content tree to a [`Text`].

use std::collections::HashMap;

use futures_util::{
    FutureExt as _,
    future::{BoxFuture, join, join_all},
};
use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::{
    DocumentFile, Reference, Url, link_target, linked_file,
    tree::{self, Anchors, Node, plain_text},
};
use paxsite_engine::{Cx, Diagnostic};
use paxsite_images::previews;
use paxsite_syntax::{self as syntax, highlight, highlighter};

use super::{Code, Heading, Origin, Piece, Text, is_local_image};
use crate::{
    route::Route,
    site::needs_preview,
    views::components::{Definition, definition},
};

/// Prepares a whole document for one place. Reports what is wrong with it.
pub async fn prepare(cx: &Cx, root: &Node, origin: Origin<'_>) -> Text {
    let preparing = Preparing::new(cx, root, origin);
    let scope = Scope {
        is_line: false,
        note: None,
    };
    Text(preparing.pieces(root.children(), scope).await)
}

/// Prepares text for a line, such as a title or a description. Headings, paragraphs and tables are
/// reduced to what is in them, since any of them would end the `<p>` around it. A component that is
/// a block is an error.
pub async fn prepare_line(cx: &Cx, root: &Node, origin: Origin<'_>) -> Text {
    let preparing = Preparing::new(cx, root, origin);
    let scope = Scope {
        is_line: true,
        note: None,
    };
    Text(preparing.pieces(root.children(), scope).await)
}

/// What a component can use to load what it shows.
#[derive(Clone, Copy)]
pub struct Loading<'a> {
    pub cx: &'a Cx,
    pub origin: Origin<'a>,
    /// The whole text that it is in.
    pub root: &'a Node,
    /// The nodes before it that belong to it (see
    /// [`Component::count_before`](crate::views::components::Component::count_before)).
    pub before: &'a [Node],
}

/// An image, by the URLs of its sizes. They are all the same if there are no smaller ones.
#[derive(Debug, Clone, Default)]
pub struct Picture {
    pub full: String,
    pub preview: String,
    /// For layouts that show it less than half as wide as the text.
    pub small: String,
}

impl Loading<'_> {
    /// Finds the sizes of an image, given as its document names it.
    pub async fn picture(&self, url: &str) -> Picture {
        let has_previews = is_local_image(Url::of(url)) && {
            let image = linked_file(&self.reference(url));
            *self.cx.get(needs_preview(image)).await
        };
        let resolved = |url: &str| self.origin.resolve(url);
        let full = resolved(url);
        match has_previews {
            true => Picture {
                full,
                preview: resolved(&previews::preview_url(url)),
                small: resolved(&previews::small_preview_url(url)),
            },
            false => Picture {
                preview: full.clone(),
                small: full.clone(),
                full,
            },
        }
    }

    /// A URL together with the directory of the document that has it.
    pub fn reference(&self, url: &str) -> Reference {
        Reference {
            directory: self.origin.directory().to_path_buf(),
            url: url.to_string(),
        }
    }

    pub fn error(&self, message: impl Into<String>) {
        let source = self.origin.source_path();
        self.cx.report(Diagnostic::error(source, message));
    }

    pub fn warn(&self, message: impl Into<String>) {
        let source = self.origin.source_path();
        self.cx.report(Diagnostic::warning(source, message));
    }
}

// --- Private implementation details ---

struct Preparing<'a> {
    loading: Loading<'a>,
    anchors: Anchors<'a>,
    footnotes: Footnotes<'a>,
}

#[derive(Clone, Copy)]
struct Scope<'a> {
    is_line: bool,
    /// The footnote that is being prepared.
    note: Option<&'a OpenNote<'a>>,
}

struct OpenNote<'a> {
    identifier: &'a str,
    outer: Option<&'a OpenNote<'a>>,
}

impl<'a> Preparing<'a> {
    fn new(cx: &'a Cx, root: &'a Node, origin: Origin<'a>) -> Self {
        let loading = Loading {
            cx,
            origin,
            root,
            before: &[],
        };
        let footnotes = Footnotes::of(root);
        footnotes.report_broken(&loading);
        Self {
            loading,
            anchors: Anchors::of(root),
            footnotes,
        }
    }

    /// Prepares siblings, at once.
    fn pieces<'b>(&'b self, nodes: &'b [Node], scope: Scope<'b>) -> BoxFuture<'b, Vec<Piece>> {
        async move {
            let siblings = Sibling::all(nodes).into_iter();
            let pieces = siblings.map(|sibling| self.piece(sibling, scope));
            join_all(pieces).await.into_iter().flatten().collect()
        }
        .boxed()
    }

    async fn piece(&self, sibling: Sibling<'_>, scope: Scope<'_>) -> Vec<Piece> {
        let node = sibling.node;
        let children = async || self.pieces(node.children(), scope).await;
        let piece = match node {
            Node::Text(text) => Piece::Text(text.value.clone()),
            Node::Break => Piece::Break,
            Node::Strong(_) => Piece::Strong(children().await),
            Node::Emphasis(_) => Piece::Emphasis(children().await),
            Node::Delete(_) => Piece::Delete(children().await),
            Node::Blockquote(_) => match scope.is_line {
                true => Piece::Quote(children().await),
                false => Piece::Blockquote(children().await),
            },
            Node::List(list) => Piece::List {
                is_ordered: list.ordered,
                start: list.start.filter(|start| *start != 1),
                items: join_all(list.children.iter().map(|item| self.item(item, scope))).await,
            },
            Node::Code(code) => {
                let language = code.language();
                Piece::CodeBlock {
                    language: highlighter().language_name(language).to_string(),
                    code: self.block_code(language, &code.value).await,
                }
            }
            Node::InlineCode(code) => {
                let (language, code) = highlighter().parse_inline_code(&code.value);
                Piece::InlineCode(self.code("inline code", language, code).await)
            }
            Node::Image(image) => self.image(image).await,
            Node::Link(link) => {
                let (url, children) = join(self.link_url(link), children()).await;
                Piece::Link {
                    url,
                    title: link.title.clone(),
                    children,
                }
            }
            Node::Html(html) => match self.checked_html(&html.value) {
                true => Piece::Html(html.value.clone()),
                false => return vec![],
            },
            Node::Component(component) => {
                let component = self.component(component, sibling.before, scope).await;
                return component.into_iter().collect();
            }
            Node::Mistake(mistake) => {
                self.loading.error(&mistake.reason);
                return vec![];
            }
            Node::FootnoteReference(reference) => {
                let note = self.footnote(&reference.identifier, scope).await;
                return note.into_iter().collect();
            }
            // Shown where it is referred to.
            Node::FootnoteDefinition(_) => return vec![],

            Node::ThematicBreak if scope.is_line => return vec![],
            Node::Root(_)
            | Node::ListItem(_)
            | Node::TableRow(_)
            | Node::TableCell(_)
            | Node::Paragraph(_)
            | Node::Heading(_)
            | Node::Table(_)
                if scope.is_line =>
            {
                return children().await;
            }

            Node::ThematicBreak => Piece::Rule,
            Node::Paragraph(_) => Piece::Paragraph(children().await),
            Node::Heading(heading) => Piece::Heading(Heading {
                depth: heading.depth,
                anchor: self.anchors.get(node).to_string(),
                text: plain_text(node),
                contains_link: (node.descendants()).any(|node| matches!(node, Node::Link(_))),
                children: children().await,
            }),
            Node::Table(table) => self.table(table, scope).await,
            // These are only ever inside their own parents.
            Node::Root(_) | Node::ListItem(_) | Node::TableRow(_) | Node::TableCell(_) => {
                return children().await;
            }
        };
        vec![piece]
    }

    /// A paragraph that is the only one of its item is reduced to what is in it.
    async fn item(&self, item: &Node, scope: Scope<'_>) -> Vec<Piece> {
        let is_paragraph = |node: &&Node| matches!(node, Node::Paragraph(_));
        let children = item.children();
        if children.iter().filter(is_paragraph).count() != 1 {
            return self.pieces(children, scope).await;
        }
        let siblings = Sibling::all(children).into_iter();
        let pieces = siblings.map(async |sibling| match sibling.node {
            Node::Paragraph(paragraph) => self.pieces(&paragraph.children, scope).await,
            _ => self.piece(sibling, scope).await,
        });
        join_all(pieces).await.into_iter().flatten().collect()
    }

    /// The first row sets how many columns there are, and shorter rows are filled up.
    async fn table(&self, table: &tree::Table, scope: Scope<'_>) -> Piece {
        let rows = table.children.iter().map(async |row| {
            let cells = row.children().iter();
            join_all(cells.map(|cell| self.pieces(cell.children(), scope))).await
        });
        let mut rows = join_all(rows).await.into_iter();
        let head = rows.next().unwrap_or_default();
        let rows = rows.map(|mut row| {
            row.resize_with(row.len().max(head.len()), Vec::new);
            row
        });
        Piece::Table {
            rows: rows.collect(),
            head,
        }
    }

    async fn component(
        &self,
        component: &paxsite_content::Component,
        before: &[Node],
        scope: Scope<'_>,
    ) -> Option<Piece> {
        let name = &component.name;
        let Some(definition) = definition(name) else {
            let warning = format!("unknown custom element <{name}>");
            self.loading.warn(warning);
            return None;
        };
        let error = match (scope.is_line && definition.is_block, &component.children) {
            (true, _) => format!("<{name}> can't be in a line, such as a title or a footnote"),
            (_, None) if definition.holds_text => format!("<{name}> requires a closing tag"),
            (_, Some(_)) if !definition.holds_text => {
                format!("<{name}> can't hold anything: write <{name} />")
            }
            _ => {
                let loading = Loading {
                    before,
                    ..self.loading
                };
                let children = match definition.holds_text {
                    true => component.children.as_deref().unwrap_or_default(),
                    false => before,
                };
                let load = (definition.load)(component, &loading);
                let (component, children) = join(load, self.pieces(children, scope)).await;
                match component {
                    Ok(component) => {
                        return Some(Piece::Component {
                            component,
                            children,
                        });
                    }
                    Err(error) => error,
                }
            }
        };
        self.loading.error(error);
        None
    }

    async fn footnote(&self, identifier: &str, scope: Scope<'_>) -> Option<Piece> {
        // One without a definition is text, and is reported with the rest of those.
        let (identifier, definition) = self.footnotes.definitions.get_key_value(identifier)?;
        let mut open = std::iter::successors(scope.note, |note| note.outer);
        if open.any(|note| note.identifier == *identifier) {
            let error = broken_footnote(identifier, "the note refers to itself");
            self.loading.error(error);
            return None;
        }
        let note = OpenNote {
            identifier,
            outer: scope.note,
        };
        let scope = Scope {
            is_line: true,
            note: Some(&note),
        };
        Some(Piece::Footnote {
            identifier: identifier.to_string(),
            number: self.footnotes.numbers.get(identifier).copied()?,
            note: self.pieces(definition, scope).await,
        })
    }

    /// Image syntax is also used for video clips.
    async fn image(&self, image: &tree::Image) -> Piece {
        let tree::Image { alt, url, title } = image;
        if url.is_empty() {
            self.loading.warn(format!("empty image source: ![{alt}]()"));
        }
        let lowercase = url.to_lowercase();
        let is_video = [".mp4", ".webm", ".mov", ".avi", ".mkv", ".ogv"]
            .iter()
            .any(|extension| lowercase.ends_with(extension));
        match is_video {
            true => Piece::Video {
                url: self.loading.origin.resolve(url),
                alt: alt.clone(),
            },
            false => Piece::Image {
                picture: self.loading.picture(url).await,
                alt: alt.clone(),
                title: title.clone(),
            },
        }
    }

    /// For the file of another document, this is the URL of its page. A broken link stays as it is
    /// written: links are checked for the whole site, whether or not a page shows them.
    async fn link_url(&self, link: &tree::Link) -> String {
        let tree::Link { children, url, .. } = link;
        if url.is_empty() {
            let text: String = children.iter().map(plain_text).collect();
            self.loading.warn(format!("empty link target: [{text}]()"));
        }
        let origin = self.loading.origin;
        let Url::Document { fragment, .. } = Url::of(url) else {
            return origin.resolve(url);
        };
        let document = DocumentFile::at(&linked_file(&self.loading.reference(url)));
        let target = match document {
            Some(document) => Option::clone(&*self.loading.cx.get(link_target(document)).await),
            None => None,
        };
        let Some(target) = target else {
            return origin.resolve(url);
        };
        let fragment = fragment.map(|fragment| format!("#{fragment}"));
        origin.resolve(&(Route::from(&target).url() + &fragment.unwrap_or_default()))
    }

    async fn block_code(&self, language: Option<&str>, code: &str) -> Code {
        if let Some(language) = language
            && language != "text"
            && highlighter().grammar(Some(language)).is_none()
        {
            self.loading.warn(format!(
                "unsupported language '{language}', rendering as plain text"
            ));
        }
        self.code("code block", language, code).await
    }

    async fn code(&self, what: &str, language: Option<&str>, code: &str) -> Code {
        let Some(grammar) = highlighter().grammar(language) else {
            return Code::Plain(code.to_string());
        };
        let highlighted = highlight(syntax::Code {
            grammar: grammar.to_string(),
            source: code.to_string(),
        });
        let highlighted = self.loading.cx.get(highlighted).await;
        if let Err(error) = &*highlighted {
            let error = format!("failed to highlight {what}: {error}");
            self.loading.error(error);
        }
        Code::Highlighted(highlighted)
    }

    /// Whether HTML that isn't a component's can be shown. It is passed through as it is.
    fn checked_html(&self, html: &str) -> bool {
        let bump = Bump::new();
        let error = match paxhtml::parse_html(&bump, html) {
            Ok(element) => component_inside(&element)
                .map(|name| format!("<{name}> can't be inside other HTML")),
            Err(error) => Some(format!("failed to parse HTML {html:?}: {error}")),
        };
        let is_right = error.is_none();
        if let Some(error) = error {
            self.loading.error(error);
        }
        is_right
    }
}

/// A node, and the siblings before it that belong to it.
#[derive(Clone, Copy)]
struct Sibling<'a> {
    node: &'a Node,
    before: &'a [Node],
}

impl<'a> Sibling<'a> {
    /// Every node that doesn't belong to one after it.
    fn all(nodes: &'a [Node]) -> Vec<Self> {
        let mut siblings = Vec::with_capacity(nodes.len());
        for (index, node) in nodes.iter().enumerate() {
            let count = match node {
                Node::Component(component) => definition(&component.name)
                    .map_or(0, |definition: Definition| {
                        (definition.count_before)(&nodes[..index])
                    }),
                _ => 0,
            };
            siblings.truncate(siblings.len().saturating_sub(count));
            siblings.push(Self {
                node,
                before: &nodes[index - count..index],
            });
        }
        siblings
    }
}

#[derive(Default)]
struct Footnotes<'a> {
    definitions: HashMap<&'a str, &'a [Node]>,
    /// In order of first reference, from 1.
    numbers: HashMap<&'a str, usize>,
}

impl<'a> Footnotes<'a> {
    fn of(root: &'a Node) -> Self {
        let definitions = root.descendants().filter_map(|node| match node {
            Node::FootnoteDefinition(note) => Some((&*note.identifier, &*note.children)),
            _ => None,
        });
        let mut footnotes = Self {
            definitions: definitions.collect(),
            numbers: HashMap::new(),
        };
        footnotes.number(root.children(), &mut vec![]);
        footnotes
    }

    /// `open` are the notes that `nodes` are in.
    fn number(&mut self, nodes: &'a [Node], open: &mut Vec<&'a str>) {
        for node in nodes {
            match node {
                Node::FootnoteDefinition(_) => {}
                Node::FootnoteReference(reference) => {
                    let identifier = &*reference.identifier;
                    let Some(&note) = self.definitions.get(identifier) else {
                        continue;
                    };
                    if open.contains(&identifier) {
                        continue;
                    }
                    let next = self.numbers.len() + 1;
                    self.numbers.entry(identifier).or_insert(next);
                    open.push(identifier);
                    self.number(note, open);
                    open.pop();
                }
                _ => self.number(node.children(), open),
            }
        }
    }

    /// Reports the `[^ident]`s left in the text. The Markdown parser keeps a reference as plain
    /// text, rather than a [`Node::FootnoteReference`], if it finds no definition. A document is
    /// parsed in two parts, so a definition in the other part isn't found either.
    fn report_broken(&self, loading: &Loading) {
        for node in loading.root.descendants() {
            let Node::Text(text) = node else { continue };
            for identifier in scan_footnote_refs(&text.value) {
                let is_defined = self.definitions.contains_key(&*identifier.to_lowercase());
                let why = match is_defined {
                    true => "the definition is on the other side of <!-- more -->",
                    false => "definition not found",
                };
                loading.error(broken_footnote(identifier, why));
            }
        }
    }
}

fn broken_footnote(identifier: &str, why: &str) -> String {
    format!("broken footnote reference '[^{identifier}]': {why}")
}

/// The identifiers of the `[^ident]`s in `text`, without those that are empty or have whitespace.
fn scan_footnote_refs(text: &str) -> Vec<&str> {
    let mut refs = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'^' {
            let start = i + 2;
            if let Some(rel) = bytes[start..].iter().position(|&b| b == b']') {
                let end = start + rel;
                let ident = &text[start..end];
                if !ident.is_empty() && !ident.chars().any(char::is_whitespace) {
                    refs.push(ident);
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    refs
}

/// The name of a component inside raw HTML, where it wasn't parsed as one.
fn component_inside<'e>(element: &'e Element) -> Option<&'e str> {
    let (name, children) = match element {
        Element::Tag { name, children, .. } => (Some(name.as_str()), children),
        Element::Fragment { children } => (None, children),
        _ => return None,
    };
    name.filter(|name| name.starts_with(|c: char| c.is_ascii_uppercase()))
        .or_else(|| children.iter().find_map(component_inside))
}
