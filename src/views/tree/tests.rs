use std::path::PathBuf;

use paxhtml::{Document, bumpalo::Bump};
use paxsite_content::{parse_markdown, testing::TestContent};
use paxsite_engine::{Cx, query};

use super::*;
use crate::views::components;

/// Where a text is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    /// All of it, on the page of its document.
    Page,
    /// As a line, on any page.
    Line,
    /// Its first heading, in the contents of its page.
    Contents,
    Feed,
}

/// The HTML of a text from the document at `path`.
#[query]
async fn shown(cx: &Cx, markdown: String, path: PathBuf, place: Place) -> String {
    let root = parse_markdown(&markdown);
    let text = match place {
        Place::Page | Place::Contents => prepare(cx, &root, Origin::own_page(&path)).await,
        Place::Line => prepare_line(cx, &root, Origin::any_page(&path)).await,
        Place::Feed => prepare(cx, &root, Origin::feed(&path)).await,
    };
    let bump = &Bump::new();
    let element = match place {
        Place::Page | Place::Feed => text.blocks(bump),
        Place::Line => text.line(bump),
        Place::Contents => text.outline(bump).remove(0).element,
    };
    let html = Document::new(bump, [element]).write_to_string().unwrap();
    html.trim().to_string()
}

const NOTE: &str = "content/notes/Test.md";

/// The HTML of a text, and what is wrong with it.
async fn show(files: &[(&str, &str)], markdown: &str, place: Place) -> (String, Vec<String>) {
    let content = TestContent::of(files);
    let shown = shown(markdown, NOTE, place);
    let html = content.get(shown.clone()).await;
    let problems = content.problems(shown).await.into_iter();
    let own = |problem: String| problem.replacen(&format!("{NOTE}: "), "", 1);
    (html, problems.map(own).collect())
}

/// The HTML of a document that nothing is wrong with.
async fn page(markdown: &str) -> String {
    let (html, problems) = show(&[], markdown, Place::Page).await;
    assert_eq!(problems, [""; 0]);
    html
}

#[tokio::test(flavor = "multi_thread")]
async fn links_lead_to_pages_and_images_to_their_sizes() {
    let mut wide = std::io::Cursor::new(Vec::new());
    let image = image::DynamicImage::new_luma8(1600, 1);
    image.write_to(&mut wide, image::ImageFormat::Png).unwrap();
    let content = TestContent::of(&[("content/notes/A.md", "")]);
    content.save("content/notes/wide.png", wide.get_ref());
    content.save("content/notes/small.png", "");
    let markdown = "[a](A.md#part) [b](gone.md)\n\n![](wide.png) ![](./small.png)\n\n\
                    <CityPoster image=\"wide.png\"></CityPoster>";
    let html = content.get(shown(markdown, NOTE, Place::Page)).await;
    for expected in [
        r##"href="/notes/a/#part" data-to="notes""##,
        // This is reported with all other links.
        r#"href="gone.md""#,
        r#"<a href="wide.png"><img src="wide_preview.png""#,
        r#"<a href="./small.png"><img src="./small.png""#,
        "<img src=\"wide_small.png\"",
    ] {
        assert!(html.contains(expected), "no {expected} in {html}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn html_that_is_wrong_is_reported_and_the_rest_still_renders() {
    for (markdown, expected) in [
        ("<div class=", "failed to parse HTML"),
        (
            "<div><MusicLibrary /></div>",
            "<MusicLibrary> can't be inside other HTML",
        ),
    ] {
        let markdown = format!("Before.\n\n{markdown}\n\nAfter.");
        let (html, problems) = show(&[], &markdown, Place::Page).await;
        assert_eq!(problems.len(), 1, "{markdown}: {problems:?}");
        assert!(problems[0].contains(expected), "{markdown}: {problems:?}");
        assert!(
            html.contains("Before.") && html.contains("After."),
            "{html}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_within_the_page_says_so() {
    let markdown = "See [below](#below) and [the blog](/blog/).\n";
    let html = page(markdown).await;
    for expected in [
        r##"<a href="#below" class="link-here">below</a>"##,
        r#"<a href="/blog/" data-to="blog">the blog</a>"#,
    ] {
        assert!(html.contains(expected), "no {expected} in {html}");
    }
    // On any other page, it leads to the document.
    let (html, _) = show(&[], markdown, Place::Line).await;
    let expected = r##"<a href="/notes/test/#below" data-to="notes">below</a>"##;
    assert!(html.contains(expected), "{html}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_table_row_is_padded_to_the_header() {
    let html = page("| a | b | c |\n| - | - | - |\n| 1 |\n").await;
    let html: String = html.split_whitespace().collect();
    let expected = "<tr><td>1</td><td></td><td></td></tr>";
    assert!(html.contains(expected), "{html}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_is_drawn_in_sections_without_a_container() {
    let html = page(
        "# A heading with [a link](/notes/foo)\n\nSome prose with `code`.\n\n\
         ```rust\nfn main() {}\n```\n",
    )
    .await;
    assert_eq!(html.matches("<section>").count(), 1);
    assert!(!html.contains(r#"class="prose""#));
    for expected in [
        r##"<h2 id="a-heading-with-a-link"><a class="heading-anchor" href="#a-heading-with-a-link"># </a>A heading with <a href="/notes/foo" data-to="notes">a link</a></h2>"##,
        r#"<pre><span class="code-language">rust</span><code>"#,
    ] {
        assert!(html.contains(expected), "no {expected} in {html}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sections_nest_as_the_headings_do() {
    let html = page(
        "Intro.\n\n# A\n\nUnder A.\n\n### Deeper than the next level\n\nUnder it.\n\n\
         # B\n\n## B1\n\nUnder B1.\n",
    )
    .await;
    // An outline of the HTML: brackets for the sections, and the headings in them.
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

#[tokio::test(flavor = "multi_thread")]
async fn headings_have_the_anchors_that_links_to_them_use() {
    let html = page("# Same\n\n# *Same*").await;
    for anchor in ["same", "same-2"] {
        let heading = format!(" id=\"{anchor}\"><a class=\"heading-link\" href=\"#{anchor}\">");
        assert_eq!(html.matches(&heading).count(), 1, "{anchor}: {html}");
    }
}

#[test]
fn an_outline_nests_by_level() {
    fn text(entries: &[OutlineEntry]) -> String {
        let entries = entries.iter();
        entries
            .map(|entry| format!("{}({})", entry.id, text(&entry.children)))
            .collect()
    }
    for (levels, expected) in [
        ("a1 b2 c3 d2 e1", "a(b(c())d())e()"),
        ("a3 b1 c3 d2", "a()b(c()d())"),
    ] {
        let headings = levels.split(' ').map(|heading| {
            Piece::Heading(Heading {
                depth: heading[1..].parse().unwrap(),
                anchor: heading[..1].into(),
                text: String::new(),
                children: vec![],
                contains_link: false,
            })
        });
        let shown = Text(headings.collect());
        assert_eq!(text(&shown.outline(&Bump::new())), expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_entry_has_nothing_that_belongs_to_the_heading_alone() {
    let entry = async |heading: &str| {
        let markdown = format!("# {heading}\n\nText.\n\n[^a]: Note.");
        let (html, problems) = show(&[], &markdown, Place::Contents).await;
        assert_eq!(problems, [""; 0]);
        html
    };
    for (heading, expected) in [
        ("One[^a]", "One"),
        ("[One](/blog/) *more*", "One <em>more</em>"),
        ("One ![of these](a.png)", "One of these"),
        ("One <PrTimeline />", "One"),
    ] {
        assert_eq!(entry(heading).await, expected, "{heading}");
    }
    let html =
        entry("[One](https://github.com/a/b/pull/1) <PrMeta date=\"2025-01-02\" add=3 />").await;
    assert!(html.starts_with("One <span class=\"prmeta\">("), "{html}");
    assert!(html.contains("2025-01-02") && html.contains("+3"), "{html}");
    assert!(!html.contains("<a ") && !html.contains(" id="), "{html}");
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_that_contain_themselves_are_errors() {
    for markdown in [
        "One[^a].\n\n[^a]: See[^a].",
        "One[^a].\n\n[^a]: See[^b].\n\n[^b]: See[^a].",
    ] {
        let (html, problems) = show(&[], markdown, Place::Page).await;
        assert_eq!(
            problems,
            ["error: broken footnote reference '[^a]': the note refers to itself"]
        );
        assert!(html.contains("See"), "{html}");
    }
    // The same note twice, side by side or one inside another, is fine.
    page("One[^a][^b][^a].\n\n[^a]: Note.\n\n[^b]: See[^a] and[^a].").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_note_without_a_definition_is_an_error() {
    let (_, problems) = show(&[], "Intro[^N].", Place::Page).await;
    let error = "error: broken footnote reference '[^N]': definition not found";
    assert_eq!(problems, [error]);
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_are_beside_their_markers_and_numbered_by_first_reference() {
    let html = page(
        "A footnote[^note1] and another[^note2].\n\n\
         [^note1]: This is the first footnote.\n[^note2]: This is the second footnote.\n",
    )
    .await;
    let first = r##"<span class="fn"><a class="fn-mark" href="#fn-note1" role="doc-noteref" aria-label="Note 1">1</a><span class="fn-note" id="fn-note1" role="doc-footnote"><span class="fn-num" aria-hidden="true">1</span>This is the first footnote.</span></span>"##;
    assert!(html.contains(first), "{html}");
    let second = r##"href="#fn-note2" role="doc-noteref" aria-label="Note 2">2</a>"##;
    assert!(html.contains(second), "{html}");
    // No notes at the foot.
    assert_eq!(html.matches("This is the first footnote.").count(), 1);

    let html = page("One[^a], two[^c], one[^a].\n\n[^a]: See[^b].\n\n[^b]: Inner.\n\n[^c]: C.");
    let html = html.await;
    for (note, number) in [("a", 1), ("b", 2), ("c", 3)] {
        let marker =
            format!(r##"href="#fn-{note}" role="doc-noteref" aria-label="Note {number}""##);
        assert!(html.contains(&marker), "no {marker} in {html}");
    }
}

const POST: &str = "https://bsky.app/profile/example.test/post/123";
const ARCHIVE: &str = "content/_bluesky/posts/example.test/123/post.json";
const IMAGE: &str = "/_bluesky/posts/example.test/123/image-0.png";

/// An archive of [`POST`] without media.
fn archive() -> serde_json::Value {
    serde_json::json!({
        "url": POST, "author_display_name": "Example", "author_handle": "example.test",
        "author_avatar_filename": null, "text": "Archived post", "facets": [],
        "created_at": "2026-01-01T00:00:00Z", "fetched_at": "2026-01-02T00:00:00Z",
        "like_count": 0, "reply_count": 0, "repost_count": 0, "quote_count": 0,
        "images": []
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bluesky_post_uses_the_shared_archive_on_pages_and_in_feeds() {
    let mut archive = archive();
    archive["images"] = serde_json::json!([{
        "filename": IMAGE, "alt": "", "width": null, "height": null
    }]);
    let archive = archive.to_string();
    let markdown = format!("<BlueskyPost post=\"{POST}\" />");
    for (place, base) in [(Place::Page, ""), (Place::Feed, "https://philpax.me")] {
        let (html, problems) = show(&[(ARCHIVE, &archive)], &markdown, place).await;
        assert!(problems.is_empty(), "{problems:?}");
        assert!(html.contains("Archived post"), "{html}");
        for attribute in ["href", "src"] {
            assert!(
                html.contains(&format!("{attribute}=\"{base}{IMAGE}\"")),
                "{html}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn posteronly_hides_the_video_for_one_embed_of_the_same_post() {
    const PLAYLIST: &str = "https://video.bsky.app/playlist.m3u8";
    let markdown =
        format!("<BlueskyPost post=\"{POST}\" />\n\n<BlueskyPost post=\"{POST}\" posteronly />");
    for has_thumbnail in [true, false] {
        let mut archive = archive();
        let thumbnail = has_thumbnail.then(|| {
            serde_json::json!({
                "filename": IMAGE, "alt": "A video", "width": 1280, "height": 720
            })
        });
        archive["video"] = serde_json::json!({
            "playlist": PLAYLIST, "thumbnail": thumbnail, "alt": "A video",
            "width": 1280, "height": 720
        });
        let (html, problems) =
            show(&[(ARCHIVE, &archive.to_string())], &markdown, Place::Page).await;
        assert!(problems.is_empty(), "{problems:?}");

        let mut cards = html.split("<figure class=\"social-card embed\">").skip(1);
        let video = cards.next().expect(&html);
        let poster = cards.next().expect(&html);
        assert!(
            video.contains("<video") && video.contains(&format!("data-hls=\"{PLAYLIST}\"")),
            "{video}"
        );
        assert_eq!(
            video.contains(&format!("poster=\"{IMAGE}\"")),
            has_thumbnail,
            "{video}"
        );
        assert!(
            poster.contains("Archived post") && poster.contains(&format!("href=\"{POST}\"")),
            "{poster}"
        );
        assert!(
            !poster.contains("<video") && !poster.contains(PLAYLIST),
            "{poster}"
        );
        if has_thumbnail {
            assert!(
                poster.contains(&format!("<img src=\"{IMAGE}\" alt=\"A video\"")),
                "{poster}"
            );
        } else {
            assert!(
                !poster.contains("<img") && !poster.contains("social-card-images"),
                "{poster}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn components_that_are_wrong_are_reported_and_the_rest_still_renders() {
    for (markdown, expected) in [
        (
            "See <MonthDayDate date=\"2025-13-01\" /> here.",
            "error: <MonthDayDate> can't have '2025-13-01' for 'date': ",
        ),
        (
            "See <MonthDayDateRange end=\"2025-01-01\" /> here.",
            "error: <MonthDayDateRange> requires the attribute 'start'",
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
            "error: <CityPoster> requires the attribute 'image'",
        ),
        (
            "<CityPoster image=\"a.png\" />",
            "error: <CityPoster> requires a closing tag",
        ),
        (
            "Here: <PrTimeline>text</PrTimeline>",
            "error: <PrTimeline> can't hold anything: write <PrTimeline />",
        ),
        ("An Option<T> here.", "error: unclosed <T> tag"),
        // With and without children.
        (
            "<PrTimelin />",
            "warning: unknown custom element <PrTimelin>",
        ),
        (
            "<Poster>\n\nText.\n\n</Poster>",
            "warning: unknown custom element <Poster>",
        ),
    ] {
        let markdown = format!("Before.\n\n{markdown}\n\nAfter.");
        let (html, problems) = show(&[], &markdown, Place::Page).await;
        assert_eq!(problems.len(), 1, "{markdown}: {problems:?}");
        assert!(problems[0].starts_with(expected), "{problems:?}");
        assert!(
            html.contains("Before.") && html.contains("After."),
            "{html}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn blocks_are_errors_in_a_line() {
    for (tag, name) in [
        ("<MusicLibrary />", "MusicLibrary"),
        ("<PrTimeline />", "PrTimeline"),
        ("<BlueskyPost post=\"a\" />", "BlueskyPost"),
        ("<CityPoster image=\"a\">a</CityPoster>", "CityPoster"),
    ] {
        let error = format!("error: <{name}> can't be in a line, such as a title or a footnote");
        let line = show(&[], &format!("One {tag}"), Place::Line).await;
        assert_eq!(line, ("One".to_string(), vec![error.clone()]));
        let note = format!("One[^a].\n\n[^a]: Note {tag}");
        assert_eq!(show(&[], &note, Place::Page).await.1, [error]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_to_a_pull_request_belongs_to_the_tag_after_it() {
    const META: &str = "<PrMeta date=\"2025-11-06\" />";
    let pr = "[One *more*](https://github.com/a/b/pull/12/files)";
    for between in ["", " ", "[^n] "] {
        let html = page(&format!("See {pr}{between}{META}, too.\n\n[^n]: Note.")).await;
        let mention = "See <span class=\"pr-mention\" id=\"pr-a-b-12\"><a href=";
        assert!(html.contains(mention), "{html}");
    }
    for markdown in [
        format!("{pr} and {META}"),
        format!("[Issue](https://github.com/a/b/issues/12) {META}"),
        format!("[Nothing](https://github.com/a/b/pull/) {META}"),
        format!("{META} {pr}"),
    ] {
        let html = page(&markdown).await;
        assert!(!html.contains("pr-mention"), "{markdown}: {html}");
        assert!(html.contains("<a href="), "{markdown}: {html}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_timeline_and_the_mentions_link_to_each_other() {
    let html = page(
        "<PrTimeline />\n\n# engine\n\n\
         - [Add *tasks*](https://github.com/a/engine/pull/12)[^n] <PrMeta start=\"2025-01-01\" end=\"2025-01-04\" add=120 sub=8 />\n\
         - [Try locks](https://github.com/a/engine/pull/13) <PrMeta date=\"2025-01-03\" closed />\n\n\
         [^n]: A note.",
    )
    .await;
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
    assert_eq!(page("<PrTimeline />").await, "");
}

#[test]
fn the_name_of_the_tag_of_a_post_is_that_of_the_component() {
    let name = components::BlueskyPost::NAME;
    assert!(components::definition(name).is_some());
}
