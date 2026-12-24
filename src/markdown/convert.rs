//! Markdown's own syntax as HTML. Its headings, footnotes and components are drawn with the
//! modules named after them.

use std::fmt::Display;

use paxhtml::{Element, builder::Builder, bumpalo::Bump, html};
use paxsite_content::md::{Image, Link, Node, plain_text};

use super::{
    Context, Mode, Origin, Url,
    components::{CodeBlock, CodeBlockProps, InlineCode, InlineCodeProps},
    footnotes::Footnotes,
    headings::Anchors,
};
use crate::{
    components::{Heading, HeadingProps, destination_class},
    previews,
    syntax::{CodeKind, highlighter},
};

/// Renders one document, or one line.
pub struct Converter<'a, 'd> {
    pub(super) bump: &'a Bump,
    pub(super) context: Context<'a>,
    pub(super) origin: Origin<'d>,
    pub(super) mode: Mode,
    /// All of the Markdown, for what depends on the rest of it.
    pub(super) root: &'d Node,
    pub(super) footnotes: Footnotes<'d>,
    anchors: Anchors<'d>,
}

impl<'a, 'd> Converter<'a, 'd> {
    pub fn new(
        bump: &'a Bump,
        context: Context<'a>,
        root: &'d Node,
        origin: Origin<'d>,
        mode: Mode,
    ) -> Self {
        let mut converter = Self {
            bump,
            context,
            origin,
            mode,
            root,
            footnotes: Footnotes::default(),
            anchors: Anchors::default(),
        };
        // Only a document has headings with anchors.
        if mode == Mode::Blocks {
            converter.anchors = Anchors::of(root);
        }
        // The contents have none, and the document itself reports the broken ones.
        if mode != Mode::Contents {
            converter.footnotes = Footnotes::of(root);
            converter.report_broken_footnotes();
        }
        converter
    }

    pub fn convert_root(&mut self) -> Element<'a> {
        let nodes = self.root.children();
        match self.mode {
            Mode::Blocks => {
                let sections = self.sections(nodes, false);
                Builder::new(self.bump).fragment(sections)
            }
            Mode::Inline | Mode::Contents => self.convert_many(nodes),
        }
    }

    pub fn convert(&mut self, node: &'d Node) -> Element<'a> {
        let bump = self.bump;
        let b = Builder::new(bump);
        let is_inline = self.mode != Mode::Blocks;

        match node {
            Node::Root(r) => self.convert_many(&r.children),

            Node::Heading(h) => {
                let children = self.convert_many(&h.children);
                if is_inline {
                    return children;
                }
                Heading(
                    bump,
                    HeadingProps {
                        level: h.depth + 1,
                        id: self.anchors.get(node).to_string(),
                        class: String::new(),
                        contains_link: node.descendants().any(|n| matches!(n, Node::Link(_))),
                        children: Some(children),
                    },
                )
            }
            Node::Text(t) => b.text(&t.value),
            Node::Paragraph(p) => {
                let children = self.convert_many(&p.children);
                match is_inline {
                    true => children,
                    false => b.p([])(children),
                }
            }
            Node::Strong(s) => b.strong([])(self.convert_many(&s.children)),
            Node::Emphasis(em) => b.em([])(self.convert_many(&em.children)),
            Node::Delete(d) => b.s([])(self.convert_many(&d.children)),
            Node::List(l) => {
                let children = self.convert_many(&l.children);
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
                let children = li.children.iter().map(|child| match child {
                    Node::Paragraph(p) if has_one_paragraph => self.convert_many(&p.children),
                    _ => self.convert(child),
                });
                let children: Vec<_> = children.collect();
                b.li([])(b.fragment(children))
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
                let children = self.convert_many(&bq.children);
                match is_inline {
                    true => b.q([])(children),
                    false => b.blockquote([])(children),
                }
            }
            Node::Break => b.br([]),
            Node::InlineCode(c) => {
                let (language, code) = highlighter().parse_inline_code(&c.value);
                let highlighted = self.highlight(language, code, CodeKind::Inline);
                html! { in bump; <InlineCode>{highlighted}</InlineCode> }
            }
            Node::Image(image) => self.convert_image(image),
            Node::Link(link) => self.convert_link(link),
            Node::Html(h) => self.convert_html(&h.value),
            Node::Component(component) => self.convert_component(component),
            Node::FootnoteReference(r) => self.convert_footnote_reference(&r.identifier),
            // Rendered where it is referred to.
            Node::FootnoteDefinition(_) => Element::Empty,

            Node::Table(t) => {
                if is_inline {
                    return self.convert_many(&t.children);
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
            // Only of a table in a line: `convert_cells` draws those of a real one.
            Node::TableRow(t) => self.convert_many(&t.children),
            Node::TableCell(t) => self.convert_many(&t.children),
            Node::ThematicBreak => match is_inline {
                true => Element::Empty,
                false => b.hr([]),
            },
        }
    }

    pub fn convert_many(&mut self, nodes: &'d [Node]) -> Element<'a> {
        let elements: Vec<_> = nodes.iter().map(|node| self.convert(node)).collect();
        Builder::new(self.bump).fragment(elements)
    }

    /// Whether an image of the document's has smaller versions.
    pub fn has_preview(&self, url: &str) -> bool {
        if !Url::of(url).is_local_image() {
            return false;
        }
        let previews = &self.context.resolved.previews;
        let found = previews.get(self.origin.directory(), url);
        self.looked_up(found, format_args!("image {url}"))
            .is_some_and(|has_preview| *has_preview)
    }

    /// Gives `found` back. [`Needs`](super::Needs) lists everything that is to be looked up
    /// before rendering, so if something wasn't, that is a mistake there, and reported.
    pub fn looked_up<T>(&self, found: Option<T>, what: impl Display) -> Option<T> {
        if found.is_none() {
            self.error(format!("the {what} was not looked up before rendering"));
        }
        found
    }

    pub fn warn(&self, message: impl Into<String>) {
        let diagnostics = self.context.diagnostics;
        diagnostics.warn(self.origin.source_path(), message);
    }

    /// Reports an error, and leaves nothing in place of what caused it.
    pub fn error(&self, message: impl Into<String>) -> Element<'a> {
        let diagnostics = self.context.diagnostics;
        diagnostics.error(self.origin.source_path(), message);
        Element::Empty
    }

    /// `nodes`, with each of its sections in a `<section>`. With `opens_section`, the
    /// first node is the enclosing section's own heading.
    fn sections(&mut self, nodes: &'d [Node], opens_section: bool) -> Vec<Element<'a>> {
        let bump = self.bump;
        let headings: Vec<_> = (nodes.iter().enumerate())
            .filter_map(|(index, node)| match node {
                Node::Heading(heading) => Some((index, heading.depth)),
                _ => None,
            })
            .collect();
        let mut rest = &headings[usize::from(opens_section).min(headings.len())..];

        let intro_end = rest.first().map_or(nodes.len(), |&(index, _)| index);
        let mut children = vec![self.convert_many(&nodes[..intro_end])];
        while let Some((&(start, depth), later)) = rest.split_first() {
            // A section runs to the next heading at its level or above; deeper ones nest.
            let next = later.iter().position(|&(_, d)| d <= depth);
            let end = next.map_or(nodes.len(), |n| later[n].0);
            let section = self.sections(&nodes[start..end], true);
            children.push(html! { in bump; <section>#{section}</section> });
            rest = next.map_or(&[], |n| &later[n..]);
        }
        children
    }

    /// Image syntax is also used for video clips, which an `<img>` can't show.
    fn convert_image(&self, image: &Image) -> Element<'a> {
        let b = Builder::new(self.bump);
        if self.mode == Mode::Contents {
            return b.text(&image.alt);
        }
        if image.url.is_empty() {
            self.warn(format!("empty image source: ![{}]()", image.alt));
        }
        let lowercase = image.url.to_lowercase();
        let is_video = [".mp4", ".webm", ".mov", ".avi", ".mkv", ".ogv"]
            .iter()
            .any(|extension| lowercase.ends_with(extension));
        let url = self.origin.resolve(&image.url);
        if is_video {
            return b.video([
                b.attr(("src", url)),
                b.attr("controls"),
                b.attr("loop"),
                b.attr("muted"),
                b.attr("playsinline"),
                b.attr(("preload", "metadata")),
            ])(Element::Empty);
        }

        // Local images show their preview, linking to the original.
        let shown_url = match self.has_preview(&image.url) {
            true => self.origin.resolve(&previews::preview_url(&image.url)),
            false => url.clone(),
        };
        let title = image.title.as_ref().map(|t| b.attr(("title", t.as_str())));
        b.a([b.attr(("href", url))])(
            b.img(
                [
                    b.attr(("src", shown_url)),
                    b.attr(("alt", image.alt.as_str())),
                    b.attr(("loading", "lazy")),
                ]
                .into_iter()
                .chain(title),
            ),
        )
    }

    /// Internal links get their target section's class; same-page links get `link-here`.
    fn convert_link(&mut self, link: &'d Link) -> Element<'a> {
        let children = self.convert_many(&link.children);
        if self.mode == Mode::Contents {
            return children;
        }
        if link.url.is_empty() {
            let text: String = link.children.iter().map(plain_text).collect();
            self.warn(format!("empty link target: [{text}]()"));
        }
        let url = self.origin.resolve(&self.link_target(&link.url));
        let class = match url.starts_with('#') {
            true => Some("link-here".to_string()),
            false => destination_class(&url),
        };
        let b = Builder::new(self.bump);
        let attrs = [
            Some(b.attr(("href", url.as_str()))),
            class.map(|class| b.attr(("class", class.as_str()))),
            (link.title.as_ref()).map(|title| b.attr(("title", title.as_str()))),
        ];
        b.a(attrs.into_iter().flatten())(children)
    }

    /// The page to link to for the file of another document. A broken link stays as it is
    /// written: the link checker reports it.
    fn link_target(&self, url: &str) -> String {
        let target = match Url::of(url) {
            Url::Document { .. } => {
                let links = &self.context.resolved.links;
                let found = links.get(self.origin.directory(), url);
                self.looked_up(found, format_args!("link {url}")).cloned()
            }
            _ => None,
        };
        target.flatten().unwrap_or_else(|| url.to_string())
    }

    /// HTML that isn't a component's is passed through.
    fn convert_html(&self, html: &str) -> Element<'a> {
        match paxhtml::parse_html(self.bump, html) {
            Ok(element) => match component_inside(&element) {
                Some(name) => self.error(format!("<{name}> can't be inside other HTML")),
                None => element,
            },
            Err(e) => self.error(format!("failed to parse HTML {html:?}: {e}")),
        }
    }

    fn highlight(&self, language: Option<&str>, code: &str, kind: CodeKind) -> Element<'a> {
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
            return Element::text(self.bump, code);
        };
        let found = self.context.resolved.highlighted(grammar, code);
        match self.looked_up(found, format_args!("{what} {code:?}")) {
            Some(Ok(html)) => Element::raw(self.bump, html),
            Some(Err(e)) => self.error(format!("failed to highlight {what}: {e}")),
            None => Element::Empty,
        }
    }

    /// A row's cells as `cell` elements, padded with empty ones to `columns`.
    fn convert_cells(&mut self, row: &'d Node, cell: &str, columns: usize) -> Element<'a> {
        let b = Builder::new(self.bump);
        let mut cells: Vec<_> = row
            .children()
            .iter()
            .map(|c| b.tag(cell, [], false)(self.convert(c)))
            .collect();
        while cells.len() < columns {
            cells.push(b.tag(cell, [], false)(Element::Empty));
        }
        b.fragment(cells)
    }
}

// --- Private implementation details ---

/// The name of a component's tag in some HTML, which nothing has read.
fn component_inside<'e>(element: &'e Element) -> Option<&'e str> {
    let (name, children) = match element {
        Element::Tag { name, children, .. } => (Some(name.as_str()), children),
        Element::Fragment { children } => (None, children),
        _ => return None,
    };
    name.filter(|name| name.starts_with(|c: char| c.is_ascii_uppercase()))
        .or_else(|| children.iter().find_map(component_inside))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use paxsite_content::parse_markdown;

    use super::*;
    use crate::markdown::{
        Reference, Resolved,
        testing::{convert, convert_with_problems, origin, render, render_with, with_context},
    };

    #[test]
    fn links_and_images_are_what_they_resolved_to() {
        let reference = |url: &str| Reference {
            directory: origin().directory().into(),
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
        let root = parse_markdown(
            "[a](a.md#part) [b](gone.md)\n\n![](wide.png) ![](./small.png)\n\n[c](unknown.md)",
        );
        let (html, problems) = render_with(resolved, &root, origin(), Mode::Blocks);
        for expected in [
            r##"href="/notes/a/#part""##,
            r#"href="gone.md""#,
            r#"<a href="wide.png"><img src="wide_preview.png""#,
            r#"<a href="./small.png"><img src="./small.png""#,
        ] {
            assert!(html.contains(expected), "no {expected} in {html}");
        }
        assert_eq!(
            problems,
            ["error: the link unknown.md was not looked up before rendering"]
        );
    }

    #[test]
    fn code_that_was_not_looked_up_is_an_error_like_anything_else() {
        let root = parse_markdown("```rust\nfn main() {}\n```");
        let (_, problems) = with_context(&Resolved::default(), |bump, context| {
            crate::markdown::render(bump, context, &root, origin(), Mode::Blocks)
        });
        assert_eq!(
            problems,
            ["error: the code block \"fn main() {}\" was not looked up before rendering"]
        );
    }

    #[test]
    fn html_that_is_wrong_is_reported_and_the_rest_still_renders() {
        for (markdown, expected) in [
            ("<div class=", "failed to parse HTML"),
            (
                "<div><MusicLibrary /></div>",
                "<MusicLibrary> can't be inside other HTML",
            ),
        ] {
            let (html, problems) =
                convert_with_problems(&format!("Before.\n\n{markdown}\n\nAfter."));
            assert_eq!(problems.len(), 1, "{markdown}: {problems:?}");
            assert!(problems[0].contains(expected), "{markdown}: {problems:?}");
            assert!(
                html.contains("Before.") && html.contains("After."),
                "{html}"
            );
        }
    }

    #[test]
    fn a_link_within_the_page_says_so() {
        let markdown = "See [below](#below) and [the blog](/blog/).\n";
        let html = convert(markdown);
        assert!(
            html.contains(r##"<a href="#below" class="link-here">below</a>"##),
            "{html}"
        );
        assert!(
            html.contains(r#"<a href="/blog/" class="link-post">the blog</a>"#),
            "{html}"
        );

        // It leads to the document from any other page.
        let origin = Origin::any_page(Path::new("content/blog/a/index.md"));
        let (html, _) = render(&parse_markdown(markdown), origin, Mode::Inline);
        assert!(
            html.contains(r##"<a href="/blog/a/#below" class="link-post">below</a>"##),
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
    fn a_document_is_drawn_in_sections_without_a_container() {
        let html = convert(
            r#"
# A heading with [a link](/notes/foo)

Some prose with `code`.

```rust
fn main() {}
```
"#,
        );
        assert_eq!(html.matches("<section>").count(), 1);
        assert!(!html.contains(r#"class="prose""#));
        assert!(html.contains(
            r##"<h2 id="a-heading-with-a-link"><a class="heading-anchor" href="#a-heading-with-a-link"># </a>A heading with <a href="/notes/foo" class="link-note">a link</a></h2>"##
        ));
        assert!(html.contains(r#"<pre><span class="code-language">rust</span><code>"#));
    }

    #[test]
    fn sections_nest_as_the_headings_do() {
        let html = convert(
            r#"
Intro.

# A

Under A.

### Deeper than the next level

Under it.

# B

## B1

Under B1.
"#,
        );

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
