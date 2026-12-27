//! What the development server needs to know of a page.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use paxsite_engine::{Cx, files::file_hash, query, sha256};

use crate::site::{
    File, Output, OutputPath, Page, Rendered, TextOutput, outputs, pages, rendered_page,
    rendered_text,
};

/// A page as the server has it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServedPage {
    /// `false` if this is the page that says there is none.
    pub is_there: bool,
    /// The document that the page shows, if any.
    pub source: Option<PathBuf>,
    pub rendered: Arc<Rendered>,
    /// The files that a browser loads for it, each with its [`file_version`].
    pub files: BTreeMap<OutputPath, Option<String>>,
}

/// The page at a path, or the one that says there is none.
#[query]
pub async fn served(cx: &Cx, path: OutputPath) -> ServedPage {
    let pages = cx.get(pages()).await;
    let page = pages.get(&path).and_then(File::as_page).cloned();
    let is_there = page.is_some();
    let source = match &page {
        Some(Page::Document(file)) => Some(file.path().to_path_buf()),
        _ => None,
    };
    let rendered = cx.get(rendered_page(page.unwrap_or(Page::NotFound))).await;
    ServedPage {
        is_there,
        source,
        files: versions(cx, &rendered.loads).await,
        rendered: Arc::clone(&rendered),
    }
}

/// Tells one version of a file in the output from another. For the stylesheet, that includes the
/// files that it loads. `None` if the file has errors, and empty if there is no such file.
#[query]
pub async fn file_version(cx: &Cx, path: OutputPath) -> Option<String> {
    let outputs = cx.get(outputs()).await;
    Some(match outputs.get(&path) {
        Some(Output::File(source)) => {
            Result::clone(&*cx.get(file_hash(source)).await).unwrap_or_default()
        }
        Some(Output::Made(artifact)) => artifact.hash().unwrap_or_default(),
        Some(Output::Text(text @ (TextOutput::Stylesheet | TextOutput::Script))) => {
            let rendered = cx.get(rendered_text(text.clone())).await;
            let text = rendered.text.as_ref()?;
            let files = versions(cx, &rendered.loads).await;
            let files = files.into_values().map(Option::unwrap_or_default);
            version(text, files)
        }
        // Pages and feeds are only linked to.
        Some(Output::Text(_)) | None => String::new(),
    })
}

/// The version of a text, given those of the files that it loads.
pub fn version(text: &str, files: impl IntoIterator<Item = String>) -> String {
    let mut parts = vec![sha256(text.as_bytes())];
    parts.extend(files);
    sha256(parts.join(" ").as_bytes())[..16].to_string()
}

// --- Private implementation details ---

async fn versions(cx: &Cx, files: &BTreeSet<OutputPath>) -> BTreeMap<OutputPath, Option<String>> {
    let versions = cx.all(files.iter().map(file_version)).await;
    let versions = versions.iter().map(|version| Option::clone(version));
    files.iter().cloned().zip(versions).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::TestSite;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_page_changes_once_it_is_there() {
        let site = TestSite::fixture();
        let new = async || site.get(served(OutputPath::at("/notes/new/"))).await;
        let before = new().await;
        assert!(!before.is_there && before.rendered.text.is_some());
        site.save("content/notes/New.md", "Text.\n\n<!-- more -->\n");
        let after = new().await;
        assert!(after.is_there && after.rendered != before.rendered);
    }
}
