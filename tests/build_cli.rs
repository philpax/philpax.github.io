//! What `paxsite build` does to its output directory, with the real binary.
//!
//! Each of these builds the fixture site, some of them several times. Only the one that keeps a
//! broken site from being published runs every time. After a change to how the site is built or
//! written, run the others too:
//!
//! ```sh
//! cargo test --test build_cli -- --include-ignored
//! ```

mod common;

use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, SystemTime},
};

use common::{FixtureSite, files};

/// The contents and the time of each file.
fn read(directory: &Path) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
    let read = |path: String| {
        let full = directory.join(&path);
        let written = full.metadata().unwrap().modified().unwrap();
        (path, (std::fs::read(full).unwrap(), written))
    };
    files(directory).into_iter().map(read).collect()
}

#[test]
#[ignore = "slow: see the top of this file"]
fn builds_are_reproducible() {
    let site = FixtureSite::new();
    let one = read(&site.build("one", &[]));
    // Without the cache of the first build.
    std::fs::remove_dir_all(site.root().join(".cache")).unwrap();
    let two = read(&site.build("two", &[]));
    assert!(one.len() > 50);
    assert!(one.keys().eq(two.keys()));
    for (path, (contents, _)) in &one {
        assert!(*contents == two[path].0, "{path} differs");
    }
}

#[test]
#[ignore = "slow: see the top of this file"]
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

#[test]
#[ignore = "slow: see the top of this file"]
fn a_post_that_cannot_be_fetched_fails_the_build() {
    let site = FixtureSite::new();
    let out = site.build("out", &[]);
    let before = read(&out);
    let post = "https://bsky.app/profile/example.test/post/3unreachable";
    let note = format!("Text.\n\n<!-- more -->\n\n<BlueskyPost post=\"{post}\" />\n");
    std::fs::write(site.root().join("content/notes/New.md"), note).unwrap();
    let output = site.run(&["build", "--out", out.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("error: content/notes/New.md: "), "{errors}");
    assert!(errors.contains(post), "{errors}");
    assert!(before == read(&out));
}

#[test]
#[ignore = "slow: see the top of this file"]
fn a_build_remembers_hashes_and_deletes_old_artifacts() {
    let site = FixtureSite::new();
    let out = site.build("out", &[]);
    let icons = site.root().join(".cache/artifacts/icon");
    let write = |name: &str, days: u64| {
        let path = icons.join(name);
        let written = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        let file = std::fs::File::create(&path).unwrap();
        file.set_modified(written).unwrap();
        path
    };
    let (unused, recent) = (write("unused.png", 90), write("recent.png", 1));
    site.build("out", &[]);
    assert!(!unused.exists() && recent.exists());

    // A remembered hash is trusted until the file itself is read.
    let hashes = site.root().join(".cache/hashes.json");
    let read = std::fs::read(&hashes).unwrap();
    let mut known: serde_json::Value = serde_json::from_slice(&read).unwrap();
    let hash = &mut known["assets/source/icon.png"]["hash"];
    assert_eq!(hash.as_str().unwrap().len(), 64);
    *hash = "0".repeat(64).into();
    std::fs::write(&hashes, known.to_string()).unwrap();
    let output = site.run(&["build", "--out", out.to_str().unwrap()]);
    let errors = String::from_utf8(output.stderr).unwrap();
    let error = "\"assets/source/icon.png\" changed while it was in use";
    assert!(errors.contains(error), "{errors}");
}

/// The check can't find these, since only making the files does.
#[test]
#[ignore = "slow: see the top of this file"]
fn every_output_that_cannot_be_made_is_reported() {
    let site = FixtureSite::new();
    let out = site.build("out", &[]);
    let before = read(&out);
    let images = [
        "content/blog/first-post/wide.png",
        "content/notes/Postcards/tall.png",
    ];
    for image in images {
        let path = site.root().join(image);
        let bytes = std::fs::read(&path).unwrap();
        // The size in its header is still there, so it still gets previews.
        std::fs::write(&path, &bytes[..bytes.len() - 20]).unwrap();
    }
    assert!(site.run(&["check"]).status.success());
    let output = site.run(&["build", "--out", out.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8(output.stderr).unwrap();
    for made in [
        "blog/first-post/wide_small.png",
        "notes/postcards/tall_small.png",
    ] {
        let error = format!("error: failed to make {made}: ");
        assert!(errors.contains(&error), "no {error:?} in:\n{errors}");
    }
    assert!(before == read(&out));
}

#[test]
#[ignore = "slow: see the top of this file"]
fn a_cache_that_cannot_be_written_only_slows_the_next_build() {
    let site = FixtureSite::new();
    std::fs::create_dir_all(site.root().join(".cache/hashes.json/in the way")).unwrap();
    let output = site.run(&["build"]);
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{errors}");
    assert!(errors.contains("warning: failed to write"), "{errors}");
}

#[cfg(unix)]
#[test]
#[ignore = "slow: see the top of this file"]
fn a_file_that_cannot_be_read_fails_the_build() {
    use std::os::unix::fs::PermissionsExt as _;

    let site = FixtureSite::new();
    let file = site.root().join("static/secret.txt");
    std::fs::write(&file, "text").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() {
        // Root can read everything.
        return;
    }
    for command in ["check", "build"] {
        let output = site.run(&[command]);
        assert_eq!(output.status.code(), Some(1));
        let errors = String::from_utf8(output.stderr).unwrap();
        let error = "error: static/secret.txt: it can't be read\n";
        assert!(errors.contains(error), "{errors}");
    }
    assert!(!site.root().join("public/index.html").exists());
}
