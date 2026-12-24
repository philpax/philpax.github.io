//! The HTML of the components that Markdown can have, and of what its syntax is drawn with.

mod bluesky_post;
mod city_poster;
mod code;
mod footnote;
mod inline_code;
mod music_library;
mod pr_meta;
mod pr_timeline;

use std::sync::Arc;

use paxhtml::Element;
use paxsite_content::md::Component;

use super::{Embed, Mode, convert::Converter};
use crate::{
    components::{month_day_date, month_day_date_range},
    previews,
};

use bluesky_post::{bluesky_placeholder, bluesky_post};
use city_poster::city_poster;
use music_library::music_library;
use pr_meta::{pr_mention, pr_meta};
use pr_timeline::pr_timeline;

pub use code::{CodeBlock, CodeBlockProps};
pub use footnote::{Footnote, FootnoteProps};
pub use inline_code::{InlineCode, InlineCodeProps};

impl<'a, 'd> Converter<'a, 'd> {
    pub fn convert_component(&mut self, component: &'d Component) -> Element<'a> {
        let bump = self.bump;
        let resolved = self.context.resolved;
        if let Some(name) = block_name(component) {
            match self.mode {
                Mode::Blocks => {}
                Mode::Inline => {
                    return self.error(format!(
                        "<{name}> can't be in a line, such as a title or a footnote"
                    ));
                }
                Mode::Contents => return Element::Empty,
            }
        }

        match component {
            Component::MusicLibrary => {
                let library = self.looked_up(resolved.music_library.as_ref(), "music library");
                match library {
                    Some(Some(library)) => music_library(bump, library),
                    Some(None) | None => Element::Empty,
                }
            }
            Component::PrTimeline => pr_timeline(bump, self.root),
            Component::PrMeta(meta) => pr_meta(bump, meta, None),
            Component::PullRequest { id, children, meta } => {
                let link = self.convert_many(children);
                match self.mode {
                    Mode::Blocks | Mode::Inline => {
                        pr_mention(bump, id, link, pr_meta(bump, meta, Some(id)))
                    }
                    Mode::Contents => {
                        paxhtml::html! { in bump; <>{link}{pr_meta(bump, meta, None)}</> }
                    }
                }
            }
            Component::MonthDayDate { date, no_year } => month_day_date(bump, *date, *no_year),
            Component::MonthDayDateRange {
                start,
                end,
                no_year,
            } => month_day_date_range(bump, *start, *end, *no_year),
            Component::BlueskyPost { url } => {
                let found = resolved.embeds.get(self.origin.directory(), url);
                let embed = self.looked_up(found, format_args!("Bluesky post {url}"));
                match embed.map(Arc::as_ref) {
                    Some(Embed::Archived(post)) => bluesky_post(bump, post, self.origin),
                    Some(Embed::Missing) => {
                        self.warn(format!("the Bluesky post {url} has not been fetched yet"));
                        bluesky_placeholder(bump, url)
                    }
                    Some(Embed::Invalid(error)) => {
                        self.error(format!("the Bluesky post {url}: {error}"))
                    }
                    None => Element::Empty,
                }
            }
            Component::CityPoster { image, children } => {
                let small_url = match self.has_preview(image) {
                    true => previews::small_preview_url(image),
                    false => image.clone(),
                };
                let caption = self.convert_many(children);
                city_poster(
                    bump,
                    &self.origin.resolve(image),
                    &self.origin.resolve(&small_url),
                    caption,
                )
            }
            Component::Unknown { name, .. } => {
                self.warn(format!("unknown custom element <{name}>"));
                Element::Empty
            }
            Component::Invalid { reason, .. } => self.error(reason),
        }
    }
}

// --- Private implementation details ---

/// The name of a component that is a block, and so can't be in a paragraph.
fn block_name(component: &Component) -> Option<&'static str> {
    match component {
        Component::MusicLibrary => Some("MusicLibrary"),
        Component::PrTimeline => Some("PrTimeline"),
        Component::BlueskyPost { .. } => Some("BlueskyPost"),
        Component::CityPoster { .. } => Some("CityPoster"),
        Component::PrMeta(_)
        | Component::PullRequest { .. }
        | Component::MonthDayDate { .. }
        | Component::MonthDayDateRange { .. }
        | Component::Unknown { .. }
        | Component::Invalid { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use paxsite_content::parse_markdown;

    use crate::markdown::{
        Embed, Mode, Origin, Reference, Resolved,
        testing::{convert, convert_with_problems, origin, render, render_with},
    };

    const POST_URL: &str = "https://bsky.app/profile/example.test/post/123";

    /// The archive of a Bluesky post in each directory, with its text and the author's picture.
    fn archives(posts: &[(&str, &str, &str)]) -> Resolved {
        let mut resolved = Resolved::default();
        for (directory, text, filename) in posts {
            let post = serde_json::from_value(serde_json::json!({
                "url": POST_URL, "author_display_name": "Example", "author_handle": "example.test",
                "author_avatar_filename": filename, "text": text, "facets": [],
                "created_at": "2026-01-01T00:00:00Z", "fetched_at": "2026-01-02T00:00:00Z",
                "like_count": 0, "reply_count": 0, "repost_count": 0, "quote_count": 0,
                "images": []
            }))
            .unwrap();
            let reference = Reference {
                directory: directory.into(),
                url: POST_URL.into(),
            };
            let embed = Embed::Archived(post).into();
            resolved.embeds.insert(reference, embed);
        }
        resolved
    }

    #[test]
    fn a_bluesky_post_is_from_the_archive_beside_its_document() {
        let resolved = archives(&[
            ("content/notes/one", "First archive", "first.jpg"),
            ("content/notes/two", "Second archive", "second.webp"),
        ]);
        let root = parse_markdown(&format!("<BlueskyPost post=\"{POST_URL}\" />"));
        let origin = Origin::own_page(Path::new("content/notes/two/index.md"));
        let (html, problems) = render_with(resolved, &root, origin, Mode::Blocks);
        assert_eq!(problems, [""; 0]);
        assert!(html.contains("Second archive"));
        assert!(html.contains("src=\"second.webp\""));
        assert!(!html.contains("First archive"));
        assert!(!html.contains("first.jpg"));
    }

    #[test]
    fn components_that_are_wrong_are_reported_and_the_rest_still_renders() {
        for (markdown, expected) in [
            (
                "See <MonthDayDate noyear /> here.",
                "error: <MonthDayDate> requires a 'date' attribute",
            ),
            (
                "See <MonthDayDate date=\"2025-13-01\" /> here.",
                "error: invalid date '2025-13-01'",
            ),
            (
                "See <MonthDayDateRange end=\"2025-01-01\" /> here.",
                "error: <MonthDayDateRange> requires a 'start' attribute",
            ),
            (
                "See <MonthDayDateRange start=\"2025-01-01\" /> here.",
                "error: <MonthDayDateRange> requires an 'end' attribute",
            ),
            (
                "<BlueskyPost />",
                "error: <BlueskyPost> requires a 'post' attribute",
            ),
            (
                "<BlueskyPost post=\"https://bsky.app/profile/a.test/post/1\" />",
                "error: the Bluesky post https://bsky.app/profile/a.test/post/1 was not looked up",
            ),
            (
                "See <PrMeta add=1 /> here.",
                "error: <PrMeta> requires either 'date' or 'start' and 'end' attributes",
            ),
            (
                "See <PrMeta date=\"today\" add=1 /> here.",
                "error: invalid date 'today'",
            ),
            (
                "[PR](https://github.com/a/b/pull/1) <PrMeta start=\"2025-01-01\" />",
                "error: <PrMeta> requires either 'date' or 'start' and 'end' attributes",
            ),
            (
                "[PR](https://github.com/a/b/pull/1) <PrMeta start=\"2025-11-12\" end=\"2025-11-11\" />\n\n<PrTimeline />",
                "error: <PrMeta> ends on 2025-11-11, before it starts on 2025-11-12",
            ),
            (
                "<CityPoster>\n\nText.\n\n</CityPoster>",
                "error: <CityPoster> requires an 'image' attribute",
            ),
            // Alike whether or not they hold something.
            (
                "<PrTimelin />",
                "warning: unknown custom element <PrTimelin>",
            ),
            (
                "<Poster>\n\nText.\n\n</Poster>",
                "warning: unknown custom element <Poster>",
            ),
        ] {
            let (html, problems) =
                convert_with_problems(&format!("Before.\n\n{markdown}\n\nAfter."));
            assert_eq!(problems.len(), 1, "{markdown}: {problems:?}");
            assert!(
                problems[0].starts_with(expected),
                "{markdown}: {problems:?}"
            );
            assert!(
                html.contains("Before.") && html.contains("After."),
                "{html}"
            );
        }
    }

    #[test]
    fn blocks_are_errors_in_a_line_and_left_out_of_the_contents() {
        for (tag, name) in [
            ("<MusicLibrary />", "MusicLibrary"),
            ("<PrTimeline />", "PrTimeline"),
            ("<BlueskyPost post=\"a\" />", "BlueskyPost"),
            ("<CityPoster image=\"a\">a</CityPoster>", "CityPoster"),
        ] {
            let error =
                format!("error: <{name}> can't be in a line, such as a title or a footnote");
            let line = parse_markdown(&format!("One {tag}"));
            let (html, problems) = render(&line, origin(), Mode::Inline);
            assert_eq!((html.trim(), problems), ("One", vec![error.clone()]));

            let (_, problems) = convert_with_problems(&format!("One[^a].\n\n[^a]: Note {tag}"));
            assert_eq!(problems, [error]);

            let (html, problems) = render(&line, origin(), Mode::Contents);
            assert_eq!((html.trim(), problems), ("One", vec![]));
        }
    }

    /// Also in a note, which no caller has to prepare for it.
    #[test]
    fn the_timeline_and_the_mentions_link_to_each_other() {
        let html = convert(
            "<PrTimeline />\n\n# engine\n\n\
             - [Add *tasks*](https://github.com/a/engine/pull/12)[^n] <PrMeta start=\"2025-01-01\" end=\"2025-01-04\" add=120 sub=8 />\n\
             - [Try locks](https://github.com/a/engine/pull/13) <PrMeta date=\"2025-01-03\" closed />\n\n\
             [^n]: A note.",
        );
        for expected in [
            "timeline · 2 pull requests",
            " across 1 merged",
            "title=\"engine: Add tasks (2025-01-01 → 2025-01-04, +120, −8)\"",
            "id=\"tl-a-engine-12\" href=\"#pr-a-engine-12\"",
            "class=\"pr-mention\" id=\"pr-a-engine-12\"",
            "href=\"#tl-a-engine-12\"",
            "A note.",
        ] {
            assert!(html.contains(expected), "no {expected} in {html}");
        }
        // Without any there is nothing to show.
        assert_eq!(convert("<PrTimeline />").trim(), "");
    }
}
