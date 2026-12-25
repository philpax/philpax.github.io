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
                let directory = Path::new(STYLES).join(folder);
                let entries = cx.input(Dir(directory)).unwrap_or_default();
                let files = entries
                    .iter()
                    .filter(|(name, kind)| **kind == EntryKind::File && name.ends_with(".css"));
                files
                    .map(|(name, _)| format!("{folder}{name}"))
                    .collect::<Vec<_>>()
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
        let names = js::FILES.map(str::to_string).to_vec();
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

        site.io().remove("assets/scripts/shader.js");
        site.rescan(["assets/scripts/shader.js".into()]);
        let error = Diagnostic::error("assets/scripts/shader.js", "there is no such file");
        assert_eq!(site.get(Script).await, Rendered::failed(error));
    }
}
