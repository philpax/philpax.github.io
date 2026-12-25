//! The stylesheet and the script that every page loads.

use std::path::Path;

use paxsite_engine::{Cx, Level, Query};

use super::{
    files::Text,
    inputs::{Dir, EntryKind},
    outputs::{Output, Part, Rank, Rendered, TextOutput},
};
use crate::{
    diagnostics::Diagnostic,
    js,
    layout::{SCRIPTS, STYLES},
    route::Asset,
    styles,
};

/// The stylesheet without its fonts' rules, or what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Sheet;

impl Query for Sheet {
    type Output = Result<String, Diagnostic>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let sources = read(&cx, STYLES, ".css").await?;
        styles::bundle(&sources.into_iter().collect())
    }
}

/// The script.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Script;

impl Query for Script {
    type Output = Rendered;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let sources = read(&cx, SCRIPTS, ".js").await;
        sources.and_then(|sources| js::bundle(&sources)).into()
    }
}

/// The files of both.
pub fn part() -> Part {
    let mut bundles = Part::default();
    for (asset, bundle) in [
        (Asset::Stylesheet, TextOutput::Stylesheet),
        (Asset::Script, TextOutput::Script),
    ] {
        bundles.add(asset.output(), Rank::Own, Output::Text(bundle), None);
    }
    bundles
}

// --- Private implementation details ---

/// The name and the text of each file in a directory whose name ends in `extension`.
async fn read<Q: Query>(
    cx: &Cx<Q>,
    directory: &str,
    extension: &str,
) -> Result<Vec<(String, String)>, Diagnostic> {
    let entries = cx.input(Dir(directory.into())).unwrap_or_default();
    let is_wanted = |(name, kind): &(&String, &EntryKind)| {
        **kind == EntryKind::File && name.ends_with(extension)
    };
    let names: Vec<_> = entries
        .iter()
        .filter(is_wanted)
        .map(|(name, _)| name)
        .collect();
    let path = |name: &String| Path::new(directory).join(name);
    let texts = cx.all(names.iter().map(|name| Text(path(name)))).await;
    let texts = names.into_iter().zip(texts);
    texts
        .map(|(name, text)| match &*text {
            Ok(text) => Ok((name.clone(), text.clone())),
            Err(error) => Err(Diagnostic::error(path(name), error)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    const SITE: &str = "assets/styles/site.css";

    #[tokio::test(flavor = "multi_thread")]
    async fn the_sheet_follows_its_files() {
        let site = TestSite::fixture();
        let before = site.get(Sheet).await.unwrap();
        site.ran();
        site.save("content/blog/first-post/index.md", "Not a style.");
        assert_eq!(site.get(Sheet).await.unwrap(), before);
        assert_eq!(site.ran().names(), [""; 0]);

        let source = site.io().text(SITE);
        site.save(SITE, format!("@import './new.css';\n{source}"));
        let error = site.get(Sheet).await.unwrap_err();
        assert!(error.to_string().contains("new.css"), "{error}");
        site.save("assets/styles/new.css", ".new { color: red; }");
        assert!(site.get(Sheet).await.unwrap().contains(".new{color:red}"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_script_follows_its_files() {
        let site = TestSite::fixture();
        site.save("assets/scripts/website.js", "window.changed = true;");
        let script = site.get(Script).await.text.unwrap();
        assert!(script.contains("window.changed="), "{script}");

        site.save("assets/scripts/new.js", "window.added = true;");
        site.save("assets/scripts/new.test.cjs", "window.tested = true;");
        let script = site.get(Script).await.text.unwrap();
        assert!(script.contains("window.added="), "{script}");
        assert!(!script.contains("tested"), "{script}");
    }
}
