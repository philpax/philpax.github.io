//! From a [`Text`] to HTML.

use paxhtml::{Element, builder::Builder, bumpalo::Bump, html};

use super::{Code, Heading, Piece, Text};
use crate::views::components::{
    self as shown, HeadingProps, code_block, destination_class, footnote,
};

/// Where a piece of text is drawn.
#[derive(Clone, Copy)]
pub struct Rendering<'a> {
    pub bump: &'a Bump,
    /// Whether it is an entry in the contents of the page. That is a link, so there can be no links,
    /// footnotes or anchors in it.
    pub is_entry: bool,
}

impl Text {
    /// The text of a document. Each heading and what follows it, up to the next heading at its level
    /// or above, is a `<section>`, so the markup nests as the outline does. The caller puts it in a
    /// `.prose` element. Components that are blocks sit in it where they're written, and are kept
    /// from prose styles by their `.embed` class.
    pub fn blocks<'a>(&self, bump: &'a Bump) -> Element<'a> {
        let rendering = Rendering {
            bump,
            is_entry: false,
        };
        Builder::new(bump).fragment(rendering.sections(&self.0, false))
    }

    /// Part of a line.
    pub fn line<'a>(&self, bump: &'a Bump) -> Element<'a> {
        let rendering = Rendering {
            bump,
            is_entry: false,
        };
        rendering.pieces(&self.0)
    }
}

impl<'a> Rendering<'a> {
    pub(super) fn pieces(self, pieces: &[Piece]) -> Element<'a> {
        let elements: Vec<_> = pieces.iter().map(|piece| self.piece(piece)).collect();
        Builder::new(self.bump).fragment(elements)
    }

    /// `pieces`, with each of its sections in a `<section>`. With `opens_section`, the first is the
    /// enclosing section's own heading.
    fn sections(self, pieces: &[Piece], opens_section: bool) -> Vec<Element<'a>> {
        let bump = self.bump;
        let headings: Vec<_> = (pieces.iter().enumerate())
            .filter_map(|(index, piece)| match piece {
                Piece::Heading(heading) => Some((index, heading.depth)),
                _ => None,
            })
            .collect();
        let mut rest = &headings[usize::from(opens_section).min(headings.len())..];

        let intro_end = rest.first().map_or(pieces.len(), |&(index, _)| index);
        let mut children = vec![self.pieces(&pieces[..intro_end])];
        while let Some((&(start, depth), later)) = rest.split_first() {
            let next = later.iter().position(|&(_, d)| d <= depth);
            let end = next.map_or(pieces.len(), |n| later[n].0);
            let section = self.sections(&pieces[start..end], true);
            children.push(html! { in bump; <section>#{section}</section> });
            rest = next.map_or(&[], |n| &later[n..]);
        }
        children
    }

    fn piece(self, piece: &Piece) -> Element<'a> {
        let bump = self.bump;
        let b = Builder::new(bump);
        match piece {
            Piece::Text(text) => b.text(text),
            Piece::Break => b.br([]),
            Piece::Rule => b.hr([]),
            Piece::Strong(children) => b.strong([])(self.pieces(children)),
            Piece::Emphasis(children) => b.em([])(self.pieces(children)),
            Piece::Delete(children) => b.s([])(self.pieces(children)),
            Piece::Quote(children) => b.q([])(self.pieces(children)),
            Piece::Blockquote(children) => b.blockquote([])(self.pieces(children)),
            Piece::Paragraph(children) => b.p([])(self.pieces(children)),
            Piece::Heading(heading) => self.heading(heading),
            Piece::List {
                is_ordered,
                start,
                items,
            } => {
                let items = items.iter().map(|item| b.li([])(self.pieces(item)));
                let items = b.fragment(items.collect::<Vec<_>>());
                match is_ordered {
                    true => b.ol(start.map(|start| b.attr(("start", start.to_string()))))(items),
                    false => b.ul([])(items),
                }
            }
            Piece::Table { head, rows } => {
                let rows: Vec<_> = rows.iter().map(|row| self.row(row, "td")).collect();
                let head = match head.is_empty() {
                    true => Element::Empty,
                    false => b.thead([])(self.row(head, "th")),
                };
                b.table([])(b.fragment([head, b.tbody([])(b.fragment(rows))]))
            }
            Piece::InlineCode(code) => b.code([])(self.code(code)),
            Piece::CodeBlock { language, code } => code_block(bump, language, self.code(code)),
            Piece::Link {
                url,
                title,
                children,
            } => {
                let children = self.pieces(children);
                if self.is_entry {
                    return children;
                }
                let class = match url.starts_with('#') {
                    true => Some("link-here".to_string()),
                    false => destination_class(url),
                };
                let attrs = [
                    Some(b.attr(("href", url.as_str()))),
                    class.map(|class| b.attr(("class", class.as_str()))),
                    (title.as_ref()).map(|title| b.attr(("title", title.as_str()))),
                ];
                b.a(attrs.into_iter().flatten())(children)
            }
            Piece::Image { alt, .. } | Piece::Video { alt, .. } if self.is_entry => b.text(alt),
            Piece::Image {
                picture,
                alt,
                title,
            } => {
                let title = title
                    .as_ref()
                    .map(|title| b.attr(("title", title.as_str())));
                let attrs = [
                    b.attr(("src", picture.preview.as_str())),
                    b.attr(("alt", alt.as_str())),
                    b.attr(("loading", "lazy")),
                ];
                let image = b.img(attrs.into_iter().chain(title));
                b.a([b.attr(("href", picture.full.as_str()))])(image)
            }
            // An `<img>` can't show one.
            Piece::Video { url, .. } => b.video([
                b.attr(("src", url.as_str())),
                b.attr("controls"),
                b.attr("loop"),
                b.attr("muted"),
                b.attr("playsinline"),
                b.attr(("preload", "metadata")),
            ])(Element::Empty),
            Piece::Footnote { .. } if self.is_entry => Element::Empty,
            Piece::Footnote {
                identifier,
                number,
                note,
            } => footnote(bump, identifier, *number, self.pieces(note)),
            Piece::Html(html) => paxhtml::parse_html(bump, html).unwrap_or_default(),
            Piece::Component { component, .. } if self.is_entry && component.is_block() => {
                Element::Empty
            }
            Piece::Component {
                component,
                children,
            } => component.render(self, self.pieces(children)),
        }
    }

    fn heading(self, heading: &Heading) -> Element<'a> {
        let children = self.pieces(&heading.children);
        if self.is_entry {
            return children;
        }
        let props = HeadingProps {
            // The title of the page is above all of its headings.
            level: heading.depth + 1,
            id: heading.anchor.clone(),
            class: String::new(),
            contains_link: heading.contains_link,
            children: Some(children),
        };
        shown::Heading(self.bump, props)
    }

    fn row(self, cells: &[Vec<Piece>], cell: &str) -> Element<'a> {
        let b = Builder::new(self.bump);
        let cells = cells
            .iter()
            .map(|children| b.tag(cell, [], false)(self.pieces(children)));
        b.tr([])(b.fragment(cells.collect::<Vec<_>>()))
    }

    fn code(self, code: &Code) -> Element<'a> {
        match code {
            Code::Plain(code) => Element::text(self.bump, code),
            Code::Highlighted(html) => match &**html {
                Ok(html) => Element::raw(self.bump, html),
                Err(_) => Element::Empty,
            },
        }
    }
}
