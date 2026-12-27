//! The addresses that lead elsewhere and have no document.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use paxsite_engine::{Cx, Diagnostic, files, query};

use crate::CONTENT_DIR;

/// The file that lists them, from the site root: `"/old/" = "/new/"`.
pub fn redirects_path() -> PathBuf {
    Path::new(CONTENT_DIR).join("redirects.toml")
}

/// The URLs that redirect, with those of the pages that they lead to.
#[query]
pub async fn redirects(cx: &Cx) -> BTreeMap<String, String> {
    let text = cx.get(files::text(redirects_path())).await;
    let redirects = (text.as_ref().as_ref())
        .map_err(ToString::to_string)
        .and_then(|text| read(text));
    redirects.unwrap_or_else(|error| {
        cx.report(Diagnostic::error(redirects_path(), error));
        BTreeMap::new()
    })
}

// --- Private implementation details ---

fn read(text: &str) -> Result<BTreeMap<String, String>, String> {
    let redirects: BTreeMap<String, String> =
        toml::from_str(text).map_err(|error| error.to_string())?;
    let is_page = |url: &&String| url.starts_with('/') && url.ends_with('/');
    let urls = redirects.iter().flat_map(|(from, to)| [from, to]);
    let wrong = urls.into_iter().find(|url| !is_page(url)).cloned();
    match wrong {
        Some(url) => Err(format!("{url:?} doesn't start and end with a slash")),
        None => Ok(redirects),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestContent;

    #[tokio::test(flavor = "multi_thread")]
    async fn redirects_are_between_pages() {
        let path = "content/redirects.toml";
        let content = TestContent::of(&[(path, "\"/old/\" = \"/\"")]);
        let expected = BTreeMap::from([("/old/".to_string(), "/".to_string())]);
        assert_eq!(content.get(redirects()).await, expected);
        content.save(path, "\"/old\" = \"/\"");
        assert_eq!(
            content.problems(redirects()).await,
            ["error: content/redirects.toml: \"/old\" doesn't start and end with a slash"]
        );
    }
}
