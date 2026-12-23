//! What `paxsite build` does to its output directory, with the real binary.

mod common;

use std::{collections::BTreeMap, path::Path, time::SystemTime};

use common::{FixtureSite, files};

/// Each file's contents, and when it was written.
fn read(directory: &Path) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
    let read = |path: String| {
        let full = directory.join(&path);
        let written = full.metadata().unwrap().modified().unwrap();
        (path, (std::fs::read(full).unwrap(), written))
    };
    files(directory).into_iter().map(read).collect()
}

#[test]
fn builds_are_reproducible() {
    let site = FixtureSite::new();
    let one = read(&site.build("one", &[]));
    // Nothing that the first build kept can help the second.
    std::fs::remove_dir_all(site.root().join(".cache")).unwrap();
    let two = read(&site.build("two", &[]));
    assert!(one.len() > 50);
    assert!(one.keys().eq(two.keys()));
    for (path, (contents, _)) in &one {
        assert!(*contents == two[path].0, "{path} differs");
    }
}

#[test]
fn a_build_writes_what_changed_and_deletes_the_rest() {
    let site = FixtureSite::new();
    let out = site.build("out", &[]);
    let before = read(&out);
    site.build("out", &[]);
    assert!(before == read(&out), "a second build wrote something");

    std::fs::remove_dir_all(site.root().join("content/notes/Loose")).unwrap();
    let tagged = site.root().join("content/updates/small-news/index.md");
    let text = std::fs::read_to_string(&tagged).unwrap();
    std::fs::write(&tagged, text + "\n\nMore news.\n").unwrap();
    site.build("out", &[]);
    let after = read(&out);
    assert!(before.contains_key("notes/loose/untitled-thing/index.html"));
    assert!(!out.join("notes/loose").exists());
    assert!(before["updates/small-news/index.html"] != after["updates/small-news/index.html"]);
    assert!(before["credits/index.html"] == after["credits/index.html"]);
}

#[test]
fn errors_exit_1_and_leave_output_untouched() {
    let site = FixtureSite::new();
    let out = site.build("out", &[]);
    let before = read(&out);

    let write = |path: &str, text: &str| std::fs::write(site.root().join(path), text).unwrap();
    write("content/updates/small-news/index.md", "No frontmatter.");
    write("content/notes/New.md", "[gone](Gone.md)\n\n<!-- more -->\n");
    write("assets/scripts/website.js", "let a = ;");
    let build = site.run(&["build", "--out", out.to_str().unwrap()]);
    let check = site.run(&["check"]);
    for output in [build, check] {
        assert_eq!(output.status.code(), Some(1));
        let errors = String::from_utf8(output.stderr).unwrap();
        for error in [
            "error: content/updates/small-news/index.md: \
             invalid markdown file: missing front matter\n",
            "error: content/notes/New.md: broken .md link 'Gone.md'\n",
            "error: assets/scripts/website.js: line 1, column 9: ",
            "Error: the site has 3 errors\n",
        ] {
            assert!(errors.contains(error), "no {error:?} in:\n{errors}");
        }
    }
    assert!(before == read(&out));
}
