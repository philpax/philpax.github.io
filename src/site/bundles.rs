//! The stylesheet and the script that every page loads.

use std::path::Path;

use paxsite_bundle::{scripts, styles};
use paxsite_content::listing;
use paxsite_engine::{Cx, EntryKind, files, query};

use super::outputs::{File, Output, Rendered, TextOutput};
use crate::{
    diagnostics::Diagnostic,
    layout::{SCRIPTS, STYLES},
    route::Asset,
};

/// The stylesheet without its `@font-face` rules, or `None` if it has errors.
#[query]
pub async fn sheet(cx: &Cx) -> Option<String> {
    let sources = read(cx, STYLES, ".css").await?;
    let files = sources.into_iter().map(|source| (source.name, source.text));
    let highlighting = ("syntax.css".to_string(), paxsite_syntax::theme::css());
    let sheet = styles::bundle(&styles::Sources {
        directory: STYLES.into(),
        files: files.chain([highlighting]).collect(),
    });
    sheet.map_err(|error| cx.report(error)).ok()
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
    use crate::site::tests::{TestSite, problems};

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
}
