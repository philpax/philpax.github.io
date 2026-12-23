//! What the graph is given: which files there are and when they changed, but not what is in
//! them. That keeps both starting and editing quick, and a query reads the file it needs.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Utc};
use paxsite_engine::{Edit, Engine, Input};

use super::{files::KnownFiles, io::Io};

/// The entries of a directory, given from the site root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Dir(pub PathBuf);

impl Input for Dir {
    type Value = BTreeMap<String, EntryKind>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
}

/// Tells one state of a file from another, given its path from the site root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stamp(pub PathBuf);

impl Input for Stamp {
    type Value = FileStamp;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    pub modified: SystemTime,
    /// How often the file has been reported as changed since the site was first scanned.
    pub reports: u64,
}

/// The commit that is checked out, which dates the site. Not set outside a repository.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Head;

impl Input for Head {
    type Value = HeadCommit;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadCommit {
    pub id: String,
    pub time: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Settings;

impl Input for Settings {
    type Value = SiteSettings;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SiteSettings {
    /// Whether drafts are part of the site.
    pub drafts: bool,
    /// The time to give as the site's if it isn't in a repository.
    pub started: DateTime<Utc>,
}

/// What was found out about files in earlier runs, so that hundreds of megabytes of media need
/// not be read again. Set once, after the first scan.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HashIndex;

impl Input for HashIndex {
    type Value = KnownFiles;
}

/// The directories that the site is made from.
pub const ROOTS: &[&str] = &[
    "content",
    "static",
    "assets/baked",
    "assets/styles",
    "assets/scripts",
    "assets/source",
];

/// Whether a path is one that the site is made from. Editors leave files of their own beside
/// the ones being edited, and an interrupted write can leave part of one.
pub fn is_source(path: &Path) -> bool {
    if !ROOTS.iter().any(|root| path.starts_with(root)) {
        return false;
    }
    let is_temporary = |name: &str| {
        name.ends_with('~')
            || name.starts_with(".#")
            || name == "4913"
            || [".swp", ".swo", ".swx", ".tmp"]
                .iter()
                .any(|extension| name.ends_with(extension))
    };
    path.iter()
        .all(|part| part.to_str().is_some_and(|name| !is_temporary(name)))
}

/// Sets the inputs for the file or directory at `path`, for everything in it, and for the
/// directory it is in. `engine` holds them as they were.
pub fn rescan(engine: &Engine, io: &dyn Io, path: &Path, edit: &mut Edit) {
    if !is_source(path) {
        return;
    }
    let path = outermost_change(engine, io, path);
    match list(io, path) {
        Some(entries) => rescan_directory(engine, io, path, entries, edit),
        None => {
            forget_directory(engine, path, edit);
            rescan_file(io, path, edit);
        }
    }
    if let Some(parent) = path.parent().filter(|parent| is_source(parent)) {
        match list(io, parent) {
            Some(entries) => edit.set(Dir(parent.to_path_buf()), entries),
            None => edit.remove(Dir(parent.to_path_buf())),
        }
    }
}

// --- Private implementation details ---

type Entries = BTreeMap<String, EntryKind>;

/// The outermost directory around `path` that has come or gone, or `path` if none has. A file
/// can be reported without the new directory it is in.
fn outermost_change<'a>(engine: &Engine, io: &dyn Io, path: &'a Path) -> &'a Path {
    let mut path = path;
    while let Some(parent) = path.parent().filter(|parent| is_source(parent)) {
        let known = engine.input(&Dir(parent.to_path_buf())).is_some();
        if known && io.list(parent).is_ok() {
            break;
        }
        path = parent;
    }
    path
}

/// The entries of a directory that are part of the site, or `None` if it isn't there.
fn list(io: &dyn Io, directory: &Path) -> Option<Entries> {
    let entries = io.list(directory).ok()?;
    Some(
        entries
            .into_iter()
            .filter(|(name, _)| is_source(&directory.join(name)))
            .collect(),
    )
}

fn rescan_directory(engine: &Engine, io: &dyn Io, path: &Path, entries: Entries, edit: &mut Edit) {
    edit.remove(Stamp(path.to_path_buf()));
    if let Some(before) = engine.input(&Dir(path.to_path_buf())) {
        for name in before.keys().filter(|name| !entries.contains_key(*name)) {
            let gone = path.join(name);
            forget_directory(engine, &gone, edit);
            edit.remove(Stamp(gone));
        }
    }
    for (name, kind) in &entries {
        let path = path.join(name);
        match kind {
            EntryKind::File => {
                forget_directory(engine, &path, edit);
                rescan_file(io, &path, edit);
            }
            EntryKind::Directory => {
                let entries = list(io, &path).unwrap_or_default();
                rescan_directory(engine, io, &path, entries, edit);
            }
        }
    }
    edit.set(Dir(path.to_path_buf()), entries);
}

fn rescan_file(io: &dyn Io, path: &Path, edit: &mut Edit) {
    let state = io.stamp(path).ok();
    edit.update(Stamp(path.to_path_buf()), move |before| {
        state.map(|(size, modified)| FileStamp {
            size,
            modified,
            reports: before.map_or(0, |before| before.reports + 1),
        })
    });
}

/// Unsets the inputs for everything that was in a directory, if there was one at `path`.
fn forget_directory(engine: &Engine, path: &Path, edit: &mut Edit) {
    let Some(entries) = engine.input(&Dir(path.to_path_buf())) else {
        return;
    };
    for (name, kind) in entries.iter() {
        let path = path.join(name);
        match kind {
            EntryKind::File => edit.remove(Stamp(path)),
            EntryKind::Directory => forget_directory(engine, &path, edit),
        }
    }
    edit.remove(Dir(path.to_path_buf()));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::site::testing::TestSite;

    fn names(site: &TestSite, directory: &str) -> Option<Vec<String>> {
        let entries = site.engine().input(&Dir(directory.into()))?;
        Some(entries.keys().cloned().collect())
    }

    fn stamp(site: &TestSite, file: &str) -> Option<FileStamp> {
        site.engine().input(&Stamp(file.into())).map(|stamp| *stamp)
    }

    #[test]
    fn scanning_finds_files_and_leaves_out_temporary_ones() {
        let site = TestSite::of(&[
            ("content/notes/A.md", "a"),
            ("content/notes/A.md~", ""),
            ("content/notes/.A.md.swp", ""),
            ("content/notes/.#A.md", ""),
            ("content/notes/4913", ""),
            ("content/notes/post.json.1-2.tmp", ""),
            ("static/CNAME", "example.com"),
            ("src/main.rs", ""),
            ("assets/source/fonts/a.ttf", ""),
        ]);
        assert_eq!(names(&site, "content/notes").unwrap(), ["A.md"]);
        assert_eq!(names(&site, "assets/source").unwrap(), ["fonts"]);
        assert_eq!(names(&site, "src"), None);
        assert_eq!(stamp(&site, "static/CNAME").unwrap().size, 11);
        assert_eq!(stamp(&site, "content/notes/A.md~"), None);
    }

    #[test]
    fn a_reported_file_has_changed_even_if_it_looks_the_same() {
        let site = TestSite::of(&[("content/a.md", "one"), ("content/b.md", "one")]);
        let before = site.engine().revision();
        assert!(site.rescan(["content/a.md".into()]) > before);
        assert_eq!(stamp(&site, "content/a.md").unwrap().reports, 1);
        assert_eq!(stamp(&site, "content/b.md").unwrap().reports, 0);
        // Not a part of the site.
        let before = site.engine().revision();
        assert_eq!(site.rescan(["src/main.rs".into()]), before);
    }

    #[test]
    fn directories_come_and_go_with_what_is_in_them() {
        let site = TestSite::of(&[("content/notes/A.md", "a")]);
        site.io().write("content/notes/B/C/deep.md", "deep");
        site.rescan(["content/notes/B".into()]);
        assert_eq!(names(&site, "content/notes").unwrap(), ["A.md", "B"]);
        assert_eq!(names(&site, "content/notes/B/C").unwrap(), ["deep.md"]);
        assert!(stamp(&site, "content/notes/B/C/deep.md").is_some());

        site.io().remove("content/notes/B/C/deep.md");
        site.rescan(["content/notes/B".into()]);
        assert_eq!(names(&site, "content/notes").unwrap(), ["A.md"]);
        assert_eq!(names(&site, "content/notes/B"), None);
        assert_eq!(names(&site, "content/notes/B/C"), None);
        assert_eq!(stamp(&site, "content/notes/B/C/deep.md"), None);
    }

    #[test]
    fn directories_come_and_go_when_only_a_file_is_reported() {
        let site = TestSite::of(&[("content/notes/A.md", "a")]);
        site.io().write("content/notes/B/C/one.md", "one");
        site.io().write("content/notes/B/C/two.md", "two");
        site.rescan(["content/notes/B/C/two.md".into()]);
        assert_eq!(names(&site, "content/notes").unwrap(), ["A.md", "B"]);
        assert_eq!(names(&site, "content/notes/B").unwrap(), ["C"]);
        assert!(stamp(&site, "content/notes/B/C/one.md").is_some());

        site.io().remove("content/notes/B/C/one.md");
        site.io().remove("content/notes/B/C/two.md");
        site.rescan(["content/notes/B/C/two.md".into()]);
        assert_eq!(names(&site, "content/notes").unwrap(), ["A.md"]);
        assert_eq!(names(&site, "content/notes/B"), None);
        assert_eq!(names(&site, "content/notes/B/C"), None);
        assert_eq!(stamp(&site, "content/notes/B/C/one.md"), None);
    }

    #[test]
    fn a_file_can_take_the_place_of_a_directory() {
        let site = TestSite::of(&[("static/a/b.txt", "b"), ("static/c", "c")]);
        site.io().remove("static/a/b.txt");
        site.io().write("static/a", "a");
        site.io().remove("static/c");
        site.io().write("static/c/d.txt", "d");
        // Only the directory they are in is reported.
        site.rescan(["static".into()]);
        assert_eq!(names(&site, "static/a"), None);
        assert_eq!(stamp(&site, "static/a/b.txt"), None);
        assert!(stamp(&site, "static/a").is_some());
        assert_eq!(stamp(&site, "static/c"), None);
        assert_eq!(names(&site, "static/c").unwrap(), ["d.txt"]);
        assert_eq!(
            site.engine().input(&Dir("static".into())),
            Some(Arc::new(BTreeMap::from([
                ("a".to_string(), EntryKind::File),
                ("c".to_string(), EntryKind::Directory),
            ])))
        );
    }
}
