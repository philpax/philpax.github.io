//! The fonts, and the stylesheet with the rules for them.

use futures_util::future::join_all;
use paxsite_engine::{Cx, files::sources, query};

use super::{
    bundles::{script, sheet},
    context::settings,
    outputs::{File, Output, Page, Rendered},
    pages::pages,
};
use crate::{
    diagnostics::Diagnostic,
    fonts::{self, Characters, Font, FontFile},
};

/// The files of the fonts that the stylesheet names.
#[query]
pub async fn fonts(cx: &Cx) -> Vec<File> {
    let fonts = cx.get(font_files()).await;
    let file = |font: &FontFile| {
        let made = Output::Made(font.font.make.clone());
        File::new(&font.path, made, Some(&font.font.source()))
    };
    fonts.iter().map(file).collect()
}

/// The stylesheet that every page loads: the rules for its fonts, and then the [`sheet`].
#[query]
pub async fn stylesheet(cx: &Cx) -> Rendered {
    let fonts = cx.get(font_files()).await;
    let sheet = cx.get(sheet()).await;
    let with_fonts = |sheet: &String| {
        [&fonts::rules(&fonts), sheet]
            .map(String::as_str)
            .join("\n")
    };
    Rendered {
        text: sheet.as_ref().as_ref().map(with_fonts),
    }
}

// --- Private implementation details ---

/// The fonts of the stylesheet with their names, which take making them to know.
#[query]
async fn font_files(cx: &Cx) -> Vec<FontFile> {
    let fonts = cx.get(needed_fonts()).await;
    let files = fonts.iter().map(async |font| {
        let made = cx.make(font.make.clone()).await?;
        let contents = cx.blocking(move || std::fs::read(made.path)).await?;
        anyhow::Ok(font.clone().file(&contents))
    });
    let mut named = Vec::new();
    for (font, file) in fonts.iter().zip(join_all(files).await) {
        match file {
            Ok(file) => named.push(file),
            Err(error) => cx.report(Diagnostic::error(font.source(), format!("{error:#}"))),
        }
    }
    named
}

/// A build cuts the fonts to the characters that the pages set in them. The server uses whole ones,
/// or no page could be shown after an edit before all were rendered.
#[query]
async fn needed_fonts(cx: &Cx) -> Vec<Font> {
    let sources = sources(cx, fonts::source_paths()).await;
    if settings(cx).whole_fonts {
        return fonts::whole(sources);
    }
    let pages = cx.get(pages()).await;
    let pages = pages.values().filter_map(File::as_page).cloned();
    let mut characters = Characters::default();
    // `site` has the error of a page that panics.
    for page in cx
        .try_all(pages.map(page_characters))
        .await
        .into_iter()
        .flatten()
    {
        characters.merge(&page);
    }
    let (sheet, script) = (cx.get(sheet()).await, cx.get(script()).await);
    characters.add_generated(
        sheet.as_deref().unwrap_or_default(),
        script.text.as_deref().unwrap_or_default(),
    );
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
        context::Settings,
        tests::{TestSite, settings},
    };

    const NOTE: &str = "content/notes/Projects/Engine.md";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_character_changes_the_fonts_that_set_it() {
        let settings = Settings {
            whole_fonts: false,
            ..settings()
        };
        let site = TestSite::with(Arc::clone(TestSite::fixture().files()), settings);
        let before = site.get(font_files()).await;
        let text = site.files().text(NOTE);
        site.save(NOTE, format!("{text}\n\nThe same letters.\n"));
        assert_eq!(site.get(font_files()).await, before);

        site.save(NOTE, format!("{text}\n\nẞomething new.\n"));
        let after = site.get(font_files()).await;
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
        let with_fonts = site.get(stylesheet()).await.text.unwrap();
        for font in &after {
            assert!(with_fonts.contains(&format!("url(/{})", font.path.display())));
        }
        assert!(with_fonts.ends_with(&site.get(sheet()).await.unwrap()));
    }

    /// Otherwise every edit would wait for all pages to be rendered.
    #[tokio::test(flavor = "multi_thread")]
    async fn whole_fonts_do_not_depend_on_the_pages() {
        let site = TestSite::fixture();
        assert!(settings().whole_fonts);
        let sheet = site.get(stylesheet()).await.text.unwrap();
        assert!(sheet.contains(".ttf) format('truetype')"));
        assert!(site.ran().of::<Page>().is_empty());
    }
}
