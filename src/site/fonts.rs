//! Which characters the pages set in each face, and the stylesheet with the rules for them.

use paxsite_engine::{Cx, Input, Level, Query};

use super::{
    bundles::{Script, Sheet},
    files::{SOURCES_LEVEL, sources},
    inputs::Stamp,
    outputs::{Output, Page, Part, Rank, Rendered},
    pages::Pages,
};
use crate::{
    diagnostics::Diagnostic,
    fonts::{self, Characters, Font},
};

/// The fonts that the stylesheet uses. An input and not a query, because it follows from every
/// page: were it one, no page could be shown after an edit before all of them were rendered.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontCut;

impl Input for FontCut {
    type Value = Vec<Font>;
}

/// The files of the fonts that have been cut.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fonts;

impl Query for Fonts {
    type Output = Part;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut part = Part::default();
        // Also before anything has been cut from them.
        for path in fonts::source_paths() {
            if cx.input(Stamp(path.clone())).is_none() {
                part.problem(Diagnostic::error(path, "there is no such file"));
            }
        }
        for font in cx.input(FontCut).unwrap_or_default().iter() {
            let (path, source) = (font.output(), Some(&*font.source.path));
            part.add(path, Rank::Own, Output::made(font.clone()), source);
        }
        part
    }
}

/// The fonts that cover what the pages say now.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WantedFonts;

impl Query for WantedFonts {
    type Output = Vec<Font>;
    const LEVEL: Level = Level::above(&[
        Pages::LEVEL,
        PageCharacters::LEVEL,
        Sheet::LEVEL,
        Script::LEVEL,
        SOURCES_LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let pages = cx.get(Pages).await;
        let pages = pages.values().cloned().map(PageCharacters);
        let mut characters = Characters::default();
        // One that panics is reported where pages are asked for.
        for page in cx.try_all(pages).await.into_iter().flatten() {
            characters.merge(&page);
        }
        let (sheet, script) = (cx.get(Sheet).await, cx.get(Script).await);
        let sheet = sheet.as_ref().as_ref().map_or("", String::as_str);
        characters.add_generated(sheet, script.text.as_deref().unwrap_or_default());

        let sources = sources(&cx, fonts::source_paths().collect()).await;
        fonts::covering(&characters, sources)
    }
}

/// The stylesheet.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stylesheet;

impl Query for Stylesheet {
    type Output = Rendered;
    const LEVEL: Level = Level::above(&[Sheet::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let cut = cx.input(FontCut).unwrap_or_default();
        let sheet = Result::clone(&*cx.get(Sheet).await);
        let sheet = sheet.map(|sheet| [fonts::rules(&cut), sheet].join("\n"));
        sheet.into()
    }
}

// --- Private implementation details ---

/// The characters that one page sets in each face.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PageCharacters(Page);

impl Query for PageCharacters {
    type Output = Characters;
    const LEVEL: Level = Level::above(&[Page::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let page = cx.get(self.0).await;
        Characters::of_page(page.text.as_deref().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    const NOTE: &str = "content/notes/Projects/Engine.md";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_character_changes_the_fonts_that_set_it() {
        let site = TestSite::fixture();
        let before = site.get(WantedFonts).await;
        let text = site.io().text(NOTE);
        site.save(NOTE, format!("{text}\n\nThe same letters.\n"));
        assert_eq!(site.get(WantedFonts).await, before);

        site.save(NOTE, format!("{text}\n\nẞomething new.\n"));
        let after = site.get(WantedFonts).await;
        let changed: Vec<_> = (before.iter().zip(&after))
            .filter(|(before, after)| before != after)
            .map(|(_, after)| after.face.as_str())
            .collect();
        assert_eq!(
            changed,
            ["source-serif-4", "source-serif-4-italic", "figtree"]
        );
    }

    /// Or every edit to a page would wait for all the others.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_stylesheet_follows_the_cut_and_not_the_pages() {
        let site = TestSite::fixture();
        let sheet = async || site.get(Stylesheet).await.text.unwrap();
        assert!(!sheet().await.contains("@font-face"));
        assert!(site.ran().of::<Page>().is_empty());

        let wanted = site.get(WantedFonts).await;
        site.engine().edit(|edit| edit.set(FontCut, wanted.clone()));
        let sheet = sheet().await;
        for font in &wanted {
            assert!(sheet.contains(&format!("url(/{})", font.output().display())));
        }
        assert!(sheet.ends_with(&site.get(Sheet).await.unwrap()));
    }
}
