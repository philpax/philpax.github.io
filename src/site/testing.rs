//! A site in memory, so that many can be tested side by side.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{Cursor, ErrorKind, Result},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use paxsite_content::{
    CONTENT_DIR,
    bluesky::{PostUrl, archive_path, parse_archive},
};
use paxsite_engine::{AnyQuery, Limits, Query, Revision};

use super::{
    FileState, Io, Scanner, Site, SiteReport, SiteSettings, documents::DocumentFile,
    inputs::is_source, io::Readable,
};
use crate::{
    diagnostics::Diagnostic,
    git::{FileDates, HeadCommit},
    markdown::Reference,
};

/// A site whose files are in memory. Everything else about it is real.
pub struct TestSite {
    site: Site,
    scanner: Mutex<Scanner>,
    io: Arc<Memory>,
    ran: Arc<Mutex<Vec<Box<dyn AnyQuery>>>>,
}

/// Queries that have run. They are asked for by their types, so that a test which expects one not
/// to run doesn't go on to look for a name that no query has any more.
pub struct Ran(Vec<Box<dyn AnyQuery>>);

impl Ran {
    pub fn of<Q: Query>(&self) -> Vec<&Q> {
        let queries = self.0.iter().map(|query| &**query as &dyn Any);
        queries.filter_map(|query| query.downcast_ref()).collect()
    }

    /// All of them as text, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.0.iter().map(|query| format!("{query:?}")).collect();
        names.sort();
        names
    }
}

impl std::ops::Deref for TestSite {
    type Target = Site;
    fn deref(&self) -> &Site {
        &self.site
    }
}

impl TestSite {
    /// A site with the given files, by path from its root.
    pub fn of(files: &[(&str, &str)]) -> Self {
        let io = Memory::default();
        for (path, contents) in files {
            io.write(path, contents);
        }
        Self::with(Arc::new(io), settings(true))
    }

    /// The site in `tests/fixture/`, committed at the start of 2025.
    pub fn fixture() -> Self {
        Self::with(Arc::new(Memory::fixture()), settings(true))
    }

    /// Writes one file and tells the site.
    pub fn save(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) {
        self.io.write(&path, contents);
        self.rescan([path.as_ref().to_path_buf()]);
    }

    pub fn with(io: Arc<Memory>, settings: SiteSettings) -> Self {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&ran);
        let (site, scanner) = Site::scan(
            Arc::clone(&io) as Arc<dyn Io>,
            settings,
            Limits::all_cores(),
            move |query| log.lock().unwrap().push(query.boxed()),
        );
        Self {
            site,
            scanner: Mutex::new(scanner),
            io,
            ran,
        }
    }

    pub fn rescan(&self, paths: impl IntoIterator<Item = PathBuf>) -> Revision {
        self.scanner.lock().unwrap().rescan(paths)
    }

    pub fn rescan_head(&self) -> Revision {
        self.scanner.lock().unwrap().rescan_head()
    }

    pub async fn fetch_posts(&mut self) -> Vec<Diagnostic> {
        let scanner = self.scanner.get_mut().unwrap();
        self.site.fetch_posts(scanner).await.unwrap()
    }

    /// A query's value.
    pub async fn get<Q: Query<Output: Clone>>(&self, query: Q) -> Q::Output {
        match self.engine().get(query).await {
            Ok(value) => (*value).clone(),
            Err(panicked) => panic!("{panicked}"),
        }
    }

    /// The queries that have run since this was last called.
    pub fn ran(&self) -> Ran {
        Ran(std::mem::take(&mut *self.ran.lock().unwrap()))
    }

    pub fn io(&self) -> &Arc<Memory> {
        &self.io
    }
}

/// Makes one change to the fixture, and gives what is wrong with it then.
pub async fn errors_after(change: impl FnOnce(&TestSite)) -> Vec<String> {
    let site = TestSite::fixture();
    assert_eq!(report(&site).await, [""; 0]);
    change(&site);
    report(&site).await
}

/// What is wrong with a site, apart from the one thing that is with the fixture on purpose.
pub async fn report(site: &TestSite) -> Vec<String> {
    let found = site.get(SiteReport).await;
    let mut found: Vec<_> = found.iter().map(Diagnostic::to_string).collect();
    found.retain(|found| !found.contains("unsupported language 'pug'"));
    found
}

pub fn document(path: &str) -> DocumentFile {
    DocumentFile::at(Path::new(path)).unwrap()
}

/// The file of a post from a day in January 2025, with `more` in its frontmatter.
pub fn post(title: &str, day: u32, more: &str) -> String {
    format!("+++\ntitle = \"{title}\"\ndatetime = 2025-01-{day:02}T00:00:00Z\n{more}\n+++\nText.")
}

pub fn settings(drafts: bool) -> SiteSettings {
    SiteSettings {
        drafts,
        started: DateTime::UNIX_EPOCH,
    }
}

/// Files, and what a repository would say about them.
#[derive(Default)]
pub struct Memory(Mutex<State>);

#[derive(Default, Clone)]
struct State {
    files: BTreeMap<PathBuf, (Arc<[u8]>, FileState)>,
    /// The directories that can't be read, nor anything in them.
    locked: BTreeSet<PathBuf>,
    /// Raised by each write, for its time.
    clock: u64,
    dates: HashMap<PathBuf, FileDates>,
    /// The dates as of each commit, by its id.
    commits: HashMap<String, HashMap<PathBuf, FileDates>>,
    head: Option<HeadCommit>,
    is_git_broken: bool,
    /// The posts there are to fetch, as their archives, by URL.
    posts: HashMap<String, String>,
}

impl State {
    fn file(&self, path: &Path) -> Result<&(Arc<[u8]>, FileState)> {
        let file = self.files.get(path).ok_or(ErrorKind::NotFound)?;
        match self.is_locked(path) {
            true => Err(ErrorKind::PermissionDenied.into()),
            false => Ok(file),
        }
    }

    fn is_locked(&self, path: &Path) -> bool {
        path.ancestors().any(|above| self.locked.contains(above))
    }
}

impl Memory {
    /// The files of `tests/fixture/`, and what it takes from the site itself.
    pub fn fixture() -> Self {
        let memory = Self::default();
        for (from, path) in paxsite_testing::fixture() {
            memory.load(&from, path);
        }
        memory.commit(0);
        memory
    }

    /// Adds a file on disk, or everything in a directory.
    fn load(&self, from: &Path, to: &Path) {
        if from.is_dir() {
            for entry in std::fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                self.load(&entry.path(), &to.join(entry.file_name()));
            }
        } else if is_source(to) {
            self.write(to, std::fs::read(from).unwrap());
        }
    }

    /// The contents of every file.
    pub fn files(&self) -> BTreeMap<PathBuf, Arc<[u8]>> {
        let state = self.0.lock().unwrap();
        let files = state.files.iter();
        files
            .map(|(path, (contents, _))| (path.clone(), Arc::clone(contents)))
            .collect()
    }

    pub fn text(&self, path: impl AsRef<Path>) -> String {
        let contents = self.read(path.as_ref()).unwrap();
        String::from_utf8(contents).unwrap()
    }

    pub fn write(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) {
        // From June 2025, which is after every commit.
        let clock = 1_748_736_000 + self.0.lock().unwrap().clock;
        let time = DateTime::from_timestamp_secs(clock as i64).unwrap();
        self.write_at(path, contents, time);
    }

    /// Like [`Self::write`], at a given time.
    pub fn write_at(
        &self,
        path: impl AsRef<Path>,
        contents: impl AsRef<[u8]>,
        time: DateTime<Utc>,
    ) {
        let mut state = self.0.lock().unwrap();
        state.clock += 1;
        let contents: Arc<[u8]> = Arc::from(contents.as_ref());
        let file = FileState {
            size: contents.len() as u64,
            modified: time,
            changed: (state.clock as i64, 0),
            number: 0,
        };
        state
            .files
            .insert(path.as_ref().to_path_buf(), (contents, file));
    }

    pub fn remove(&self, path: impl AsRef<Path>) {
        self.0.lock().unwrap().files.remove(path.as_ref());
    }

    /// Removes a directory and everything in it.
    pub fn remove_all(&self, directory: impl AsRef<Path>) {
        let mut state = self.0.lock().unwrap();
        (state.files).retain(|path, _| !path.starts_with(directory.as_ref()));
    }

    /// Makes a directory impossible to read, or possible again.
    pub fn lock(&self, directory: impl AsRef<Path>, locked: bool) {
        let directory = directory.as_ref().to_path_buf();
        let all = &mut self.0.lock().unwrap().locked;
        match locked {
            true => all.insert(directory),
            false => all.remove(&directory),
        };
    }

    pub fn locked(&self) -> BTreeSet<PathBuf> {
        self.0.lock().unwrap().locked.clone()
    }

    /// Lets the post at `url` be fetched, as the archive `post`.
    pub fn publish_post(&self, url: &str, post: &str) {
        let mut state = self.0.lock().unwrap();
        state.posts.insert(url.to_string(), post.to_string());
    }

    /// Makes every question about a file's commits fail, or none.
    pub fn break_git(&self, broken: bool) {
        self.0.lock().unwrap().is_git_broken = broken;
    }

    /// Commits every file, `days` after the start of 2025.
    pub fn commit(&self, days: i64) {
        let time =
            DateTime::from_timestamp(1_735_689_600, 0).unwrap() + chrono::Days::new(days as u64);
        let mut state = self.0.lock().unwrap();
        let state = &mut *state;
        for path in state.files.keys() {
            let dates = state.dates.entry(path.clone()).or_insert(FileDates {
                first_commit: time,
                last_commit: time,
            });
            dates.last_commit = time;
        }
        let id = format!("commit on day {days}");
        state.commits.insert(id.clone(), state.dates.clone());
        state.head = Some(HeadCommit { id, time });
    }
}

impl Io for Memory {
    fn root(&self) -> &Path {
        Path::new("/nonexistent")
    }

    fn list(&self, directory: &Path) -> Result<Vec<String>> {
        let state = self.0.lock().unwrap();
        let inside = state.files.keys();
        let inside = inside.filter_map(|path| path.strip_prefix(directory).ok()?.iter().next());
        let names: BTreeSet<_> = inside
            .map(|name| name.to_str().unwrap().to_string())
            .collect();
        match names.is_empty() {
            true => Err(ErrorKind::NotFound.into()),
            false if state.is_locked(directory) => Err(ErrorKind::PermissionDenied.into()),
            false => Ok(names.into_iter().collect()),
        }
    }

    fn stamp(&self, file: &Path) -> Result<FileState> {
        let state = self.0.lock().unwrap();
        Ok(state.file(file)?.1)
    }

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>> {
        let state = self.0.lock().unwrap();
        let (contents, _) = state.file(file)?;
        Ok(Box::new(Cursor::new(Arc::clone(contents))))
    }

    fn head(&self) -> Option<HeadCommit> {
        self.0.lock().unwrap().head.clone()
    }

    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        let state = self.0.lock().unwrap();
        anyhow::ensure!(!state.is_git_broken, "Git is broken");
        let commit = state.commits.get(commit);
        Ok(commit.and_then(|dates| dates.get(file)).copied())
    }

    fn archive_post(&self, reference: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        let post = PostUrl::parse(&reference.url)?;
        let path = archive_path(&reference.directory, post);
        let media = |archive: &str| {
            let post = parse_archive(archive, post)?;
            anyhow::Ok(post.media(Path::new(CONTENT_DIR), &reference.directory))
        };
        if let Ok(archive) = self.read(&path) {
            // As on disk, one that is broken or has lost its media can't be used.
            for file in media(&String::from_utf8(archive)?)? {
                self.stamp(&file)?;
            }
            return Ok(vec![]);
        }
        let posts = self.0.lock().unwrap().posts.clone();
        let archive = posts.get(&reference.url).context("nobody posted that")?;
        let mut files = media(archive)?;
        for file in &files {
            self.write(file, "media");
        }
        self.write(&path, archive);
        files.push(path);
        Ok(files)
    }
}
