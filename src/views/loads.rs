//! The files that a browser loads for a page.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use paxhtml::Element;

use crate::site::paths::output_path;

/// The files of the site that a browser loads for a page in `directory`, by their paths in the
/// output. What the page only links to isn't among them.
pub fn loads_of(page: &Element, directory: &Path) -> BTreeSet<PathBuf> {
    let mut files = BTreeSet::new();
    add(page, directory, &mut files);
    files
}

// --- Private implementation details ---

fn add(element: &Element, directory: &Path, files: &mut BTreeSet<PathBuf>) {
    let children = match element {
        Element::Tag {
            name,
            attributes,
            children,
            ..
        } => {
            // Of links, only that to the stylesheet is followed. The page has it as `<link>`.
            let is_loaded = |key: &str| match key {
                "src" | "poster" => true,
                "href" => name == "link",
                _ => false,
            };
            let loaded = attributes
                .iter()
                .filter(|attribute| is_loaded(&attribute.key));
            for url in loaded.filter_map(|attribute| attribute.value_as_str()) {
                let is_elsewhere = url.contains("://") || url.starts_with("data:");
                let path = url.split(['?', '#']).next().unwrap_or_default();
                if !is_elsewhere && !path.is_empty() && !path.ends_with('/') {
                    files.extend(output_path(path, directory));
                }
            }
            children
        }
        Element::Fragment { children } => children,
        Element::Empty | Element::Text { .. } | Element::Raw { .. } => return,
    };
    for child in children {
        add(child, directory, files);
    }
}

#[cfg(test)]
mod tests {
    use paxhtml::bumpalo::Bump;

    use super::*;

    #[test]
    fn files_are_found_wherever_they_are_loaded() {
        let bump = &Bump::new();
        let html = r#"<div><a href="/blog/wide.png"><img src="./a%20b.png" alt="c.png" /></a>
            <video poster="../x&y.jpg"></video><script src="/scripts.js?v=1"></script>
            <link href="/styles.css" /><link href="/blog/" /><link href="at://a/b" />
            <img src="https://example.com/no.png" /><img src="data:image/png;base64,a.b" />
            <p><img src="../../../../top.txt" /></p></div>"#;
        let element = paxhtml::parse_html(bump, html).unwrap();
        let expected = [
            "blog/post/a b.png",
            "blog/x&y.jpg",
            "scripts.js",
            "styles.css",
            // A browser goes no higher than the root.
            "top.txt",
        ];
        let files = loads_of(&element, Path::new("blog/post"));
        assert_eq!(files, BTreeSet::from(expected.map(PathBuf::from)));
    }
}
