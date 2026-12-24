use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use paxhtml::{builder::Builder, html};

use crate::{
    previews,
    resolved::Embed,
    syntax::{CodeKind, highlighter},
    views::{
        ViewContext,
        components::{
            self, CodeBlock, CodeBlockProps, Footnote, FootnoteProps, Heading, HeadingProps,
            InlineCode, InlineCodeProps, PrEntry, destination_class,
        },
    },
};

use paxsite_content::md::Component;
pub use paxsite_content::md::Node;

pub struct MarkdownConverter<'a> {
    pub context: ViewContext<'a>,
    /// Shared with the converters of the notes themselves.
    pub footnotes: Rc<HashMap<String, Vec<Node>>>,
    /// The notes being rendered, outermost first, to find one that contains itself.
    pub open_footnotes: Vec<String>,
    pub without_blocking_elements: bool,
    pub strip_links: bool,
    pub footnote_counter: HashMap<String, usize>,
    pub next_footnote_number: usize,
    /// The file the Markdown is from. Its relative links resolve against it, and problems
    /// are reported against it.
    pub source_path: PathBuf,
    pub document_base_url: Option<String>,
    pub website_base_url: Option<String>,
    pub pr_entries: Vec<PrEntry>,
}
impl<'a> MarkdownConverter<'a> {
    pub fn new(context: ViewContext<'a>, source_path: impl Into<PathBuf>) -> Self {
        Self {
            context,
            footnotes: Rc::default(),
            open_footnotes: Vec::new(),
            without_blocking_elements: false,
            strip_links: false,
            footnote_counter: HashMap::new(),
            next_footnote_number: 1,
            source_path: source_path.into(),
            document_base_url: None,
            website_base_url: None,
            pr_entries: Vec::new(),
        }
    }

    /// Provide a pre-collected list of PR entries (used to render `<PrTimeline />`).
    pub fn with_pr_entries(mut self, entries: Vec<PrEntry>) -> Self {
        self.pr_entries = entries;
        self
    }

    /// Set the document's base URL (e.g. `/updates/the-big-claude-down/`), so that
    /// relative URLs in images and links resolve against the document rather than the
    /// page being rendered. Required when rendering a document's content on a page that
    /// isn't the document's own URL (e.g. index views).
    pub fn with_document_base_url(mut self, url: impl Into<String>) -> Self {
        self.document_base_url = Some(url.into());
        self
    }

    /// Set the website's base URL (e.g. `https://philpax.me`). When set, site-absolute
    /// paths like `/og-images/foo.png` are rewritten to fully-absolute URLs, and
    /// relative URLs are also rooted against the website. Used for RSS, where feed
    /// readers don't share a site context.
    pub fn with_website_base_url(mut self, url: impl Into<String>) -> Self {
        self.website_base_url = Some(url.into());
        self
    }

    /// Don't generate any elements that would otherwise cause a `<p>` to self-close;
    /// instead, just return their children.
    pub fn without_blocking_elements(mut self) -> Self {
        self.without_blocking_elements = true;
        self
    }

    /// Strip links, rendering only their text content.
    /// Useful for TOC generation where nested links are invalid.
    pub fn strip_links(mut self) -> Self {
        self.strip_links = true;
        self
    }

    /// Render a document body in sections: each heading and what follows it, up to
    /// the next heading at its level or above, is a `<section>`, so the markup nests as
    /// the outline does. The caller puts it in a `.prose` element; block components
    /// (`<PrTimeline />`, `<BlueskyPost />`, `<MusicLibrary />`, `<CityPoster>`) sit
    /// in it where they're written, and are kept from prose styles by their `.embed`
    /// class.
    pub fn convert_blocks(&mut self, root: &Node) -> paxhtml::Element<'a> {
        let b = Builder::new(self.context.bump);

        // Footnotes are collected once, over the whole document.
        self.gather_footnotes(root);

        b.fragment(self.sections(root.children(), root, false))
    }

    pub fn convert(&mut self, node: &Node, parent_node: Option<&Node>) -> paxhtml::Element<'a> {
        let bump = self.context.bump;
        let b = Builder::new(bump);

        // Only gather footnotes at the root level: there's no parent, and this isn't a note.
        if parent_node.is_none() && self.open_footnotes.is_empty() {
            self.gather_footnotes(node);
        }

        match node {
            Node::Root(r) => self.convert_many(&r.children, Some(node)),

            Node::Heading(h) => {
                let children = self.convert_many(&h.children, Some(node));
                if self.without_blocking_elements {
                    return children;
                }
                Heading(
                    bump,
                    HeadingProps {
                        level: h.depth + 1,
                        id: heading_id(node),
                        class: String::new(),
                        contains_link: contains_link(&h.children),
                        children: Some(children),
                    },
                )
            }
            Node::Text(t) => b.text(&t.value),
            Node::Paragraph(p) => {
                let children = self.convert_many(&p.children, Some(node));
                if self.without_blocking_elements {
                    children
                } else {
                    b.p([])(children)
                }
            }
            Node::Strong(s) => b.strong([])(self.convert_many(&s.children, Some(node))),
            Node::Emphasis(em) => b.em([])(self.convert_many(&em.children, Some(node))),
            Node::Delete(d) => b.s([])(self.convert_many(&d.children, Some(node))),
            Node::List(l) => {
                let children = self.convert_many(&l.children, Some(node));
                if l.ordered {
                    let start = l
                        .start
                        .filter(|start| *start != 1)
                        .map(|start| b.attr(("start", start.to_string())));
                    b.ol(start)(children)
                } else {
                    b.ul([])(children)
                }
            }
            Node::ListItem(li) => {
                // A single-paragraph item is rendered tight: contents go straight into the item.
                let has_one_paragraph = li
                    .children
                    .iter()
                    .filter(|c| matches!(c, Node::Paragraph(_)))
                    .count()
                    == 1;

                if has_one_paragraph {
                    let mut children = Vec::new();
                    for child in &li.children {
                        if let Node::Paragraph(p) = child {
                            children.extend(p.children.iter().map(|n| self.convert(n, Some(node))));
                        } else {
                            children.push(self.convert(child, Some(node)));
                        }
                    }
                    b.li([])(b.fragment(children))
                } else {
                    b.li([])(self.convert_many(&li.children, Some(node)))
                }
            }
            // Language defaults to `text`.
            Node::Code(c) => {
                let language = c.language();
                let highlighted = self.highlight(language, &c.value, CodeKind::Block);
                html! { in bump;
                    <CodeBlock language={highlighter().language_name(language)}>
                        {highlighted}
                    </CodeBlock>
                }
            }
            Node::Blockquote(bq) => {
                let children = self.convert_many(&bq.children, Some(node));
                if self.without_blocking_elements {
                    b.q([])(children)
                } else {
                    b.blockquote([])(children)
                }
            }
            Node::Break => b.br([]),
            Node::InlineCode(c) => {
                let (language, code) = highlighter().parse_inline_code(&c.value);
                let highlighted = self.highlight(language, code, CodeKind::Inline);
                html! { in bump; <InlineCode>{highlighted}</InlineCode> }
            }
            Node::Image(i) => {
                if i.url.is_empty() {
                    self.warn(format!("empty image source: ![{}]()", i.alt));
                }
                // Image syntax is also used for video clips, which an <img> can't show.
                let lowercase = i.url.to_lowercase();
                let is_video = [".mp4", ".webm", ".mov", ".avi", ".mkv", ".ogv"]
                    .iter()
                    .any(|extension| lowercase.ends_with(extension));

                if is_video {
                    b.video([
                        b.attr(("src", self.resolve_relative_url(&i.url))),
                        b.attr("controls"),
                        b.attr("loop"),
                        b.attr("muted"),
                        b.attr("playsinline"),
                        b.attr(("preload", "metadata")),
                    ])(paxhtml::Element::Empty)
                } else {
                    // Local images show their preview, linking to the original.
                    let src_url = match self.has_preview(&i.url) {
                        true => previews::preview_url(&i.url),
                        false => i.url.clone(),
                    };
                    let title = i.title.as_ref().map(|t| b.attr(("title", t.as_str())));
                    b.a([b.attr(("href", self.resolve_relative_url(&i.url)))])(
                        b.img(
                            [
                                b.attr(("src", self.resolve_relative_url(&src_url))),
                                b.attr(("alt", i.alt.as_str())),
                                b.attr(("loading", "lazy")),
                            ]
                            .into_iter()
                            .chain(title),
                        ),
                    )
                }
            }
            // Internal links get their target section's class; same-page links get `link-here`.
            Node::Link(l) => {
                if l.url.is_empty() {
                    self.warn(format!(
                        "empty link target: [{}]()",
                        inner_text(node, None).trim()
                    ));
                }
                let url = self.resolve_relative_url(&self.resolve_link_url(&l.url));
                let children = self.convert_many(&l.children, Some(node));
                if self.strip_links {
                    return children;
                }
                let class = if url.starts_with('#') {
                    Some("link-here".to_string())
                } else {
                    destination_class(&url)
                };
                let attrs = [
                    class.map(|class| b.attr(("class", class.as_str()))),
                    l.title
                        .as_ref()
                        .map(|title| b.attr(("title", title.as_str()))),
                ];
                b.a(std::iter::once(b.attr(("href", url.as_str())))
                    .chain(attrs.into_iter().flatten()))(children)
            }
            Node::Html(h) => self.convert_html(&h.value),
            Node::Component(component) => self.convert_component(component, node),
            Node::FootnoteReference(r) => self.convert_footnote_reference(&r.identifier),

            Node::Table(t) => {
                if self.without_blocking_elements {
                    return self.convert_many(&t.children, Some(node));
                }
                // The header row sets the column count; shorter rows are padded (as in GFM).
                let mut rows = t.children.iter();
                let columns = t.children.first().map_or(0, |row| row.children().len());
                let head = rows
                    .next()
                    .map(|row| b.thead([])(b.tr([])(self.convert_cells(row, "th", columns))));
                let body: Vec<_> = rows
                    .map(|row| b.tr([])(self.convert_cells(row, "td", columns)))
                    .collect();
                b.table([])(b.fragment([head.unwrap_or_default(), b.tbody([])(b.fragment(body))]))
            }
            Node::TableRow(t) => {
                if self.without_blocking_elements {
                    self.convert_many(&t.children, Some(node))
                } else {
                    let columns = t.children.len();
                    b.tr([])(self.convert_cells(node, "td", columns))
                }
            }
            Node::TableCell(t) => {
                let children = self.convert_many(&t.children, Some(node));
                if self.without_blocking_elements {
                    children
                } else {
                    b.td([])(children)
                }
            }
            Node::ThematicBreak => {
                if self.without_blocking_elements {
                    paxhtml::Element::Empty
                } else {
                    b.hr([])
                }
            }

            // Handled elsewhere
            Node::FootnoteDefinition(_) => paxhtml::Element::Empty,
        }
    }

    /// `nodes`, with each of its sections in a `<section>`. With `opens_section`, the
    /// first node is the enclosing section's own heading.
    fn sections(
        &mut self,
        nodes: &[Node],
        root: &Node,
        opens_section: bool,
    ) -> Vec<paxhtml::Element<'a>> {
        let bump = self.context.bump;
        let headings = top_level_headings(nodes);
        let mut rest = &headings[usize::from(opens_section).min(headings.len())..];

        let intro_end = rest.first().map_or(nodes.len(), |&(index, _)| index);
        let mut children = vec![self.convert_many(&nodes[..intro_end], Some(root))];
        while let Some((&(start, depth), later)) = rest.split_first() {
            // A section runs to the next heading at its level or above; deeper ones nest.
            let next = later.iter().position(|&(_, d)| d <= depth);
            let end = next.map_or(nodes.len(), |n| later[n].0);
            let section = self.sections(&nodes[start..end], root, true);
            children.push(html! { in bump; <section>#{section}</section> });
            rest = next.map_or(&[], |n| &later[n..]);
        }
        children
    }

    /// Rewrites a URL to resolve outside the document's own page: relative paths are
    /// rooted at `document_base_url`, and with `website_base_url` set, site-absolute
    /// paths are made fully absolute. External, fragment, protocol-relative, `mailto:`
    /// and `tel:` URLs are left alone.
    fn resolve_relative_url(&self, url: &str) -> String {
        if url.is_empty()
            || url.starts_with('#')
            || url.starts_with("//")
            || url.contains("://")
            || url.starts_with("mailto:")
            || url.starts_with("tel:")
        {
            return url.to_string();
        }
        if url.starts_with('/') {
            return match &self.website_base_url {
                Some(host) => format!("{host}{url}"),
                None => url.to_string(),
            };
        }
        let Some(base) = &self.document_base_url else {
            return url.to_string();
        };
        let stripped = url.strip_prefix("./").unwrap_or(url);
        format!("{base}{stripped}")
    }

    /// The page to link to for the file of another document. A broken link stays as it is
    /// written: the link checker reports it.
    fn resolve_link_url(&self, url: &str) -> String {
        if !is_document_link(url) {
            return url.to_string();
        }
        match self.context.resolved.links.get(self.directory(), url) {
            Some(target) => target.clone().unwrap_or_else(|| url.to_string()),
            None => {
                self.not_gathered("link", url);
                url.to_string()
            }
        }
    }

    /// Whether an image of the document's has smaller versions.
    fn has_preview(&self, url: &str) -> bool {
        if !previews::is_local_image(url) {
            return false;
        }
        match self.context.resolved.previews.get(self.directory(), url) {
            Some(has_preview) => *has_preview,
            None => {
                self.not_gathered("image", url);
                false
            }
        }
    }

    /// Reports something that [`crate::resolved::Needs`] missed, which is a bug in it.
    fn not_gathered(&self, what: &str, url: &str) -> paxhtml::Element<'a> {
        self.error(format!(
            "the {what} {url} was not looked up before rendering"
        ))
    }

    /// The directory the document is in, which its relative URLs start from.
    fn directory(&self) -> &Path {
        self.source_path.parent().unwrap_or(Path::new(""))
    }

    fn warn(&self, message: impl Into<String>) {
        self.context.diagnostics.warn(&self.source_path, message);
    }

    /// Reports an error, and leaves nothing in place of what caused it.
    fn error(&self, message: impl Into<String>) -> paxhtml::Element<'a> {
        self.context.diagnostics.error(&self.source_path, message);
        paxhtml::Element::Empty
    }

    /// Highlights code.
    fn highlight(
        &self,
        language: Option<&str>,
        code: &str,
        kind: CodeKind,
    ) -> paxhtml::Element<'a> {
        let what = match kind {
            CodeKind::Block => "code block",
            CodeKind::Inline => "inline code",
        };
        let Some(grammar) = highlighter().grammar(language) else {
            if kind == CodeKind::Block
                && let Some(language) = language
                && language != "text"
            {
                self.warn(format!(
                    "unsupported language '{language}', rendering as plain text"
                ));
            }
            return paxhtml::Element::text(self.context.bump, code);
        };
        let highlighted = match self.context.resolved.highlighted(grammar, code) {
            Some(highlighted) => highlighted,
            None => &highlighter().highlight(grammar, code),
        };
        match highlighted {
            Ok(html) => paxhtml::Element::raw(self.context.bump, html),
            Err(e) => self.error(format!("failed to highlight {what}: {e}")),
        }
    }

    /// A row's cells as `cell` elements, padded with empty ones to `columns`.
    fn convert_cells(&mut self, row: &Node, cell: &str, columns: usize) -> paxhtml::Element<'a> {
        let b = Builder::new(self.context.bump);
        let mut cells: Vec<_> = row
            .children()
            .iter()
            .map(|c| {
                let children = self.convert_many(c.children(), Some(c));
                b.tag(cell, [], false)(children)
            })
            .collect();
        while cells.len() < columns {
            cells.push(b.tag(cell, [], false)(paxhtml::Element::Empty));
        }
        b.fragment(cells)
    }

    /// Raw HTML is passed through.
    fn convert_html(&self, html: &str) -> paxhtml::Element<'a> {
        match paxhtml::parse_html(self.context.bump, html) {
            Ok(element) => match component_inside(&element) {
                Some(name) => self.error(format!("<{name}> can't be inside other HTML")),
                None => element,
            },
            Err(e) => self.error(format!("failed to parse HTML {html:?}: {e}")),
        }
    }

    fn convert_component(&mut self, component: &Component, node: &Node) -> paxhtml::Element<'a> {
        let bump = self.context.bump;
        match component {
            Component::MusicLibrary => match &self.context.resolved.music_library {
                Some(Some(library)) => components::music_library(bump, library),
                Some(None) => paxhtml::Element::Empty,
                None => self.not_gathered("music library", ""),
            },
            Component::PrTimeline => components::pr_timeline(bump, &self.pr_entries),
            Component::PrMeta(meta) => components::pr_meta(bump, meta, None),
            Component::PullRequest { id, children, meta } => {
                let mention = self.convert_many(children, Some(node));
                let meta = components::pr_meta(bump, meta, Some(id));
                components::pr_mention(bump, id, mention, meta)
            }
            Component::MonthDayDate { date, no_year } => {
                components::month_day_date(bump, *date, *no_year)
            }
            Component::MonthDayDateRange {
                start,
                end,
                no_year,
            } => components::month_day_date_range(bump, *start, *end, *no_year),
            Component::BlueskyPost { url } => {
                let embed = self.context.resolved.embeds.get(self.directory(), url);
                match embed.map(Arc::as_ref) {
                    Some(Embed::Archived(post)) => components::bluesky_post(bump, post),
                    Some(Embed::Missing) => {
                        self.warn(format!("the Bluesky post {url} has not been fetched yet"));
                        components::bluesky_placeholder(bump, url)
                    }
                    Some(Embed::Invalid(error)) => {
                        self.error(format!("the Bluesky post {url}: {error}"))
                    }
                    None => self.not_gathered("Bluesky post", url),
                }
            }
            Component::CityPoster { image, children } => {
                let small_url = match self.has_preview(image) {
                    true => previews::small_preview_url(image),
                    false => image.to_string(),
                };
                let caption = self.convert_many(children, Some(node));
                components::city_poster(
                    bump,
                    &self.resolve_relative_url(image),
                    &self.resolve_relative_url(&small_url),
                    caption,
                )
            }
            Component::Unknown { name, .. } => {
                self.warn(format!("unknown custom element <{name}>"));
                paxhtml::Element::Empty
            }
            Component::Invalid { reason, .. } => self.error(reason),
        }
    }

    /// Renders the note itself beside its marker. It opens via `:target` without script,
    /// and floats into the margin where there's room.
    fn convert_footnote_reference(&mut self, identifier: &str) -> paxhtml::Element<'a> {
        // A contents entry shows only the heading's own text.
        if self.strip_links {
            return paxhtml::Element::Empty;
        }
        let footnotes = Rc::clone(&self.footnotes);
        let Some(definition) = footnotes.get(identifier) else {
            return self.broken_footnote(identifier, "definition not found");
        };
        if self.open_footnotes.iter().any(|open| open == identifier) {
            return self.broken_footnote(identifier, "the note refers to itself");
        }

        // Numbered in order of first reference.
        let number = *self
            .footnote_counter
            .entry(identifier.to_string())
            .or_insert_with(|| {
                let number = self.next_footnote_number;
                self.next_footnote_number += 1;
                number
            });

        let mut converter = MarkdownConverter {
            context: self.context,
            footnotes: Rc::clone(&footnotes),
            open_footnotes: self
                .open_footnotes
                .iter()
                .cloned()
                .chain([identifier.to_string()])
                .collect(),
            without_blocking_elements: true,
            strip_links: self.strip_links,
            footnote_counter: HashMap::new(),
            next_footnote_number: 1,
            source_path: self.source_path.clone(),
            document_base_url: self.document_base_url.clone(),
            website_base_url: self.website_base_url.clone(),
            pr_entries: vec![],
        };
        let note = converter.convert_many(definition, None);

        html! { in self.context.bump;
            <Footnote identifier={identifier} number={number}>{note}</Footnote>
        }
    }

    fn convert_many(&mut self, nodes: &[Node], parent_node: Option<&Node>) -> paxhtml::Element<'a> {
        let elements: Vec<_> = nodes
            .iter()
            .map(|node| self.convert(node, parent_node))
            .collect();
        Builder::new(self.context.bump).fragment(elements)
    }

    /// Gathers the definitions under `root` before it is rendered, since a note is rendered
    /// where it's referred to, and checks the references.
    fn gather_footnotes(&mut self, root: &Node) {
        fn walk(node: &Node, footnotes: &mut HashMap<String, Vec<Node>>) {
            if let Node::FootnoteDefinition(f) = node {
                footnotes.insert(f.identifier.clone(), f.children.clone());
            }
            for child in node.children() {
                walk(child, footnotes);
            }
        }
        let mut footnotes = HashMap::new();
        walk(root, &mut footnotes);
        self.footnotes = Rc::new(footnotes);
        self.validate_footnote_references(root);
    }

    /// Report `[^ident]` patterns left in the text. The Markdown parser keeps a reference as
    /// plain text, rather than a `Node::FootnoteReference`, if it finds no definition. A
    /// document is parsed in two parts, so a definition in the other part isn't found either.
    fn validate_footnote_references(&self, node: &Node) {
        if let Node::Text(t) = node {
            for ident in scan_footnote_refs(&t.value) {
                let defined = self.footnotes.contains_key(&ident.to_lowercase());
                self.broken_footnote(
                    ident,
                    match defined {
                        true => "the definition is on the other side of <!-- more -->",
                        false => "definition not found",
                    },
                );
            }
        }
        for child in node.children() {
            self.validate_footnote_references(child);
        }
    }

    fn broken_footnote(&self, identifier: &str, why: &str) -> paxhtml::Element<'a> {
        self.error(format!(
            "broken footnote reference '[^{identifier}]': {why}"
        ))
    }
}

/// The indices and depths of the headings among `nodes`.
fn top_level_headings(nodes: &[Node]) -> Vec<(usize, u8)> {
    let depth = |node: &Node| match node {
        Node::Heading(heading) => Some(heading.depth),
        _ => None,
    };
    let headings = nodes.iter().enumerate();
    headings
        .filter_map(|(index, node)| Some((index, depth(node)?)))
        .collect()
}

/// The name of a component's tag in some HTML, which nothing has read.
fn component_inside<'e>(element: &'e paxhtml::Element) -> Option<&'e str> {
    let (name, children) = match element {
        paxhtml::Element::Tag { name, children, .. } => (Some(name.as_str()), children),
        paxhtml::Element::Fragment { children } => (None, children),
        _ => return None,
    };
    name.filter(|name| name.starts_with(|c: char| c.is_ascii_uppercase()))
        .or_else(|| children.iter().find_map(component_inside))
}

/// A heading's anchor: its slugified text. Also what the link checker validates
/// against (see [`collect_heading_anchors`]).
pub fn heading_id(heading: &Node) -> String {
    crate::util::slugify(inner_text(heading, None).trim())
}

/// Whether a link's URL is the path of another document's file, rather than of a page.
pub fn is_document_link(url: &str) -> bool {
    (url.ends_with(".md") || url.contains(".md#")) && !url.contains("://")
}

/// Scan a string for `[^ident]` footnote-reference patterns. Identifiers are
/// non-empty and may not contain whitespace; everything else (including `Code`
/// / `InlineCode` values) lives in non-`Text` nodes and is naturally skipped.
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

fn contains_link(nodes: &[Node]) -> bool {
    nodes
        .iter()
        .any(|node| matches!(node, Node::Link(_)) || contains_link(node.children()))
}

/// Collects the [`heading_id`] of every heading: the anchor set for in-document links.
pub fn collect_heading_anchors(node: &Node) -> HashSet<String> {
    fn walk(node: &Node, anchors: &mut HashSet<String>) {
        if matches!(node, Node::Heading(_)) {
            anchors.insert(heading_id(node));
        }
        for child in node.children() {
            walk(child, anchors);
        }
    }
    let mut anchors = HashSet::new();
    walk(node, &mut anchors);
    anchors
}

/// The URL of every link, as it is written.
pub fn collect_links(node: &Node) -> Vec<String> {
    fn walk(node: &Node, links: &mut Vec<String>) {
        if let Node::Link(link) = node {
            links.push(link.url.clone());
        }
        for child in node.children() {
            walk(child, links);
        }
    }
    let mut links = Vec::new();
    walk(node, &mut links);
    links
}

// `inner_text` is the canonical markdown→plaintext walker; it lives in
// paxsite-content so the CLI can derive standard.site `textContent` identically.
pub use paxsite_content::inner_text;

/// Plain-text rendering of a markdown AST (block nodes separated by newlines,
/// headings by a blank line before), trimmed, for use in meta descriptions. Don't use `Node::to_string()`: it
/// concatenates children with no separators, running blocks together.
pub fn plain_text(node: &Node) -> String {
    inner_text(node, None).trim().to_string()
}

#[derive(Debug, PartialEq, Clone)]
pub struct HeadingHierarchy<'a> {
    pub heading: paxhtml::Element<'a>,
    pub heading_text: String,
    pub children: Vec<HeadingHierarchy<'a>>,
}
impl<'a> HeadingHierarchy<'a> {
    pub fn new(
        heading: paxhtml::Element<'a>,
        heading_text: impl Into<String>,
        children: impl IntoIterator<Item = HeadingHierarchy<'a>>,
    ) -> Self {
        Self {
            heading,
            heading_text: heading_text.into(),
            children: children.into_iter().collect(),
        }
    }
    pub fn from_node(
        context: ViewContext<'a>,
        node: &Node,
        source_path: &Path,
    ) -> Vec<HeadingHierarchy<'a>> {
        let mut headings = Vec::new();
        collect_headings(context, node, &mut headings, source_path);

        let mut result = Vec::new();
        let mut stack: Vec<(u8, HeadingHierarchy<'a>)> = Vec::new();

        for (depth, heading, heading_text) in headings {
            while let Some((prev_depth, _)) = stack.last() {
                if *prev_depth >= depth {
                    let (_prev_depth, finished_heading) = stack.pop().unwrap();
                    if let Some((_, parent_heading)) = stack.last_mut() {
                        parent_heading.children.push(finished_heading);
                    } else {
                        // If there's no parent, this is a root-level heading
                        result.push(finished_heading);
                    }
                } else {
                    break;
                }
            }
            stack.push((depth, HeadingHierarchy::new(heading, heading_text, [])));
        }

        // Clear any remaining headings in the stack
        while let Some((_, finished_heading)) = stack.pop() {
            if let Some((_, parent_heading)) = stack.last_mut() {
                parent_heading.children.push(finished_heading);
            } else {
                result.push(finished_heading);
            }
        }

        fn collect_headings<'a>(
            context: ViewContext<'a>,
            node: &Node,
            headings: &mut Vec<(u8, paxhtml::Element<'a>, String)>,
            source_path: &Path,
        ) {
            for child in node.children() {
                if let Node::Heading(heading) = child {
                    headings.push((
                        heading.depth,
                        MarkdownConverter::new(context, source_path)
                            .without_blocking_elements()
                            .strip_links()
                            .convert(child, Some(child)),
                        inner_text(child, None).trim().to_string(),
                    ));
                }
                collect_headings(context, child, headings, source_path); // Recurse into all children
            }
        }

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        resolved::{Reference, Resolved},
        views::{
            data::{Body, DocumentPage, Summary},
            testing::{self, document_page, render, render_with},
        },
    };
    use paxsite_content::parse_markdown;

    /// The HTML of a document that refers to nothing, which has no errors.
    fn convert(markdown: &str) -> String {
        let (errors, html) = convert_with_errors(markdown);
        assert_eq!(errors, [""; 0]);
        html
    }

    /// The errors from converting `markdown`, and the HTML it still gives.
    fn convert_with_errors(markdown: &str) -> (Vec<String>, String) {
        let root = parse_markdown(markdown);
        let (html, errors) = render(|context| {
            MarkdownConverter::new(context, "content/test.md")
                .with_pr_entries(components::collect_pr_entries(&root))
                .convert_blocks(&root)
        });
        let errors = errors
            .iter()
            .map(|error| {
                error
                    .strip_prefix("error: content/test.md: ")
                    .unwrap()
                    .to_string()
            })
            .collect();
        (errors, html)
    }

    #[test]
    fn bluesky_embed_uses_the_source_directorys_archive() {
        let url = "https://bsky.app/profile/example.test/post/123";
        let mut resolved = Resolved::default();
        for (directory, text, filename) in [
            ("content/one", "First archive", "first.jpg"),
            ("content/two", "Second archive", "second.webp"),
        ] {
            let post = serde_json::from_value(serde_json::json!({
                "url": url, "author_display_name": "Example", "author_handle": "example.test",
                "author_avatar_filename": filename, "text": text, "facets": [],
                "created_at": "2026-01-01T00:00:00Z", "fetched_at": "2026-01-02T00:00:00Z",
                "like_count": 0, "reply_count": 0, "repost_count": 0, "quote_count": 0,
                "images": []
            }))
            .unwrap();
            let reference = Reference {
                directory: directory.into(),
                url: url.into(),
            };
            resolved
                .embeds
                .insert(reference, Arc::new(Embed::Archived(post)));
        }
        let ast = parse_markdown(&format!("<BlueskyPost post=\"{url}\" />"));
        let (html, errors) = render_with(&resolved, |context| {
            MarkdownConverter::new(context, "content/two/index.md").convert_blocks(&ast)
        });
        assert_eq!(errors, [""; 0]);
        assert!(html.contains("Second archive"));
        assert!(html.contains("src=\"second.webp\""));
        assert!(!html.contains("First archive"));
        assert!(!html.contains("first.jpg"));
    }

    #[test]
    fn links_and_images_are_what_they_resolved_to() {
        let reference = |url: &str| Reference {
            directory: "content".into(),
            url: url.into(),
        };
        let mut resolved = Resolved::default();
        for (url, target) in [
            ("a.md#part", Some("/notes/a/#part".to_string())),
            ("gone.md", None),
        ] {
            resolved.links.insert(reference(url), target);
        }
        for (url, has_preview) in [("wide.png", true), ("./small.png", false)] {
            resolved.previews.insert(reference(url), has_preview);
        }
        let ast = parse_markdown(
            "[a](a.md#part) [b](gone.md)\n\n![](wide.png) ![](./small.png)\n\n[c](unknown.md)",
        );
        let (html, errors) = render_with(&resolved, |context| {
            MarkdownConverter::new(context, "content/test.md").convert_blocks(&ast)
        });
        for expected in [
            r##"href="/notes/a/#part""##,
            r#"href="gone.md""#,
            r#"<a href="wide.png"><img src="wide_preview.png""#,
            r#"<a href="./small.png"><img src="./small.png""#,
        ] {
            assert!(html.contains(expected), "no {expected} in {html}");
        }
        assert_eq!(
            errors,
            ["error: content/test.md: the link unknown.md was not looked up before rendering"]
        );
    }

    #[test]
    fn content_errors_are_reported_and_the_rest_still_renders() {
        for (markdown, expected) in [
            ("Broken[^x].", "broken footnote reference '[^x]'"),
            (
                "See <MonthDayDate noyear /> here.",
                "<MonthDayDate> requires a 'date' attribute",
            ),
            (
                "See <MonthDayDate date=\"2025-13-01\" /> here.",
                "invalid date '2025-13-01'",
            ),
            (
                "See <MonthDayDateRange end=\"2025-01-01\" /> here.",
                "<MonthDayDateRange> requires a 'start' attribute",
            ),
            (
                "See <MonthDayDateRange start=\"2025-01-01\" /> here.",
                "<MonthDayDateRange> requires an 'end' attribute",
            ),
            (
                "<BlueskyPost />",
                "<BlueskyPost> requires a 'post' attribute",
            ),
            (
                "<BlueskyPost post=\"https://bsky.app/profile/a.test/post/1\" />",
                "the Bluesky post https://bsky.app/profile/a.test/post/1 was not looked up",
            ),
            (
                "See <PrMeta add=1 /> here.",
                "<PrMeta> requires either 'date' or 'start' and 'end' attributes",
            ),
            (
                "See <PrMeta date=\"today\" add=1 /> here.",
                "invalid date 'today'",
            ),
            (
                "[PR](https://github.com/a/b/pull/1) <PrMeta start=\"2025-01-01\" />",
                "<PrMeta> requires either 'date' or 'start' and 'end' attributes",
            ),
            (
                "[PR](https://github.com/a/b/pull/1) <PrMeta start=\"2025-11-12\" end=\"2025-11-11\" />\n\n<PrTimeline />",
                "<PrMeta> ends on 2025-11-11, before it starts on 2025-11-12",
            ),
            (
                "<CityPoster>\n\nText.\n\n</CityPoster>",
                "<CityPoster> requires an 'image' attribute",
            ),
            ("<div class=", "failed to parse HTML"),
            (
                "<div><MusicLibrary /></div>",
                "<MusicLibrary> can't be inside other HTML",
            ),
        ] {
            let (errors, html) = convert_with_errors(&format!("Before.\n\n{markdown}\n\nAfter."));
            assert_eq!(errors.len(), 1, "{markdown}: {errors:?}");
            assert!(errors[0].contains(expected), "{markdown}: {errors:?}");
            assert!(
                html.contains("Before.") && html.contains("After."),
                "{html}"
            );
        }
    }

    #[test]
    fn footnotes_that_contain_themselves_are_errors() {
        for markdown in [
            "One[^a].\n\n[^a]: See[^a].",
            "One[^a].\n\n[^a]: See[^b].\n\n[^b]: See[^a].",
        ] {
            let (errors, html) = convert_with_errors(markdown);
            assert_eq!(
                errors,
                ["broken footnote reference '[^a]': the note refers to itself"]
            );
            assert!(html.contains("See"), "{html}");
        }
        // The same note twice, side by side or one inside another, is fine.
        let (errors, _) =
            convert_with_errors("One[^a][^b][^a].\n\n[^a]: Note.\n\n[^b]: See[^a] and[^a].");
        assert_eq!(errors, [""; 0]);
    }

    #[test]
    fn a_footnote_split_by_the_separator_is_an_error() {
        let body = Body::parse("Intro[^N].", Some("Body.\n\n[^n]: The note."));
        let (_, errors) =
            render(|context| MarkdownConverter::new(context, "test").convert_blocks(&body.root));
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("other side of <!-- more -->"));
    }

    #[test]
    fn a_heading_with_a_footnote_has_a_contents_entry_without_it() {
        let ast = parse_markdown("# One[^a]\n\nText.\n\n[^a]: Note.");
        let (html, errors) = render(|context| {
            let headings = HeadingHierarchy::from_node(context, &ast, Path::new("test"));
            assert_eq!(headings[0].heading_text, "One");
            headings[0].heading.clone()
        });
        assert_eq!(html.trim(), "One");
        assert_eq!(errors, [""; 0]);
    }

    #[test]
    fn a_link_within_the_page_says_so() {
        let html = convert("See [below](#below) and [the blog](/blog/).\n");
        assert!(
            html.contains(r##"<a href="#below" class="link-here">below</a>"##),
            "{html}"
        );
        assert!(
            html.contains(r#"<a href="/blog/" class="link-post">the blog</a>"#),
            "{html}"
        );
    }

    #[test]
    fn a_short_table_row_is_padded_to_the_header() {
        let html = convert("| a | b | c |\n| - | - | - |\n| 1 |\n");
        let html: String = html.split_whitespace().collect();
        assert!(
            html.contains("<tr><td>1</td><td></td><td></td></tr>"),
            "{html}"
        );
    }

    #[test]
    fn heading_hierarchy_nests_by_level() {
        fn outline(headings: &[HeadingHierarchy]) -> String {
            headings
                .iter()
                .map(|h| format!("{}({})", h.heading_text, outline(&h.children)))
                .collect()
        }
        let ast = parse_markdown("# a\n## b\n### c\n## d\n# e");
        render(|context| {
            let headings = HeadingHierarchy::from_node(context, &ast, Path::new("test"));
            assert_eq!(outline(&headings), "a(b(c())d())e()");
            paxhtml::Element::Empty
        });
    }

    #[test]
    fn test_footnote_numbering() {
        let input = r#"
Here is some text with a footnote[^note1] and another[^note2].

[^note1]: This is the first footnote.
[^note2]: This is the second footnote.
"#;

        let html = convert(input);

        // Notes sit beside their markers, numbered in order of reference.
        assert!(html.contains(
            r##"<span class="fn"><a class="fn-mark" href="#fn-note1" role="doc-noteref" aria-label="Note 1">1</a><span class="fn-note" id="fn-note1" role="doc-footnote"><span class="fn-num" aria-hidden="true">1</span>This is the first footnote.</span></span>"##
        ));
        assert!(
            html.contains(r##"href="#fn-note2" role="doc-noteref" aria-label="Note 2">2</a>"##)
        );
        // No notes at the foot.
        assert_eq!(html.matches("This is the first footnote.").count(), 1);
    }

    #[test]
    fn test_blocks() {
        let input = r#"
# A heading with [a link](/notes/foo)

Some prose with `code`.

<PrTimeline />

```rust
fn main() {}
```
"#;

        let html = convert(input);

        // One section, with no prose runs inside: the caller's element is the prose.
        assert_eq!(html.matches("<section>").count(), 1);
        assert!(!html.contains(r#"class="prose""#));
        assert!(html.contains(
            r##"<h2 id="a-heading-with-a-link"><a class="heading-anchor" href="#a-heading-with-a-link"># </a>A heading with <a href="/notes/foo" class="link-note">a link</a></h2>"##
        ));
        assert!(html.contains(r#"<pre><span class="code-language">rust</span><code>"#));
    }

    #[test]
    fn note_body_automatically_appends_child_excerpts_after_all_prose() {
        let child = Summary {
            excerpt: Some("A < B & C.".into()),
            ..testing::note(&["Projects", "blackbird"])
        };
        let mut index = document_page(
            testing::note(&["Projects", "index"]),
            "Intro.",
            Some("# Final heading\n\nThe final parent paragraph."),
        );
        index.children = vec![Arc::new(child.clone())];
        let body = |page: &DocumentPage| {
            let (html, errors) = render(|context| {
                crate::views::document::Body::new(context, page).into_prose(context.bump)
            });
            assert_eq!(errors, [""; 0]);
            html
        };

        let html = body(&index);
        assert!(html.contains("class=\"document-body prose\""));
        assert_eq!(html.matches("class=\"notes-index-entry\"").count(), 1);
        assert!(!html.contains("class=\"metadata"));
        assert!(html.contains("href=\"/notes/projects/blackbird/\""));
        assert!(html.contains("<p>A &lt; B &amp; C.</p>"));
        let index_start = html.find("<nav class=\"notes-index embed\"").unwrap();
        assert!(html.find("The final parent paragraph.").unwrap() < index_start);
        assert!(html[..index_start].trim_end().ends_with("</section>"));
        assert_eq!(html.matches("class=\"notes-index embed\"").count(), 1);

        let html = body(&document_page(child, "Not a folder.", Some("Body.")));
        assert!(!html.contains("notes-index"));
        assert!(html.contains("Body."));
    }

    #[test]
    fn sections_nest_as_the_headings_do() {
        let input = r#"
Intro.

# A

Under A.

### Deeper than the next level

Under it.

# B

## B1

Under B1.
"#;

        let html = convert(input);

        // The outline, as the order the sections and headings open in.
        let markers = [
            ("<section>", "["),
            ("</section>", "]"),
            ("<h2", "h2 "),
            ("<h3", "h3 "),
            ("<h4", "h4 "),
        ];
        let mut outline = String::new();
        let mut rest = html.as_str();
        while let Some((at, marker)) = markers
            .iter()
            .filter_map(|(tag, marker)| rest.find(tag).map(|at| (at, (tag, marker))))
            .min_by_key(|(at, _)| *at)
        {
            outline.push_str(marker.1);
            rest = &rest[at + marker.0.len()..];
        }
        // The skipped level nests without a section of its own.
        assert_eq!(outline, "[h2 [h4 ]][h2 [h3 ]]");
    }
}
