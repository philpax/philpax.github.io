//! Compares a build of the fixture site with `tests/golden/`.
//!
//! After a change that is meant to alter the output, run the tests with `PAXSITE_BLESS=1` to
//! write the new output there, and review the difference.

#![allow(clippy::disallowed_types)]

mod common;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, Weak},
};

use common::{FixtureSite, files};

struct Built {
    _site: FixtureSite,
    drafts: PathBuf,
    published: PathBuf,
}

impl Built {
    /// Shared between the tests, because building it takes most of their time. It is held weakly so
    /// that the last of them removes its files: a static is never dropped.
    fn get() -> Arc<Self> {
        static BUILT: Mutex<Weak<Built>> = Mutex::new(Weak::new());
        let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
        built.upgrade().unwrap_or_else(|| {
            let site = FixtureSite::new();
            let new = Arc::new(Self {
                drafts: site.build("drafts", &["--drafts"]),
                published: site.build("published", &[]),
                _site: site,
            });
            *built = Arc::downgrade(&new);
            new
        })
    }
}

#[test]
fn texts_match() {
    let site = Built::get();
    let is_text = |path: &String| {
        let extensions = [".html", ".rss", ".xml"];
        extensions.iter().any(|end| path.ends_with(end)) || path == "robots.txt"
    };
    let golden = golden().join("site");
    let paths: Vec<_> = files(&site.drafts).into_iter().filter(is_text).collect();
    if blessing() {
        let _ = std::fs::remove_dir_all(&golden);
    } else {
        assert_eq!(paths, files(&golden));
    }
    for path in paths {
        let built = std::fs::read_to_string(site.drafts.join(&path)).unwrap();
        compare(&golden.join(&path), &built);
    }
}

#[test]
fn file_list_matches() {
    let site = Built::get();
    for (name, directory) in [
        ("files-drafts.txt", &site.drafts),
        ("files-published.txt", &site.published),
    ] {
        let list: String = files(directory)
            .iter()
            .filter(|path| *path != ".paxsite-output")
            .map(|path| format!("{}\n", without_hash(path)))
            .collect();
        compare(&golden().join(name), &list);
    }
}

/// A font's name holds a hash of how it was cut, which changes with the code.
fn without_hash(path: &str) -> String {
    match path
        .strip_prefix("fonts/")
        .map(|font| font.split('.').collect::<Vec<_>>())
    {
        Some(parts) if parts.len() == 3 => format!("fonts/{}.<hash>.{}", parts[0], parts[2]),
        _ => path.to_string(),
    }
}

fn compare(golden: &Path, built: &str) {
    if blessing() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        std::fs::write(golden, built).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(golden).unwrap();
    if let Some((number, (expected, built))) = expected
        .lines()
        .zip(built.lines())
        .enumerate()
        .find(|(_, (expected, built))| expected != built)
    {
        panic!("{golden:?}, line {}:\n- {expected}\n+ {built}", number + 1);
    }
    assert!(expected == built, "{golden:?} differs at its end");
}

fn blessing() -> bool {
    std::env::var_os("PAXSITE_BLESS").is_some()
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}
