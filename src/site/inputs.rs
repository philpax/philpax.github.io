//! What the graph is given: which files there are and when they changed, but not what is in
//! them. That keeps both starting and editing quick, and a query reads the file it needs.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use paxsite_engine::{Edit, Engine, Input};
use serde::{Deserialize, Serialize};

use super::{files::KnownFiles, io::Io};
use crate::gardens;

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
    pub file: FileState,
    /// How often the file has been reported as changed. 0 only if it was there when the site was
    /// first scanned, and has been left alone since.
    pub reports: u64,
}

/// What the file system says of a file, without opening it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub modified: DateTime<Utc>,
    /// When anything about the file last changed, in seconds and nanoseconds, and its number on
    /// the disk. One file can be given the size and the time of another, but not these. Zero
    /// where the system doesn't have them.
    pub changed: (i64, i64),
    pub number: u64,
}

/// What is there and can't be read, with the reason: directories, and links that lead nowhere.
/// Not set if there is none.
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
    // The library's own tools, tests and dependencies are no part of the site.
    if let Ok(inside) = path.strip_prefix(gardens::LIBRARY)
        && !inside.as_os_str().is_empty()
        && !["src", "figures"]
            .iter()
            .any(|used| inside.starts_with(used))
    {
        return false;
    }
    let is_temporary = |name: &str| {
        name.ends_with('~')
            || name.starts_with(".#")
            || (name.starts_with('#') && name.ends_with('#'))
            || name == "4913"
            || [".swp", ".swo", ".swx", ".tmp"]
                .iter()
                .any(|extension| name.ends_with(extension))
    };
    path.iter()
        .all(|part| part.to_str().is_some_and(|name| !is_temporary(name)))
}

/// Whether a change at a path can concern the site: at that of a source, or of a directory with
/// some in it, such as `assets`.
pub fn concerns_sources(path: &Path) -> bool {
    is_source(path) || ROOTS.iter().any(|root| Path::new(root).starts_with(path))
}

/// Looks at `paths`, and at everything in those that are directories, and sets the inputs to
/// what is there now. `again` is whether the site has been scanned before, so that a file which
/// wasn't there has been reported. Two calls at once could each miss what the other found, which
/// is why there is only one [`super::Scanner`].
///
/// The inputs always describe one whole tree: each entry of a listing has an input of its own,
/// and nothing else has one. So each path is read once, and what was read replaces everything
/// there was at that path, whatever else happens to it meanwhile. That is reported in its turn.
pub fn rescan(
    engine: &Engine,
    io: &dyn Io,
    paths: impl IntoIterator<Item = PathBuf>,
    again: bool,
    edit: &mut Edit,
) {
    let mut is_known = HashMap::new();
    let mut changed = BTreeSet::new();
    for path in paths {
        if is_source(&path) {
            changed.insert(outermost_change(engine, io, &path, &mut is_known));
        } else {
            // One that holds some of the roots, such as `assets`.
            let roots = ROOTS.iter().map(PathBuf::from);
            changed.extend(roots.filter(|root| root.starts_with(&path)));
        }
    }

    let mut found = Found::default();
    let mut listings = BTreeMap::new();
    let mut unreadable = engine.input(&Unreadable).unwrap_or_default();
    for path in &changed {
        if path
            .ancestors()
            .skip(1)
            .any(|above| changed.contains(above))
        {
            continue;
        }
        let kind = found.look(io, path);
        forget(engine, path, &found, edit);
        Arc::make_mut(&mut unreadable).retain(|directory, _| !directory.starts_with(path));
        if let Some((parent, name)) = place(path) {
            let listing = listings.entry(parent.to_path_buf()).or_insert_with(|| {
                let before = engine.input(&Dir(parent.to_path_buf()));
                before.map_or_else(Entries::new, |before| Entries::clone(&before))
            });
            match kind {
                Some(kind) => listing.insert(name.to_string(), kind),
                None => listing.remove(name),
            };
        }
    }

    Arc::make_mut(&mut unreadable).extend(found.unreadable);
    edit.update(Unreadable, move |_| {
        (!unreadable.is_empty()).then(|| BTreeMap::clone(&unreadable))
    });
    for (path, entries) in found.directories.into_iter().chain(listings) {
        edit.set(Dir(path), entries);
    }
    let first = u64::from(again);
    for (path, file) in found.files {
        edit.update(Stamp(path), move |before| {
            Some(FileStamp {
                file,
                reports: before.map_or(first, |before| before.reports + 1),
            })
        });
    }
}

// --- Private implementation details ---

type Entries = BTreeMap<String, EntryKind>;

/// What there is at the paths that were looked at.
#[derive(Default)]
struct Found {
    files: BTreeMap<PathBuf, FileState>,
    /// Those that can't be read are here too, as if they were empty.
    directories: BTreeMap<PathBuf, Entries>,
    unreadable: BTreeMap<PathBuf, String>,
}

impl Found {
    /// Adds what is at `path` and in it, if there is anything.
    fn look(&mut self, io: &dyn Io, path: &Path) -> Option<EntryKind> {
        let entries = match io.list(path) {
            Ok(entries) => entries,
            Err(error) if is_absence(&error) => {
                let path = path.to_path_buf();
                return match io.stamp(&path) {
                    Ok(file) => {
                        self.files.insert(path, file);
                        Some(EntryKind::File)
                    }
                    Err(error) => {
                        if !is_absence(&error) {
                            self.unreadable.insert(path, error.to_string());
                        }
                        None
                    }
                };
            }
            Err(error) => {
                self.unreadable
                    .insert(path.to_path_buf(), error.to_string());
                vec![]
            }
        };
        let mut listing = Entries::new();
        for name in entries {
            let path = path.join(&name);
            if is_source(&path)
                && let Some(kind) = self.look(io, &path)
            {
                listing.insert(name, kind);
            }
        }
        self.directories.insert(path.to_path_buf(), listing);
        Some(EntryKind::Directory)
    }
}

/// Whether an error says that there is nothing at a path, or no directory.
fn is_absence(error: &std::io::Error) -> bool {
    [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&error.kind())
}

/// The outermost directory around `path` that has come or gone, or that could not be read before,
/// or `path` if there is none. A file can be reported without the new directory it is in.
fn outermost_change(
    engine: &Engine,
    io: &dyn Io,
    path: &Path,
    is_known: &mut HashMap<PathBuf, bool>,
) -> PathBuf {
    let mut path = path;
    while let Some((parent, _)) = place(path) {
        let is_known = is_known.entry(parent.to_path_buf()).or_insert_with(|| {
            let unreadable = engine.input(&Unreadable).unwrap_or_default();
            let mut unreadable = unreadable.keys();
            // The entries of a directory can be what can't be read, while their names can.
            let was_read = !unreadable.any(|path| path == parent || path.parent() == Some(parent));
            engine.input(&Dir(parent.to_path_buf())).is_some()
                && was_read
                && io.list(parent).is_ok()
        });
        if *is_known {
            break;
        }
        path = parent;
    }
    path.to_path_buf()
}

/// The directory that lists `path`, and its name there. A root is in no listing.
fn place(path: &Path) -> Option<(&Path, &str)> {
    let parent = path.parent().filter(|parent| is_source(parent))?;
    Some((parent, path.file_name()?.to_str()?))
}

/// Unsets the inputs for what was at `path`, apart from what has been `found` there again.
fn forget(engine: &Engine, path: &Path, found: &Found, edit: &mut Edit) {
    if !found.files.contains_key(path) {
        edit.remove(Stamp(path.to_path_buf()));
    }
    let Some(entries) = engine.input(&Dir(path.to_path_buf())) else {
        return;
    };
    for name in entries.keys() {
        forget(engine, &path.join(name), found, edit);
    }
    if !found.directories.contains_key(path) {
        edit.remove(Dir(path.to_path_buf()));
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_types)]
mod tests {
    use std::{io::Result, sync::Mutex};

    use paxsite_content::FileDates;
    use paxsite_engine::Limits;

    use super::*;
    use crate::{
        resolved::Reference,
        site::{
            Disk, Site,
            io::Readable,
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
            ("content/notes/#A.md#", ""),
            ("content/notes/4913", ""),
            ("content/notes/post.json.1-2.tmp", ""),
            ("static/CNAME", "example.com"),
            ("src/main.rs", ""),
            ("assets/source/fonts/a.ttf", ""),
            ("assets/source/eglantine/src/a.ts", ""),
            ("assets/source/eglantine/node_modules/a/index.js", ""),
        ]);
        assert_eq!(names(&site, "content/notes").unwrap(), ["A.md"]);
        let sources = names(&site, "assets/source").unwrap();
        assert_eq!(sources, ["eglantine", "fonts"]);
        assert_eq!(names(&site, "assets/source/eglantine").unwrap(), ["src"]);
        assert_eq!(names(&site, "src"), None);
        assert_eq!(stamp(&site, "static/CNAME").unwrap().file.size, 11);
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
        site.io().write_at(path, "two", before.file.modified);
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
        let (site, mut scanner) =
            Site::scan(io, &root, settings(true), Limits::all_cores(), |_| {});
        let unreadable = || site.engine().input(&Unreadable).map(|all| all.len());
        assert_eq!(unreadable(), Some(1));
        allow(0o755);
        scanner.rescan(["content/locked".into()]);
        assert_eq!(unreadable(), None);

        // Without permission to read it, or only to look at what is in it.
        for (mode, count) in [(0, 1), (0o444, 3)] {
            std::fs::write(locked.join("old.md"), "").unwrap();
            std::fs::write(locked.join("older.md"), "").unwrap();
            allow(mode);
            scanner.rescan(["content/locked".into()]);
            assert_eq!(unreadable(), Some(count));
            // Only a file in it is reported, and there are others that nobody has heard of.
            allow(0o755);
            std::fs::write(locked.join("new.md"), "").unwrap();
            scanner.rescan(["content/locked/new.md".into()]);
            assert_eq!(unreadable(), None);
            let listing = site.engine().input(&Dir("content/locked".into())).unwrap();
            assert_eq!(listing.len(), 3);
        }

        allow(0);
        scanner.rescan(["content/locked".into()]);
        assert_eq!(unreadable(), Some(1));
        allow(0o755);
        std::fs::remove_dir_all(&locked).unwrap();
        scanner.rescan(["content/locked".into()]);
        assert_eq!(unreadable(), None);
    }

    /// It would otherwise count as gone, and what it was be deleted from the site.
    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_nowhere_is_noted_and_a_name_that_is_not_text_too() {
        use std::os::unix::{ffi::OsStrExt as _, fs::symlink};

        let directory = TestDir::new("links");
        let root = directory.path().to_path_buf();
        std::fs::create_dir_all(root.join("static/names")).unwrap();
        std::fs::write(root.join("elsewhere"), "text").unwrap();
        symlink(root.join("elsewhere"), root.join("static/link")).unwrap();
        // Emacs marks a file that is being edited with one of these.
        symlink("nowhere", root.join("static/.#link")).unwrap();
        let io = Arc::new(Disk { root: root.clone() });
        let (site, mut scanner) =
            Site::scan(io, &root, settings(true), Limits::all_cores(), |_| {});
        let unreadable = || -> Vec<_> {
            let all = site.engine().input(&Unreadable).unwrap_or_default();
            all.keys().map(|path| path.display().to_string()).collect()
        };
        let link = Stamp("static/link".into());
        assert_eq!(unreadable(), [""; 0]);
        assert_eq!(site.engine().input(&link).unwrap().file.size, 4);

        std::fs::remove_file(root.join("elsewhere")).unwrap();
        for path in ["static/link", "static"] {
            scanner.rescan([path.into()]);
            assert_eq!(unreadable(), ["static/link"]);
            assert_eq!(site.engine().input(&link), None);
        }
        std::fs::remove_file(root.join("static/link")).unwrap();
        scanner.rescan(["static/link".into()]);
        assert_eq!(unreadable(), [""; 0]);

        let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
        std::fs::write(root.join("static/names").join(name), "").unwrap();
        scanner.rescan(["static/names".into()]);
        assert_eq!(unreadable(), ["static/names"]);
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

    /// Changes a directory at random, also in the middle of being read, and reports the changes
    /// late, in batches of any size, or not at all and then everything. Once it is left alone,
    /// the inputs end up as a fresh scan has them.
    #[test]
    fn rescans_end_up_the_same_as_a_fresh_scan() {
        for seed in 1..=400 {
            let world = Arc::new(World::new(seed));
            let io = Arc::clone(&world) as Arc<dyn Io>;
            let scan = || {
                let limits = Limits::all_cores();
                Site::scan(
                    Arc::clone(&io),
                    Path::new(""),
                    settings(true),
                    limits,
                    |_| {},
                )
            };
            let (site, mut scanner) = scan();
            for _ in 0..40 {
                world.change();
                let batch = world.with(|state| {
                    let batch = state.random(state.unreported.len() * 2 + 1);
                    let batch = batch.min(state.unreported.len());
                    state.unreported.drain(..batch).collect::<Vec<_>>()
                });
                scanner.rescan(batch);
            }
            world.with(|state| state.is_restless = false);
            match seed % 2 == 0 {
                true => scanner.rescan(ROOTS.iter().map(PathBuf::from)),
                false => scanner.rescan(world.with(|state| std::mem::take(&mut state.unreported))),
            };
            assert_eq!(all_inputs(&site), all_inputs(&scan().0), "seed {seed}");
        }
    }

    const NAMES: [&str; 2] = ["a", "b.md"];
    const DEPTH: usize = 3;

    /// Every input there is for a path that a [`World`] can have.
    fn all_inputs(site: &Site) -> Vec<String> {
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
        let mut inputs = vec![format!("{:?}", engine.input(&Unreadable))];
        for path in paths {
            let stamp = engine.input(&Stamp(path.clone()));
            let stamp = stamp.map(|stamp| stamp.file);
            let listing = engine.input(&Dir(path.clone()));
            inputs.push(format!("{path:?}: {stamp:?} {listing:?}"));
        }
        inputs
    }

    /// Files that change by themselves, even while they are being read.
    struct World(Mutex<State>);

    struct State {
        random: u64,
        /// Everything there is. A directory has no size.
        paths: BTreeMap<PathBuf, Option<u64>>,
        locked: BTreeSet<PathBuf>,
        unreported: Vec<PathBuf>,
        is_restless: bool,
    }

    impl World {
        fn new(seed: u64) -> Self {
            Self(Mutex::new(State {
                random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
                paths: BTreeMap::from([("content".into(), None)]),
                locked: BTreeSet::new(),
                unreported: Vec::new(),
                is_restless: true,
            }))
        }

        fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
            f(&mut self.0.lock().unwrap())
        }

        fn change(&self) {
            self.with(State::change);
        }

        /// What is at a path once something may have changed.
        fn at(&self, path: &Path) -> Result<Option<u64>> {
            self.with(|state| {
                if state.is_restless && state.random(6) == 0 {
                    state.change();
                }
                let is_locked = path
                    .ancestors()
                    .skip(1)
                    .any(|above| state.locked.contains(above));
                match state.paths.get(path) {
                    _ if is_locked => Err(ErrorKind::PermissionDenied.into()),
                    Some(size) => Ok(*size),
                    None => Err(ErrorKind::NotFound.into()),
                }
            })
        }
    }

    impl State {
        fn random(&mut self, below: usize) -> usize {
            self.random ^= self.random << 13;
            self.random ^= self.random >> 7;
            self.random ^= self.random << 17;
            (self.random % below as u64) as usize
        }

        fn change(&mut self) {
            let mut path = PathBuf::from("content");
            for _ in 0..=self.random(DEPTH) {
                path.push(NAMES[self.random(NAMES.len())]);
            }
            let is_directory = |path: &Path| self.paths.get(path) == Some(&None);
            let has_place = is_directory(path.parent().unwrap());
            let (is_directory, is_there) = (is_directory(&path), self.paths.contains_key(&path));
            match self.random(6) {
                0 | 1 if has_place && !is_directory => {
                    let size = self.random(5) as u64;
                    self.paths.insert(path.clone(), Some(size));
                }
                2 if has_place && !is_there => {
                    self.paths.insert(path.clone(), None);
                }
                3 | 4 if is_there => {
                    // From the inside out, as a file watcher sees it.
                    let gone = |at: &PathBuf| at.starts_with(&path);
                    let removed = self.paths.keys().rev().filter(|at| gone(at)).cloned();
                    self.unreported.extend(removed);
                    self.paths.retain(|at, _| !gone(at));
                    self.locked.retain(|at| !gone(at));
                    return;
                }
                5 if is_directory => {
                    if !self.locked.remove(&path) {
                        self.locked.insert(path.clone());
                    }
                }
                _ => return,
            }
            self.unreported.push(path);
        }
    }

    impl Io for World {
        fn list(&self, directory: &Path) -> Result<Vec<String>> {
            if self.at(directory)?.is_some() {
                return Err(ErrorKind::NotADirectory.into());
            }
            self.with(|state| {
                if state.locked.contains(directory) {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                let inside = state.paths.keys();
                let inside = inside.filter(|path| path.parent() == Some(directory));
                let name = |path: &PathBuf| path.file_name().unwrap().to_str().unwrap().into();
                Ok(inside.map(name).collect())
            })
        }

        fn stamp(&self, file: &Path) -> Result<FileState> {
            Ok(FileState {
                size: self.at(file)?.unwrap_or(0),
                modified: DateTime::UNIX_EPOCH,
                changed: (0, 0),
                number: 0,
            })
        }

        fn open(&self, _: &Path) -> Result<Box<dyn Readable>> {
            unreachable!("scanning opens nothing")
        }

        fn head(&self) -> Option<HeadCommit> {
            None
        }

        fn commit_dates(&self, _: &Path, _: &str) -> Option<FileDates> {
            None
        }

        fn archive_post(&self, _: &Reference) -> anyhow::Result<Vec<PathBuf>> {
            Ok(vec![])
        }
    }
}
