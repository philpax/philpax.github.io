//! Which characters the pages set in each face, and the stylesheet with the rules for them.

use paxsite_engine::{Cx, Input, Query};

use super::{Page, Pages, Script, Sheet, files::FileHash, level};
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

/// The fonts that cover what the pages say now.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WantedFonts;

impl Query for WantedFonts {
    type Output = Vec<Font>;
    const LEVEL: u32 = level::PAGE + 2;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let pages = cx.get(Pages).await;
        let pages = pages.values().cloned().map(PageCharacters).collect();
        let mut characters = Characters::default();
        // One that panics is reported where pages are asked for.
        for page in cx.try_all(pages).await.into_iter().flatten() {
            characters.merge(&page);
        }
        let (sheet, script) = (cx.get(Sheet).await, cx.get(Script).await);
        let text = |bundle: &Result<String, Diagnostic>| bundle.clone().unwrap_or_default();
        characters.add_generated(&text(&sheet), &text(&script));

        let sources = fonts::sources().map(FileHash).collect();
        let hashes = cx.all(sources).await;
        // Cutting one that isn't there fails, and says so.
        let hashes = hashes
            .iter()
            .map(|hash| Option::clone(hash).unwrap_or_default());
        fonts::covering(&characters, hashes)
    }
}

/// The stylesheet, or what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stylesheet;

impl Query for Stylesheet {
    type Output = Result<String, Diagnostic>;
    const LEVEL: u32 = level::RAW + 1;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let sheet = cx.get(Sheet).await;
        let sheet = sheet.as_ref().as_ref().map_err(Clone::clone)?;
        let cut = cx.input(FontCut).unwrap_or_default();
        Ok([&fonts::rules(&cut), sheet].map(String::as_str).join("\n"))
    }
}

// --- Private implementation details ---

/// The characters that one page sets in each face.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PageCharacters(Page);

impl Query for PageCharacters {
    type Output = Characters;
    const LEVEL: u32 = level::PAGE + 1;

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
            .map(|(_, after)| after.face())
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
        assert!(!site.get(Stylesheet).await.unwrap().contains("@font-face"));
        assert!(!site.ran().iter().any(|query| query.starts_with("Document")));

        let wanted = site.get(WantedFonts).await;
        site.engine().edit(|edit| edit.set(FontCut, wanted.clone()));
        let sheet = site.get(Stylesheet).await.unwrap();
        for font in &wanted {
            assert!(sheet.contains(&format!("url(/{})", font.output().display())));
        }
        assert!(sheet.ends_with(&site.get(Sheet).await.unwrap()));
    }
}
