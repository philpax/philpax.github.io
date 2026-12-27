//! The fonts, and the stylesheet with the rules for them.

use futures_util::future::join_all;
use paxsite_engine::{Cx, Diagnostic, files::sources, query};
use paxsite_fonts::{self as fonts, Characters, Families, Font, FontFile};

use super::{
    bundles::{script, sheet},
    context::Fonts as FontSettings,
    layout::STYLES,
    outputs::{File, Output, Page, Rendered},
    pages::{pages, rendered_page},
    paths::OutputPath,
    route::Asset,
};
use crate::gardens;

/// The files of the fonts that the stylesheet names.
#[query]
pub async fn fonts(cx: &Cx) -> Vec<File> {
    let fonts = cx.get(font_files()).await;
    let file = |font: &FontFile| {
        let made = Output::Made(font.font.make.clone());
        File::new(OutputPath::at(&font.url), made, Some(&font.font.source()))
    };
    fonts.iter().map(file).collect()
}

/// The stylesheet that every page loads: the rules for its fonts, and then the [`sheet`].
#[query]
pub async fn stylesheet(cx: &Cx) -> Rendered {
    let fonts = cx.get(font_files()).await;
    let sheet = cx.get(sheet()).await;
    let Some(sheet) = &*sheet else {
        return Rendered::default();
    };
    let fonts_loaded = fonts.iter().map(|font| font.url.clone());
    let gardens = gardens::named_in(sheet).into_iter().map(gardens::url);
    let text = [fonts::rules(&fonts), sheet.clone()].join("\n");
    let loads = fonts_loaded.chain(gardens).map(|url| OutputPath::at(&url));
    Rendered::new(text, loads.collect())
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
    if cx.context::<FontSettings>().are_whole {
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

/// Which elements the stylesheet sets in which family, or `None` if that can't be found out.
#[query]
async fn sheet_families(cx: &Cx) -> Option<Families> {
    let sheet = cx.get(sheet()).await;
    Families::of(Option::as_ref(&sheet)?)
        .map_err(|error| cx.report(Diagnostic::error(STYLES, error.to_string())))
        .ok()
}

/// The characters that a page sets in each family.
#[query]
async fn page_characters(cx: &Cx, page: Page) -> Characters {
    let page = cx.get(rendered_page(page)).await;
    // One that leads to another has no style.
    let has_sheet = page.loads.contains(&Asset::Stylesheet.output());
    let html = page.text.as_deref().filter(|_| has_sheet);
    let families = cx.get(sheet_families()).await;
    match (html, &*families) {
        (Some(html), Some(families)) => Characters::of_page(html, families),
        _ => Characters::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{pages::RenderedPage, tests::TestSite};

    const NOTE: &str = "content/notes/Projects/Engine.md";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_character_changes_the_fonts_that_set_it() {
        let fonts = FontSettings { are_whole: false };
        let site = TestSite::with(TestSite::fixture().files().clone(), true, fonts);
        let before = site.get(font_files()).await;
        let text = site.files().text(NOTE);
        site.save(NOTE, format!("{text}\n\nThe same letters.\n"));
        assert_eq!(site.get(font_files()).await, before);

        site.save(NOTE, format!("{text}\n\nẞomething new.\n"));
        let after = site.get(font_files()).await;
        let name = |font: &FontFile| {
            let name = font.url.strip_prefix("/fonts/").unwrap();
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
            assert!(with_fonts.contains(&format!("url({})", font.url)));
        }
        assert!(with_fonts.ends_with(&site.get(sheet()).await.unwrap()));
    }

    /// Otherwise every edit would wait for all pages to be rendered.
    #[tokio::test(flavor = "multi_thread")]
    async fn whole_fonts_do_not_depend_on_the_pages() {
        let fonts = FontSettings { are_whole: true };
        let site = TestSite::with(TestSite::fixture().files().clone(), true, fonts);
        let sheet = site.get(stylesheet()).await.text.unwrap();
        assert!(sheet.contains(".ttf) format('truetype')"));
        assert!(site.ran().of::<RenderedPage>().is_empty());
    }
}
