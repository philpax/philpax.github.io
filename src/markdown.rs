use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use paxhtml::{builder::Builder, html};

use crate::{
    content::{Content, Document},
    syntax::CodeKind,
    views::{
        ViewContext,
        components::{
            self, CodeBlock, CodeBlockProps, Footnote, FootnoteProps, Heading, HeadingProps,
            InlineCode, InlineCodeProps, PrEntry, destination_class, pr_id_from_url,
            tl_id_from_url,
        },
    },
};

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
                let language = c.lang.as_deref().map(str::trim).filter(|l| !l.is_empty());
                let highlighted = self.highlight(language, &c.value, CodeKind::Block);
                html! { in bump;
                    <CodeBlock language={self.context.syntax.language_name(language)}>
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
                let (language, code) = self.context.syntax.parse_inline_code(&c.value);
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
                    let is_local = !i.url.starts_with("http://")
                        && !i.url.starts_with("https://")
                        && !i.url.starts_with("//");
                    let src_url = if is_local {
                        self.context
                            .image_store
                            .resolve_preview_url(self.directory(), &i.url)
                    } else {
                        i.url.clone()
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
                    Some("link-here")
                } else {
                    destination_class(&url)
                };
                let attrs = [
                    class.map(|class| b.attr(("class", class))),
                    l.title
                        .as_ref()
                        .map(|title| b.attr(("title", title.as_str()))),
                ];
                b.a(std::iter::once(b.attr(("href", url.as_str())))
                    .chain(attrs.into_iter().flatten()))(children)
            }
            Node::Html(h) => self.convert_html(&h.value),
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

    /// Resolves a `.md` URL to its output route. Links are validated up front (see
    /// [`validate_document_links`]), so on failure this falls back to the raw URL.
    fn resolve_link_url(&self, url: &str) -> String {
        let is_md_link = url.ends_with(".md") || url.contains(".md#");
        let is_absolute_url = url.contains("://");
        if !is_md_link || is_absolute_url {
            return url.to_string();
        }
        self.context
            .content
            .resolve_markdown_link(&self.source_path, url)
            .unwrap_or_else(|| url.to_string())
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

    /// `element`, or nothing if it could not be made.
    fn or_error(&self, element: Result<paxhtml::Element<'a>, String>) -> paxhtml::Element<'a> {
        element.unwrap_or_else(|message| self.error(message))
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
        let highlighted =
            match self
                .context
                .syntax
                .highlight_code(self.context.bump, language, code)
            {
                Ok(highlighted) => highlighted,
                Err(e) => return self.error(format!("failed to highlight {what}: {e}")),
            };
        if let Some(language) = highlighted.unsupported
            && kind == CodeKind::Block
        {
            self.warn(format!(
                "unsupported language '{language}', rendering as plain text"
            ));
        }
        highlighted.element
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

    /// Raw HTML: comments are dropped, components rendered, anything else passed through.
    fn convert_html(&mut self, value: &str) -> paxhtml::Element<'a> {
        let bump = self.context.bump;

        // HACK: Strip comments from Markdown HTML. This won't work if the comment is closed
        // in the middle of the string and actual content follows, but it's good enough for now.
        if value.starts_with("<!--") && value.ends_with("-->") {
            return paxhtml::Element::Empty;
        }

        // Guard stray closing tags for custom elements (e.g. </CityPoster>)
        // These are handled by try_convert_paired_element in convert_many
        if value.trim().starts_with("</")
            && value
                .trim()
                .chars()
                .nth(2)
                .is_some_and(|c| c.is_ascii_uppercase())
        {
            return paxhtml::Element::Empty;
        }

        let element = match paxhtml::parse_html(bump, value) {
            Ok(element) => element,
            Err(e) => return self.error(format!("failed to parse HTML {:?}: {e}", value.trim())),
        };
        let attr = |name: &str| {
            element
                .attr(name)
                .and_then(|a| a.value_as_str())
                .map(str::to_string)
                .ok_or_else(|| {
                    let tag = element.tag().unwrap_or_default();
                    format!("<{tag}> requires a '{name}' attribute")
                })
        };
        let no_year = element.attr("noyear").is_some();
        match element.tag() {
            Some("MusicLibrary") => components::music_library(self.context),
            Some("MonthDayDate") => self.or_error(
                attr("date").and_then(|date| components::month_day_date(bump, &date, no_year)),
            ),
            Some("MonthDayDateRange") => self.or_error(attr("start").and_then(|start| {
                components::month_day_date_range(bump, &start, &attr("end")?, no_year)
            })),
            Some("BlueskyPost") => self.or_error(attr("post").and_then(|url| {
                self.context
                    .content
                    .bluesky_posts
                    .get(&(url.clone(), self.directory().to_path_buf()))
                    .map(|post| components::bluesky_post(bump, post))
                    .ok_or_else(|| format!("no archive of the Bluesky post {url}"))
            })),
            Some("PrMeta") => self.or_error(render_pr_meta(bump, &element, None)),
            Some("PrTimeline") => components::pr_timeline(bump, &self.pr_entries),
            _ => element,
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
        let bump = self.context.bump;
        let b = paxhtml::builder::Builder::new(bump);

        let mut elements = Vec::new();
        let mut i = 0;
        while i < nodes.len() {
            if let Some((element, end_idx)) = self.try_convert_pr_mention(nodes, i, parent_node) {
                elements.push(element);
                i = end_idx + 1;
            } else if let Some((element, end_idx)) =
                self.try_convert_paired_element(nodes, i, parent_node)
            {
                elements.push(self.handle_paired_element(element));
                i = end_idx + 1;
            } else {
                elements.push(self.convert(&nodes[i], parent_node));
                i += 1;
            }
        }

        b.fragment(elements)
    }

    /// Wraps a `[title](github-pr-url) <PrMeta ... />` pair in a `.pr-mention` with a
    /// stable id, so the timeline row and the mention can link to each other.
    fn try_convert_pr_mention(
        &mut self,
        nodes: &[Node],
        i: usize,
        parent_node: Option<&Node>,
    ) -> Option<(paxhtml::Element<'a>, usize)> {
        let Node::Link(link) = &nodes[i] else {
            return None;
        };
        let pr_id = pr_id_from_url(&link.url)?;

        let mut j = i + 1;
        let prmeta_idx = loop {
            if j >= nodes.len() {
                return None;
            }
            match &nodes[j] {
                Node::Text(t) if t.value.chars().all(char::is_whitespace) => j += 1,
                Node::FootnoteReference(_) => j += 1,
                Node::Html(h) if h.value.trim_start().starts_with("<PrMeta") => break j,
                _ => return None,
            }
        };

        let bump = self.context.bump;
        let tl_id = tl_id_from_url(&link.url);
        let mut children = Vec::with_capacity(prmeta_idx - i + 1);
        for (idx, node) in nodes.iter().enumerate().take(prmeta_idx + 1).skip(i) {
            if idx == prmeta_idx
                && let Node::Html(h) = node
                && let Ok(element) = paxhtml::parse_html(bump, &h.value)
                && element.tag() == Some("PrMeta")
            {
                children.push(self.or_error(render_pr_meta(bump, &element, tl_id.clone())));
            } else {
                children.push(self.convert(node, parent_node));
            }
        }

        let span = paxhtml::html! { in bump;
            <span class="pr-mention" id={pr_id}>
                #{children}
            </span>
        };

        Some((span, prmeta_idx))
    }

    /// Try to parse a paired custom element starting at position `i` (see
    /// [`paired_element_bounds`]). The body between its tags is converted as one
    /// `.prose` block, and the element returned with that block as its child.
    fn try_convert_paired_element(
        &mut self,
        nodes: &[Node],
        i: usize,
        parent_node: Option<&Node>,
    ) -> Option<(paxhtml::Element<'a>, usize)> {
        let bump = self.context.bump;

        let (trimmed, tag_name, end_idx) = paired_element_bounds(nodes, i)?;
        let Some(end_idx) = end_idx else {
            self.warn(format!("unclosed <{tag_name}> tag"));
            return None;
        };

        let b = Builder::new(bump);
        let body = self.convert_many(&nodes[i + 1..end_idx], parent_node);
        let body = b.div([b.attr(("class", "prose"))])(body);

        // Build the complete element with children
        let element = paxhtml::parse_element_with_children(bump, trimmed, [body])
            .map_err(|e| format!("failed to parse HTML {trimmed:?}: {e}"));
        let element = self.or_error(element);

        Some((element, end_idx))
    }

    /// Dispatch a parsed paired custom element to the appropriate component handler.
    fn handle_paired_element(&self, element: paxhtml::Element<'a>) -> paxhtml::Element<'a> {
        let bump = self.context.bump;

        // Destructure to avoid borrow-after-move issues
        let paxhtml::Element::Tag {
            name,
            attributes,
            children,
            ..
        } = element
        else {
            return paxhtml::Element::Empty;
        };

        match name.as_str() {
            "CityPoster" => {
                let Some(image_attr) = attributes
                    .iter()
                    .find(|a| a.key.as_str() == "image")
                    .and_then(|a| a.value_as_str())
                else {
                    return self.error("<CityPoster> requires an 'image' attribute");
                };
                let small_url = self
                    .context
                    .image_store
                    .resolve_small_preview_url(self.directory(), image_attr);
                let body = paxhtml::Element::Fragment { children };
                components::city_poster(
                    bump,
                    &self.resolve_relative_url(image_attr),
                    &self.resolve_relative_url(&small_url),
                    body,
                )
            }
            _ => {
                self.warn(format!("unknown custom element <{name}>"));
                paxhtml::Element::Empty
            }
        }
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

/// If `nodes[i]` opens a paired custom element (`<CityPoster …>`): its opening tag,
/// its name, and the index of its closing tag (`None` if it's never closed).
///
/// Custom elements are identified by an opening `Node::Html` whose value starts with
/// `<` followed by an uppercase letter. Void ones, like `<MusicLibrary />`, aren't
/// paired.
fn paired_element_bounds(nodes: &[Node], i: usize) -> Option<(&str, String, Option<usize>)> {
    let Node::Html(open) = &nodes[i] else {
        return None;
    };
    let trimmed = open.value.trim();
    if !trimmed.starts_with('<')
        || trimmed
            .chars()
            .nth(1)
            .is_none_or(|c| !c.is_ascii_uppercase())
    {
        return None;
    }
    let (tag_name, _, void) = paxhtml::parse_opening_tag(trimmed).ok()?;
    if void {
        return None;
    }
    let closing_tag = format!("</{tag_name}>");
    let end = nodes
        .iter()
        .enumerate()
        .skip(i + 1)
        .find(|(_, node)| matches!(node, Node::Html(close) if close.value.trim() == closing_tag))
        .map(|(j, _)| j);
    Some((trimmed, tag_name.to_string(), end))
}

/// The indices and depths of the headings among `nodes`, skipping over the insides
/// of paired custom elements, which a section can't split.
fn top_level_headings(nodes: &[Node]) -> Vec<(usize, u8)> {
    let mut headings = vec![];
    let mut i = 0;
    while i < nodes.len() {
        if let Some((_, _, Some(end))) = paired_element_bounds(nodes, i) {
            i = end + 1;
            continue;
        }
        if let Node::Heading(h) = &nodes[i] {
            headings.push((i, h.depth));
        }
        i += 1;
    }
    headings
}

/// A heading's anchor: its slugified text. Also what the link checker validates
/// against (see [`collect_heading_anchors`]).
pub fn heading_id(heading: &Node) -> String {
    crate::util::slugify(inner_text(heading, None).trim())
}

/// A document's body as one tree: the description and the rest, rejoined after the
/// `<!-- more -->` split.
pub fn document_root(document: &Document) -> Node {
    let children = document
        .description
        .children()
        .iter()
        .chain(document.rest_of_content.iter().flat_map(Node::children))
        .cloned()
        .collect();
    Node::Root(paxsite_content::md::Root { children })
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

fn render_pr_meta<'bump>(
    bump: &'bump paxhtml::bumpalo::Bump,
    element: &paxhtml::Element<'bump>,
    tl_id: Option<String>,
) -> Result<paxhtml::Element<'bump>, String> {
    let attr_str = |key: &str| {
        element
            .attr(key)
            .and_then(|a| a.value_as_str())
            .map(|s| s.to_string())
    };
    let attr_u32 = |key: &str| {
        element
            .attr(key)
            .and_then(|a| a.value.as_ref())
            .and_then(|v| v.as_int())
            .unwrap_or(0) as u32
    };
    components::pr_meta(
        bump,
        components::PrMetaProps {
            date: attr_str("date"),
            start: attr_str("start"),
            end: attr_str("end"),
            add: attr_u32("add"),
            sub: attr_u32("sub"),
            closed: element.attr("closed").is_some(),
            tl_id,
        },
    )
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

/// Resolve a link's checkable `(route_url, fragment)` anchor target, or `None` if
/// there's nothing to validate (external, no fragment, or an untracked route).
/// Same resolution rules used when rendering hrefs, kept here so the content-phase
/// validator and the converter can't drift apart.
fn resolve_anchor_target(
    content: &Content,
    source_path: Option<&Path>,
    document_base_url: Option<&str>,
    raw_url: &str,
) -> Option<(String, String)> {
    let resolved: Option<String> = if let Some(frag) = raw_url.strip_prefix('#') {
        Some(frag)
            .filter(|f| !f.is_empty())
            .and_then(|f| document_base_url.map(|b| format!("{b}#{f}")))
    } else if raw_url.ends_with(".md") || raw_url.contains(".md#") {
        source_path.and_then(|p| content.resolve_markdown_link(p, raw_url))
    } else if raw_url.starts_with('/') && !raw_url.contains("://") {
        Some(raw_url.to_string())
    } else {
        None
    };
    resolved
        .as_deref()
        .and_then(|r| r.split_once('#'))
        .filter(|(_, f)| !f.is_empty())
        .map(|(r, f)| (r.to_string(), f.to_string()))
}

fn walk_links(node: &Node, f: &mut impl FnMut(&str)) {
    if let Node::Link(l) = node {
        f(&l.url);
    }
    for child in node.children() {
        walk_links(child, f);
    }
}

/// Validate every link in a document: `.md` links must resolve to a real output
/// route, and `#fragment`s must point at a known anchor on the target page.
/// Returns one message per broken link. This is the single source of link
/// validation — run as a content-phase pre-pass, so the converter can assume
/// links are valid by the time it renders them.
pub fn validate_document_links(content: &Content, doc: &Document) -> Vec<String> {
    let mut errors = Vec::new();
    let source_path = doc.source_path.as_path();
    // The doc's own route URL keys both same-page anchors and the registry.
    let document_base_url = content.route_url_for(source_path).map(str::to_string);
    let here = document_base_url
        .clone()
        .unwrap_or_else(|| source_path.display().to_string());

    let mut check = |raw_url: &str| {
        // `.md` links must resolve to a real route.
        let is_md = raw_url.ends_with(".md") || raw_url.contains(".md#");
        if is_md
            && !raw_url.contains("://")
            && content
                .resolve_markdown_link(source_path, raw_url)
                .is_none()
        {
            errors.push(format!("{here}: broken .md link '{raw_url}'"));
            return;
        }
        // Fragments must hit a known anchor on the target page.
        if let Some((route_url, fragment)) = resolve_anchor_target(
            content,
            Some(source_path),
            document_base_url.as_deref(),
            raw_url,
        ) && let Some(anchors) = content.anchors.get(&route_url)
            && !anchors.contains(&fragment)
        {
            errors.push(format!(
                "{here}: broken anchor '{raw_url}' → '{route_url}#{fragment}'"
            ));
        }
    };

    walk_links(&doc.description, &mut check);
    if let Some(rest) = &doc.rest_of_content {
        walk_links(rest, &mut check);
    }
    errors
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
    use crate::diagnostics::Diagnostics;
    use crate::{
        content::{Content, parse_markdown},
        syntax::SyntaxHighlighter,
        views::ViewContextBase,
    };
    use paxhtml::bumpalo::Bump;

    fn view_context_base<'a>(
        syntax: &'a SyntaxHighlighter,
        content: &'a Content,
        image_store: &'a crate::image_store::ImageStore,
    ) -> ViewContextBase<'a> {
        ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "test",
            syntax,
            content,
            image_store,
            generation_date: chrono::Utc::now(),
        }
    }

    #[test]
    fn bluesky_embed_uses_the_source_directorys_archive() {
        let url = "https://bsky.app/profile/example.test/post/123";
        let mut content = Content::empty();
        for (directory, text, filename) in [
            ("content/one", "First archive", "first.jpg"),
            ("content/two", "Second archive", "second.webp"),
        ] {
            content.bluesky_posts.insert(
                (url.into(), PathBuf::from(directory)),
                serde_json::from_value(serde_json::json!({
                    "url": url, "author_display_name": "Example", "author_handle": "example.test",
                    "author_avatar_filename": filename, "text": text, "facets": [],
                    "created_at": "2026-01-01T00:00:00Z", "fetched_at": "2026-01-02T00:00:00Z",
                    "like_count": 0, "reply_count": 0, "repost_count": 0, "quote_count": 0
                }))
                .unwrap(),
            );
        }
        let ast = parse_markdown(&format!("<BlueskyPost post=\"{url}\" />"));
        let syntax = SyntaxHighlighter::default();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let result = MarkdownConverter::new(context, "content/two/index.md").convert_blocks(&ast);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();
        assert!(html.contains("Second archive"));
        assert!(html.contains("src=\"second.webp\""));
        assert!(!html.contains("First archive"));
        assert!(!html.contains("first.jpg"));
    }

    /// The errors from converting `markdown`, and the HTML it still gives.
    fn convert_with_errors(markdown: &str) -> (Vec<String>, String) {
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let image_store = crate::image_store::ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let root = parse_markdown(markdown);
        let result = MarkdownConverter::new(context, "content/test.md")
            .with_pr_entries(components::collect_pr_entries(&bump, &root))
            .convert_blocks(&root);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();
        let errors = diagnostics
            .take()
            .into_iter()
            .filter(|diagnostic| diagnostic.is_error())
            .map(|diagnostic| {
                assert_eq!(
                    diagnostic.source.as_deref(),
                    Some(Path::new("content/test.md"))
                );
                diagnostic.message
            })
            .collect();
        (errors, html)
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
                "<MonthDayDateRange> requires a 'end' attribute",
            ),
            (
                "<BlueskyPost />",
                "<BlueskyPost> requires a 'post' attribute",
            ),
            (
                "<BlueskyPost post=\"https://bsky.app/profile/a.test/post/1\" />",
                "no archive of the Bluesky post https://bsky.app/profile/a.test/post/1",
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
        let mut document = Document::empty();
        document.description = parse_markdown("Intro[^N].");
        document.rest_of_content = Some(parse_markdown("Body.\n\n[^n]: The note."));
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let image_store = crate::image_store::ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        MarkdownConverter::new(context, "test").convert_blocks(&document_root(&document));
        let errors = diagnostics.take();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("other side of <!-- more -->"));
    }

    #[test]
    fn a_heading_with_a_footnote_has_a_contents_entry_without_it() {
        let ast = parse_markdown("# One[^a]\n\nText.\n\n[^a]: Note.");
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let image_store = crate::image_store::ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let headings = HeadingHierarchy::from_node(context, &ast, Path::new("test"));
        assert_eq!(headings[0].heading_text, "One");
        let html = paxhtml::Document::new(&bump, [headings[0].heading.clone()])
            .write_to_string()
            .unwrap();
        assert_eq!(html.trim(), "One");
        assert_eq!(diagnostics.take(), []);
    }

    #[test]
    fn a_link_within_the_page_says_so() {
        let ast = parse_markdown("See [below](#below) and [the blog](/blog/).\n");
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let result = MarkdownConverter::new(context, "test").convert_blocks(&ast);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();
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
        let ast = parse_markdown("| a | b | c |\n| - | - | - |\n| 1 |\n");
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let result = MarkdownConverter::new(context, "test").convert_blocks(&ast);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();
        let html: String = html.split_whitespace().collect();
        assert!(
            html.contains("<tr><td>1</td><td></td><td></td></tr>"),
            "{html}"
        );
    }

    #[test]
    fn test_heading_hierarchy() {
        use HeadingHierarchy as HH;

        let input = r#"
# test
## test123
### test456
## test789
# test2
"#
        .trim();

        let ast = parse_markdown(input);
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);

        fn hh<'bump>(
            bump: &'bump Bump,
            heading: &str,
            children: impl IntoIterator<Item = HH<'bump>>,
        ) -> HH<'bump> {
            HH::new(
                Builder::new(bump).text(heading),
                heading.to_string(),
                children,
            )
        }

        let result = HH::from_node(context, &ast, Path::new("test"));
        let expected = vec![
            hh(
                &bump,
                "test",
                [
                    hh(&bump, "test123", [hh(&bump, "test456", [])]),
                    hh(&bump, "test789", []),
                ],
            ),
            hh(&bump, "test2", []),
        ];
        assert_eq!(result, expected);
    }

    #[test]
    fn test_footnote_numbering() {
        let input = r#"
Here is some text with a footnote[^note1] and another[^note2].

[^note1]: This is the first footnote.
[^note2]: This is the second footnote.
"#;

        let ast = parse_markdown(input);
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let mut converter = MarkdownConverter::new(context, "test");

        let result = converter.convert(&ast, None);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();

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

        let ast = parse_markdown(input);
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let result = MarkdownConverter::new(context, "test").convert_blocks(&ast);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();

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
        use crate::content::{
            Document, DocumentFolderNode, DocumentLeafNode, DocumentNode, DocumentType,
        };

        let mut content = Content::empty();
        let mut index = paxsite_content::Document::empty();
        index.document_type = DocumentType::Note;
        index.id = vec!["projects".into()];
        index.display_path = vec!["Projects".into()];
        index.source_path = "content/notes/Projects/index.md".into();
        index.metadata.title = "Projects".into();
        index.metadata.datetime = Some(chrono::Utc::now());
        index.description_raw = "Intro.".into();
        index.rest_of_content_raw = Some("# Final heading\n\nThe final parent paragraph.".into());
        let mut child = paxsite_content::Document::empty();
        child.document_type = DocumentType::Note;
        child.id = vec!["projects".into(), "blackbird".into()];
        child.display_path = vec!["Projects".into(), "blackbird".into()];
        child.metadata.title = "blackbird".into();
        child.metadata.datetime = Some(chrono::Utc::now());
        child.description_raw = "A < B & C. Another sentence.".into();
        child.rest_of_content_raw = Some("Excluded body.".into());
        content.notes.documents.children.insert(
            "Projects".into(),
            DocumentNode::Folder(DocumentFolderNode {
                index: Some(DocumentLeafNode::Document(Box::new(Document::from_base(
                    index,
                )))),
                folder_name: "Projects".into(),
                children: std::collections::BTreeMap::from([(
                    "blackbird".into(),
                    DocumentNode::Leaf(DocumentLeafNode::Document(Box::new(Document::from_base(
                        child,
                    )))),
                )]),
            }),
        );
        let syntax = SyntaxHighlighter::default();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let index = content
            .document_by_id(DocumentType::Note, &vec!["projects".into()])
            .unwrap();
        let body = crate::views::document::Body::new(context, index).into_prose(&bump);
        let html = paxhtml::Document::new(&bump, [body])
            .write_to_string()
            .unwrap();
        assert!(html.contains("class=\"document-body prose\""));
        assert!(html.contains("class=\"notes-index embed\""));
        assert_eq!(html.matches("class=\"notes-index-entry\"").count(), 1);
        assert!(!html.contains("class=\"metadata"));
        assert!(html.contains("href=\"/notes/projects/blackbird/\""));
        assert!(html.contains("<p>A &lt; B &amp; C.</p>"));
        assert!(!html.contains("Another sentence"));
        assert!(!html.contains("Excluded body"));
        assert!(!html.contains("NotesIndex"));

        let index_start = html.find("<nav class=\"notes-index embed\"").unwrap();
        assert!(html.find("The final parent paragraph.").unwrap() < index_start);
        assert!(html[..index_start].trim_end().ends_with("</section>"));
        assert_eq!(html.matches("class=\"notes-index embed\"").count(), 1);

        let child = content
            .document_by_id(
                DocumentType::Note,
                &vec!["projects".into(), "blackbird".into()],
            )
            .unwrap();
        let body = crate::views::document::Body::new(context, child).into_prose(&bump);
        let html = paxhtml::Document::new(&bump, [body])
            .write_to_string()
            .unwrap();
        assert!(!html.contains("notes-index"));
        assert!(html.contains("Excluded body."));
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

        let ast = parse_markdown(input);
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let image_store = crate::image_store::ImageStore::new(&content);
        let context =
            view_context_base(&syntax, &content, &image_store).with_bump(&bump, &diagnostics);
        let result = MarkdownConverter::new(context, "test").convert_blocks(&ast);
        let html = paxhtml::Document::new(&bump, [result])
            .write_to_string()
            .unwrap();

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
