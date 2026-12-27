//! The stylesheet and the script that every page loads.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use paxsite_bundle::{scripts, styles};
use paxsite_content::{CONFIG, SectionId, listing};
use paxsite_engine::{Cx, EntryKind, files, query};

use super::outputs::{File, Output, Rendered, TextOutput};
use crate::{
    diagnostics::Diagnostic,
    layout::{SCRIPTS, SECTION_STYLES, STYLES},
    route::Asset,
};

/// The stylesheet without its `@font-face` rules, or `None` if it has errors.
#[query]
pub async fn sheet(cx: &Cx) -> Option<String> {
    let (sources, sections) = futures_util::join!(read(cx, STYLES, ".css"), section_styles(cx));
    let sources = sources?.into_iter().chain(sections?);
    let highlighting = SourceText {
        name: "syntax.css".to_string(),
        text: paxsite_syntax::theme::css(),
    };
    let files = sources.chain([highlighting]);
    let sheet = styles::bundle(&styles::Sources {
        directory: STYLES.into(),
        files: files.map(|source| (source.name, source.text)).collect(),
    });
    sheet.map_err(|error| cx.report(error)).ok()
}

/// The stylesheet of a section, from the site root.
pub fn section_style_path(section: SectionId) -> PathBuf {
    Path::new(SECTION_STYLES)
        .join(section.name)
        .with_extension("css")
}

/// The script that every page loads.
#[query]
pub async fn script(cx: &Cx) -> Rendered {
    let Some(sources) = read(cx, SCRIPTS, ".js").await else {
        return Rendered::default();
    };
    let sources = sources.into_iter().map(|source| (source.name, source.text));
    let script = scripts::bundle(Path::new(SCRIPTS), &sources.collect::<Vec<_>>());
    Rendered {
        text: script.map_err(|error| cx.report(error)).ok(),
        ..Rendered::default()
    }
}

pub fn files() -> [File; 2] {
    let file = |asset: Asset, bundle| File::new(asset.output(), Output::Text(bundle), None);
    [
        file(Asset::Stylesheet, TextOutput::Stylesheet),
        file(Asset::Script, TextOutput::Script),
    ]
}

// --- Private implementation details ---

/// The stylesheets of the sections, each limited to where it applies, and one that imports them
/// all. `None` if any is missing or is that of no section.
async fn section_styles(cx: &Cx) -> Option<Vec<SourceText>> {
    let found = read(cx, SECTION_STYLES, ".css").await?;
    let mut others: BTreeMap<_, _> = found
        .into_iter()
        .map(|file| (file.name, file.text))
        .collect();
    let mut is_complete = true;
    let mut error = |path: PathBuf, error: &str| {
        cx.report(Diagnostic::error(path, error));
        is_complete = false;
    };
    let mut files = Vec::new();
    let mut imports = String::new();
    for (index, section) in CONFIG.sections().enumerate() {
        let name = format!("{}.css", section.name);
        let Some(text) = others.remove(&name) else {
            error(section_style_path(section), "there is no such file");
            continue;
        };
        // A page outside the sections looks like the first, but for what the tokens say.
        let root = if index == 0 { ":where(:root), " } else { "" };
        let name_only = section.name;
        let scope = format!("{root}[data-section='{name_only}'], [data-to='{name_only}']");
        imports += &format!("@import './{name}';\n");
        files.push(SourceText {
            name: format!("sections/{name}"),
            text: text.replace(":scope", &scope),
        });
    }
    for name in others.keys() {
        let path = Path::new(SECTION_STYLES).join(name);
        error(path, "there is no section of this name");
    }
    files.push(SourceText {
        name: "sections/all.css".to_string(),
        text: imports,
    });
    is_complete.then_some(files)
}

struct SourceText {
    name: String,
    text: String,
}

/// The files in a directory whose names end in `extension`, or `None` if any can't be read.
async fn read(cx: &Cx, directory: &str, extension: &str) -> Option<Vec<SourceText>> {
    let entries = cx.get(listing(directory)).await;
    let is_wanted = |(name, kind): &(&String, &EntryKind)| {
        **kind == EntryKind::File && name.ends_with(extension)
    };
    let names = entries.iter().filter(is_wanted).map(|(name, _)| name);
    let path = |name: &String| Path::new(directory).join(name);
    let texts = cx
        .all(names.clone().map(|name| files::text(path(name))))
        .await;
    let sources = names.zip(texts).map(|(name, text)| match &*text {
        Ok(text) => Some(SourceText {
            name: name.clone(),
            text: text.clone(),
        }),
        Err(error) => {
            cx.report(Diagnostic::error(path(name), error.to_string()));
            None
        }
    });
    // All are looked at, so that each error is reported.
    sources.collect::<Vec<_>>().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::{TestSite, errors_after, problems};

    const SITE: &str = "assets/styles/site.css";

    #[tokio::test(flavor = "multi_thread")]
    async fn the_sheet_follows_its_files() {
        let site = TestSite::fixture();
        let before = site.get(sheet()).await.unwrap();
        site.ran();
        site.save("content/blog/first-post/index.md", "Not a style.");
        assert_eq!(site.get(sheet()).await.unwrap(), before);
        assert_eq!(site.ran().names(), [""; 0]);

        let source = site.files().text(SITE);
        site.save(SITE, format!("@import './new.css';\n{source}"));
        assert_eq!(site.get(sheet()).await, None);
        let errors = problems(&site, sheet()).await;
        assert!(errors[0].contains("new.css"), "{errors:?}");
        site.save("assets/styles/new.css", ".new { color: red; }");
        assert!(site.get(sheet()).await.unwrap().contains(".new{color:red}"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_script_follows_its_files() {
        let site = TestSite::fixture();
        site.save("assets/scripts/website.js", "window.changed = true;");
        let bundle = site.get(script()).await.text.unwrap();
        assert!(bundle.contains("window.changed="), "{bundle}");

        site.save("assets/scripts/new.js", "window.added = true;");
        site.save("assets/scripts/new.test.cjs", "window.tested = true;");
        let bundle = site.get(script()).await.text.unwrap();
        assert!(bundle.contains("window.added="), "{bundle}");
        assert!(!bundle.contains("tested"), "{bundle}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_section_has_a_stylesheet_and_nothing_else_has() {
        let errors = errors_after(|site| {
            site.remove("assets/styles/sections/tags.css");
            site.save("assets/styles/sections/gone.css", "");
        });
        assert_eq!(
            errors.await,
            [
                "error: assets/styles/sections/gone.css: there is no section of this name",
                "error: assets/styles/sections/tags.css: there is no such file",
            ]
        );
    }
}
