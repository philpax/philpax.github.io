//! What the graph is given: which files there are and when they changed, but not what is in
//! them. That keeps both starting and editing quick, and a query reads the file it needs.

use std::{
    collections::BTreeMap,
    io::ErrorKind,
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
    /// How often the file has been reported as changed. 0 only if it was there when the site was
    /// first scanned, and has been left alone since.
    pub reports: u64,
}

/// The directories that are there and can't be read, with the reason. Not set if there are none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Unreadable;

impl Input for Unreadable {
    type Value = BTreeMap<PathBuf, String>;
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

/// Looks at files and directories, and sets the inputs that follow from them.
pub struct Scan<'a> {
    /// Holds the inputs as they were.
    pub engine: &'a Engine,
    pub io: &'a dyn Io,
    pub edit: &'a mut Edit,
    /// Whether the site has been scanned before, so that a file which wasn't there has been
    /// reported.
    pub again: bool,
}

impl Scan<'_> {
    /// Sets the inputs for the file or directory at `path`, for everything in it, and for the
    /// directory it is in. Anything else that has come or gone beside it is looked at too, so
    /// that a listing never names what the inputs don't have, or the reverse.
    pub fn path(&mut self, path: &Path) {
        if !is_source(path) {
            // One that holds some of the roots, such as `assets`.
            for root in ROOTS.iter().map(Path::new) {
                if root.starts_with(path) {
                    self.path(root);
                }
            }
            return;
        }
        let path = self.outermost_change(path);
        match self.list(path) {
            Some(entries) => self.directory(path, entries),
            None => self.file(path),
        }
        if let Some(parent) = path.parent().filter(|parent| is_source(parent)) {
            match self.list(parent) {
                Some(entries) => {
                    let before = self.engine.input(&Dir(parent.to_path_buf()));
                    let before = before.unwrap_or_default();
                    let is_new = |name: &str, kind| {
                        before.get(name) != Some(&kind) && parent.join(name) != path
                    };
                    self.entries(parent, entries, is_new);
                }
                None => self.forget(parent),
            }
        }
    }

    // --- Private implementation details ---

    /// The outermost directory around `path` that has come or gone, or `path` if none has. A
    /// file can be reported without the new directory it is in.
    fn outermost_change<'p>(&self, path: &'p Path) -> &'p Path {
        let mut path = path;
        while let Some(parent) = path.parent().filter(|parent| is_source(parent)) {
            let known = self.engine.input(&Dir(parent.to_path_buf())).is_some();
            if known && self.io.list(parent).is_ok() {
                break;
            }
            path = parent;
        }
        path
    }

    /// The entries of a directory that are part of the site, or `None` if it isn't there or
    /// can't be read.
    fn list(&mut self, directory: &Path) -> Option<Entries> {
        let (entries, error) = match self.io.list(directory) {
            Ok(entries) => {
                let mut entries: Entries = entries.into_iter().collect();
                entries.retain(|name, _| is_source(&directory.join(name)));
                (Some(entries), None)
            }
            Err(error) => {
                let absent = [ErrorKind::NotFound, ErrorKind::NotADirectory];
                let error = (!absent.contains(&error.kind())).then(|| error.to_string());
                (None, error)
            }
        };
        let directory = directory.to_path_buf();
        self.edit.update(Unreadable, move |before| {
            let mut all = before.cloned().unwrap_or_default();
            all.remove(&directory);
            all.extend(error.map(|error| (directory, error)));
            (!all.is_empty()).then_some(all)
        });
        entries
    }

    fn directory(&mut self, path: &Path, entries: Entries) {
        self.edit.remove(Stamp(path.to_path_buf()));
        self.entries(path, entries, |_, _| true);
    }

    /// Sets a directory's listing, forgets what is no longer in it, and looks at those of its
    /// entries that are `chosen`.
    fn entries(
        &mut self,
        directory: &Path,
        entries: Entries,
        chosen: impl Fn(&str, EntryKind) -> bool,
    ) {
        if let Some(before) = self.engine.input(&Dir(directory.to_path_buf())) {
            for name in before.keys().filter(|name| !entries.contains_key(*name)) {
                self.forget(&directory.join(name));
            }
        }
        for (name, kind) in entries.iter().filter(|(name, kind)| chosen(name, **kind)) {
            let path = directory.join(name);
            match kind {
                EntryKind::File => self.file(&path),
                EntryKind::Directory => {
                    let entries = self.list(&path).unwrap_or_default();
                    self.directory(&path, entries);
                }
            }
        }
        self.edit.set(Dir(directory.to_path_buf()), entries);
    }

    fn file(&mut self, path: &Path) {
        self.forget_entries(path);
        let state = self.io.stamp(path).ok();
        let first = u64::from(self.again);
        self.edit.update(Stamp(path.to_path_buf()), move |before| {
            state.map(|(size, modified)| FileStamp {
                size,
                modified,
                reports: before.map_or(first, |before| before.reports + 1),
            })
        });
    }

    /// Unsets the inputs for what was at `path`.
    fn forget(&mut self, path: &Path) {
        self.forget_entries(path);
        self.edit.remove(Stamp(path.to_path_buf()));
        let path = path.to_path_buf();
        self.edit.update(Unreadable, move |before| {
            let mut all = before?.clone();
            all.retain(|directory, _| !directory.starts_with(&path));
            (!all.is_empty()).then_some(all)
        });
    }

    /// Unsets the inputs for everything that was in a directory, if there was one at `path`.
    fn forget_entries(&mut self, path: &Path) {
        let Some(entries) = self.engine.input(&Dir(path.to_path_buf())) else {
            return;
        };
        for (name, kind) in entries.iter() {
            let path = path.join(name);
            match kind {
                EntryKind::File => self.edit.remove(Stamp(path)),
                EntryKind::Directory => self.forget_entries(&path),
            }
        }
        self.edit.remove(Dir(path.to_path_buf()));
    }
}

type Entries = BTreeMap<String, EntryKind>;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use paxsite_engine::Limits;

    use super::*;
    use crate::{
        site::{
            Disk, Site,
            testing::{TestSite, settings},
        },
        test_dir::TestDir,
    };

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
    fn a_file_that_leaves_and_returns_has_changed() {
        let site = TestSite::of(&[("content/a.md", "one"), ("content/b.md", "one")]);
        let (path, before) = ("content/a.md", stamp(&site, "content/a.md").unwrap());
        site.io().remove(path);
        site.rescan([path.into()]);
        site.io().write_at(path, "two", before.modified);
        site.rescan([path.into()]);
        assert_ne!(stamp(&site, path).unwrap(), before);
    }

    /// Nothing says what is in it, which is not the same as nothing being there.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_directory_is_noted_until_it_can_be_read_or_goes() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = TestDir::new("unreadable");
        let locked = directory.path().join("content/locked");
        std::fs::create_dir_all(&locked).unwrap();
        let allow = |mode| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(0);
        if std::fs::read_dir(&locked).is_ok() {
            // Nothing is closed to root.
            return;
        }
        let root = directory.path().to_path_buf();
        let io = Arc::new(Disk { root: root.clone() });
        let site = Site::scan(io, &root, settings(true), Limits::all_cores(), |_| {});
        let unreadable = || site.engine().input(&Unreadable).map(|all| all.len());
        assert_eq!(unreadable(), Some(1));
        allow(0o755);
        site.rescan(["content/locked".into()]);
        assert_eq!(unreadable(), None);

        allow(0);
        site.rescan(["content/locked".into()]);
        assert_eq!(unreadable(), Some(1));
        allow(0o755);
        std::fs::remove_dir(&locked).unwrap();
        site.rescan(["content/locked".into()]);
        assert_eq!(unreadable(), None);
    }

    #[test]
    fn a_directory_above_some_roots_can_be_reported() {
        let site = TestSite::of(&[("content/a.md", "one")]);
        site.io().write("assets/scripts/a.js", "");
        site.rescan(["assets".into()]);
        assert!(stamp(&site, "assets/scripts/a.js").is_some());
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

    /// A path's listing, and the size and time of its file.
    type State = (PathBuf, Option<Arc<Entries>>, Option<(u64, SystemTime)>);

    /// What the inputs hold for every path that the test below could have made.
    fn inputs(site: &Site) -> Vec<State> {
        let mut paths = vec![PathBuf::from("content")];
        let mut deepest = paths.clone();
        for _ in 0..DEPTH {
            let entries = deepest
                .iter()
                .flat_map(|path| NAMES.map(|name| path.join(name)));
            deepest = entries.collect();
            paths.extend(deepest.clone());
        }
        let engine = site.engine();
        let state = |path: PathBuf| {
            let stamp = engine.input(&Stamp(path.clone()));
            let stamp = stamp.map(|stamp| (stamp.size, stamp.modified));
            (path.clone(), engine.input(&Dir(path)), stamp)
        };
        paths.into_iter().map(state).collect()
    }

    const NAMES: [&str; 2] = ["a", "b.md"];
    const DEPTH: usize = 3;

    /// Changes a directory at random, and reports the changes late, in batches of any size, or
    /// not at all and then everything. Either way the inputs end up as a fresh scan has them.
    #[test]
    fn rescans_end_up_the_same_as_a_fresh_scan() {
        for seed in 1..=300 {
            for overflow in [false, true] {
                random_changes(seed, overflow);
            }
        }
    }

    fn random_changes(seed: u64, overflow: bool) {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut random = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let directory = TestDir::new("rescan");
        let root = directory.path();
        std::fs::create_dir(root.join("content")).unwrap();
        let scan = || {
            let io = Arc::new(Disk { root: root.into() });
            Site::scan(io, root, settings(true), Limits::all_cores(), |_| {})
        };
        let site = scan();

        let mut unreported: Vec<PathBuf> = Vec::new();
        for _ in 0..40 {
            let mut path = PathBuf::from("content");
            for _ in 0..=random(DEPTH) {
                path.push(NAMES[random(NAMES.len())]);
            }
            let full = root.join(&path);
            let has_place = full.parent().unwrap().is_dir();
            match random(4) {
                0 | 1 if has_place && !full.is_dir() => {
                    std::fs::write(&full, "x".repeat(random(5))).unwrap();
                    unreported.push(path);
                }
                2 if has_place && !full.exists() => {
                    std::fs::create_dir(&full).unwrap();
                    unreported.push(path);
                }
                3 if full.exists() => {
                    remove(root, &path, &mut unreported);
                }
                _ => {}
            }
            if random(3) == 0 {
                let batch = random(unreported.len() + 1);
                site.rescan(unreported.drain(..batch));
            }
        }
        match overflow {
            true => site.rescan(ROOTS.iter().map(PathBuf::from)),
            false => site.rescan(unreported),
        };
        assert_eq!(
            inputs(&site),
            inputs(&scan()),
            "seed {seed}, overflow {overflow}"
        );
    }

    /// Removes what is at a path from the inside out, as a file watcher sees it.
    fn remove(root: &Path, path: &Path, removed: &mut Vec<PathBuf>) {
        let full = root.join(path);
        if full.is_dir() {
            for entry in std::fs::read_dir(&full).unwrap() {
                remove(root, &path.join(entry.unwrap().file_name()), removed);
            }
            std::fs::remove_dir(&full).unwrap();
        } else {
            std::fs::remove_file(&full).unwrap();
        }
        removed.push(path.to_path_buf());
    }
}
