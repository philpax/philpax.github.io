//! The fonts, and the stylesheet with the rules for them.

use paxsite_engine::{Cx, query};

use super::{
    bundles::{Script, Sheet},
    files::sources,
    inputs::{Settings, Stamp},
    outputs::{Output, Page, Part, Rank, Rendered},
    pages::Pages,
};
use crate::{
    diagnostics::Diagnostic,
    fonts::{self, Characters, FontFile},
};

/// The files of the fonts that the stylesheet names.
#[query]
pub async fn fonts(cx: &Cx) -> Part {
    let mut part = Part::default();
    for font in cx.get(FontFiles).await.iter() {
        if cx.input(Stamp(font.source.clone())).is_none() {
            part.problem(Diagnostic::error(&font.source, "there is no such file"));
        }
        let made = Output::Made(font.font.clone());
        part.add(font.path.clone(), Rank::Own, made, Some(&font.source));
    }
    part
}

/// The stylesheet that every page loads: the rules for its fonts, and then the [`Sheet`].
#[query]
pub async fn stylesheet(cx: &Cx) -> Rendered {
    let fonts = cx.get(FontFiles).await;
    let sheet = Result::clone(&*cx.get(Sheet).await);
    let sheet = sheet.map(|sheet| [fonts::rules(&fonts), sheet].join("\n"));
    sheet.into()
}

// --- Private implementation details ---

/// The fonts of the stylesheet. A build cuts them to the characters that the pages set in them. The
/// server uses whole ones, or no page could be shown after an edit before all were rendered.
#[query]
async fn font_files(cx: &Cx) -> Vec<FontFile> {
    let sources = sources(cx, fonts::source_paths().collect()).await;
    if cx
        .input(Settings)
        .is_some_and(|settings| settings.whole_fonts)
    {
        return fonts::whole(sources);
    }
    let pages = cx.get(Pages).await;
    let pages = pages.values().cloned().map(PageCharacters);
    let mut characters = Characters::default();
    // `SiteReport` has the error of a page that panics.
    for page in cx.try_all(pages).await.into_iter().flatten() {
        characters.merge(&page);
    }
    let (sheet, script) = (cx.get(Sheet).await, cx.get(Script).await);
    let sheet = sheet.as_ref().as_ref().map_or("", String::as_str);
    characters.add_generated(sheet, script.text.as_deref().unwrap_or_default());
    fonts::cut(&characters, sources)
}

/// The characters that a page sets in each face.
#[query]
async fn page_characters(cx: &Cx, page: Page) -> Characters {
    let page = cx.get(page).await;
    Characters::of_page(page.text.as_deref().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::site::{
        SiteSettings,
        testing::{TestSite, settings},
    };

    const NOTE: &str = "content/notes/Projects/Engine.md";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_character_changes_the_fonts_that_set_it() {
        let site = TestSite::fixture();
        let before = site.get(FontFiles).await;
        let text = site.io().text(NOTE);
        site.save(NOTE, format!("{text}\n\nThe same letters.\n"));
        assert_eq!(site.get(FontFiles).await, before);

        site.save(NOTE, format!("{text}\n\nẞomething new.\n"));
        let after = site.get(FontFiles).await;
        let name = |font: &FontFile| {
            let name = font.path.file_name().unwrap().to_string_lossy();
            name.split('.').next().unwrap().to_string()
        };
        let changed: Vec<_> = (before.iter().zip(&after))
            .filter(|(before, after)| before != after)
            .map(|(_, after)| name(after))
            .collect();
        assert_eq!(
            changed,
            ["source-serif-4", "source-serif-4-italic", "figtree"]
        );
        let sheet = site.get(Stylesheet).await.text.unwrap();
        for font in &after {
            assert!(sheet.contains(&format!("url(/{})", font.path.display())));
        }
        assert!(sheet.ends_with(&site.get(Sheet).await.unwrap()));
    }

    /// Otherwise every edit would wait for all pages to be rendered.
    #[tokio::test(flavor = "multi_thread")]
    async fn whole_fonts_do_not_depend_on_the_pages() {
        let settings = SiteSettings {
            whole_fonts: true,
            ..settings(true)
        };
        let site = TestSite::with(Arc::clone(TestSite::fixture().io()), settings);
        let sheet = site.get(Stylesheet).await.text.unwrap();
        assert!(sheet.contains(".ttf) format('truetype')"));
        assert!(site.ran().of::<Page>().is_empty());
    }
}
