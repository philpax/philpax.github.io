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
        let names: Vec<String> = styles::FOLDERS
            .iter()
            .flat_map(|folder| {
                let names = files(&cx, &Path::new(STYLES).join(folder), ".css");
                names.into_iter().map(move |name| format!("{folder}{name}"))
            })
            .collect();
        let sources = read(&cx, STYLES, names).await?;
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
        let names = files(&cx, Path::new(SCRIPTS), ".js");
        let sources = read(&cx, SCRIPTS, names).await;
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

/// The names of the files in a directory that end in `extension`.
fn files<Q: Query>(cx: &Cx<Q>, directory: &Path, extension: &str) -> Vec<String> {
    let entries = cx.input(Dir(directory.into())).unwrap_or_default();
    let files = entries.iter().filter(|(_, kind)| **kind == EntryKind::File);
    let names = files.map(|(name, _)| name);
    names
        .filter(|name| name.ends_with(extension))
        .cloned()
        .collect()
}

/// The text of each of the files `names` in a directory, with its name.
async fn read<Q: Query>(
    cx: &Cx<Q>,
    directory: &str,
    names: Vec<String>,
) -> Result<Vec<(String, String)>, Diagnostic> {
    let path = |name: &String| Path::new(directory).join(name);
    let texts = cx.all(names.iter().map(|name| Text(path(name))));
    let mut files = Vec::new();
    for (name, text) in names.iter().zip(texts.await) {
        match &*text {
            Ok(text) => files.push((name.clone(), text.clone())),
            Err(error) => return Err(Diagnostic::error(path(name), error)),
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    const SITE: &str = "assets/styles/site/site.css";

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
        site.save("assets/styles/site/new.css", ".new { color: red; }");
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
