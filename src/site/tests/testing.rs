//! A site in memory, so that many can be tested side by side.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{Cursor, ErrorKind, Result},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use paxsite_content::bluesky::{PostUrl, archive_path, parse_archive};
use paxsite_engine::{
    AnyQuery, Disk, Entries, EntryKind, Event, FileState, Limits, LocalDisk, Query, Readable,
    Revision, is_temporary,
};
use paxsite_testing::TestDir;

use super::super::{Outside, RealOutside, Settings, Site, documents::DocumentFile, everything};
use crate::{
    build,
    diagnostics::Diagnostic,
    git::{self, FileDates, HeadCommit},
    markdown::Reference,
};

/// A site whose files are in memory. Everything else about it is real.
pub struct TestSite {
    site: Site,
    files: Arc<Memory>,
    ran: Arc<Mutex<Vec<Box<dyn AnyQuery>>>>,
}

/// Queries that have run. They are asked for by type: by name, a test that expects one not to run
/// would still pass after the query is renamed.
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
        let memory = Memory::default();
        for (path, contents) in files {
            memory.write(path, contents);
        }
        Self::with(Arc::new(memory), settings())
    }

    /// The site in `tests/fixture/`, committed at the start of 2025.
    pub fn fixture() -> Self {
        Self::with(Arc::new(Memory::fixture()), settings())
    }

    pub fn with(files: Arc<Memory>, settings: Settings) -> Self {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&ran);
        let site = Site::new(
            Arc::clone(&files) as Arc<dyn Disk>,
            Arc::clone(&files) as Arc<dyn Outside>,
            settings,
            Limits::all_cores(),
            move |event| {
                if let Event::Starts { query } = event {
                    log.lock().unwrap().push(query.boxed());
                }
            },
        );
        Self { site, files, ran }
    }

    /// The same files, as a site without drafts has them.
    pub fn without_drafts(&self) -> Self {
        let settings = Settings {
            drafts: false,
            ..settings()
        };
        Self::with(Arc::clone(&self.files), settings)
    }

    /// Writes one file and tells the site, also of the directories that are new with it.
    pub fn save(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Revision {
        let paths = self.files.write_new(path, contents);
        self.engine().changed(paths)
    }

    /// Removes a file, or a directory with everything in it, and tells the site.
    pub fn remove(&self, path: impl AsRef<Path>) -> Revision {
        self.engine().changed(self.files.remove(path))
    }

    /// Commits every file (see [`Memory::commit`]), and tells the site.
    pub fn commit(&self, days: i64) -> Revision {
        self.files.commit(days);
        self.changed(git::HEAD)
    }

    pub fn changed(&self, path: impl AsRef<Path>) -> Revision {
        self.engine().changed([path.as_ref().to_path_buf()])
    }

    /// Fetches the posts that have no archive, and gives what went wrong.
    pub async fn fetch_posts(&self) -> Vec<String> {
        let errors = build::fetch_posts(self).await;
        errors.iter().map(ToString::to_string).collect()
    }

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

    pub fn files(&self) -> &Arc<Memory> {
        &self.files
    }
}

/// Makes one change to the fixture, and gives what is wrong with it then.
pub async fn errors_after<T>(change: impl FnOnce(&TestSite) -> T) -> Vec<String> {
    let site = TestSite::fixture();
    assert_eq!(report(&site).await, [""; 0]);
    change(&site);
    report(&site).await
}

/// What is wrong with a site, without the warning that the fixture has on purpose.
pub async fn report(site: &TestSite) -> Vec<String> {
    problems(site, everything()).await
}

/// Like [`report`], but only what concerns one query.
pub async fn problems(site: &TestSite, query: impl Query) -> Vec<String> {
    let found = site.problems(query).await;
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

/// The fonts are whole, which is quicker: they are the same for every test.
pub fn settings() -> Settings {
    Settings {
        drafts: true,
        started: DateTime::UNIX_EPOCH,
        whole_fonts: true,
    }
}

/// A real site, as a build has it.
pub fn on_disk(disk: Arc<LocalDisk>) -> Site {
    let outside = Arc::new(RealOutside(disk.root.clone()));
    let settings = Settings {
        drafts: false,
        whole_fonts: false,
        ..settings()
    };
    Site::new(disk, outside, settings, Limits::all_cores(), |_| {})
}

/// Files, and what a repository and the network would say about them.
pub struct Memory {
    /// Only has what is kept for the next run.
    root: PathBuf,
    state: Mutex<State>,
}

impl Default for Memory {
    fn default() -> Self {
        /// Shared, so that each font is only made once.
        static ROOT: LazyLock<TestDir> = LazyLock::new(|| TestDir::new("memory"));
        Self {
            root: ROOT.path().into(),
            state: Mutex::default(),
        }
    }
}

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
        } else {
            self.write(to, std::fs::read(from).unwrap());
        }
    }

    /// The same files, with a place of their own for what is kept for the next run.
    pub fn apart(self, directory: &TestDir) -> Self {
        Self {
            root: directory.path().into(),
            ..self
        }
    }

    pub fn all(&self) -> BTreeMap<PathBuf, Arc<[u8]>> {
        let state = self.state.lock().unwrap();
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
        let clock = 1_748_736_000 + self.state.lock().unwrap().clock;
        let time = DateTime::from_timestamp_secs(clock as i64).unwrap();
        self.write_at(path, contents, time);
    }

    /// Like [`Self::write`]. Gives everything that is new: the file, and directories above it.
    pub fn write_new(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Vec<PathBuf> {
        let mut above = path.as_ref().ancestors();
        let file = above.next().map(Path::to_path_buf);
        let new = above.take_while(|directory| self.list(directory).is_err());
        let new = file.into_iter().chain(new.map(Path::to_path_buf)).collect();
        self.write(path, contents);
        new
    }

    pub fn write_at(
        &self,
        path: impl AsRef<Path>,
        contents: impl AsRef<[u8]>,
        time: DateTime<Utc>,
    ) {
        let mut state = self.state.lock().unwrap();
        state.clock += 1;
        let contents: Arc<[u8]> = Arc::from(contents.as_ref());
        let file = FileState {
            size: contents.len() as u64,
            modified: time,
            changed: DateTime::from_timestamp_secs(state.clock as i64).unwrap(),
            number: 0,
        };
        state
            .files
            .insert(path.as_ref().to_path_buf(), (contents, file));
    }

    /// Removes a file, or a directory with everything in it. Gives everything that is gone: also
    /// the directories above it that had nothing else, since these are only there for their files.
    pub fn remove(&self, path: impl AsRef<Path>) -> Vec<PathBuf> {
        let path = path.as_ref();
        let files = &mut self.state.lock().unwrap().files;
        files.retain(|file, _| !file.starts_with(path));
        let is_gone = |above: &&Path| !files.keys().any(|file| file.starts_with(above));
        let gone = path.ancestors().take_while(is_gone);
        gone.map(Path::to_path_buf).collect()
    }

    /// Makes a directory impossible to read, or possible again.
    pub fn lock(&self, directory: impl AsRef<Path>, locked: bool) {
        let directory = directory.as_ref().to_path_buf();
        let all = &mut self.state.lock().unwrap().locked;
        match locked {
            true => all.insert(directory),
            false => all.remove(&directory),
        };
    }

    pub fn locked(&self) -> BTreeSet<PathBuf> {
        self.state.lock().unwrap().locked.clone()
    }

    /// Lets the post at `url` be fetched, as the archive `post`.
    pub fn publish_post(&self, url: &str, post: &str) {
        let mut state = self.state.lock().unwrap();
        state.posts.insert(url.to_string(), post.to_string());
    }

    /// Makes [`Outside::commit_dates`] fail, or work again.
    pub fn break_git(&self, broken: bool) {
        self.state.lock().unwrap().is_git_broken = broken;
    }

    /// Commits every file, `days` after the start of 2025.
    pub fn commit(&self, days: i64) {
        let time =
            DateTime::from_timestamp(1_735_689_600, 0).unwrap() + chrono::Days::new(days as u64);
        let mut state = self.state.lock().unwrap();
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

impl Disk for Memory {
    fn root(&self) -> &Path {
        &self.root
    }

    fn list(&self, directory: &Path) -> Result<Entries> {
        let state = self.state.lock().unwrap();
        let mut entries = Entries::new();
        for path in state.files.keys() {
            let mut inside = path.strip_prefix(directory).into_iter().flatten();
            let (Some(name), rest) = (inside.next(), inside.next()) else {
                continue;
            };
            let kind = match rest {
                Some(_) => EntryKind::Directory,
                None => EntryKind::File,
            };
            entries.insert(name.to_str().unwrap().to_string(), kind);
        }
        entries.retain(|name, _| !is_temporary(name));
        match state.is_locked(directory) {
            _ if entries.is_empty() => Err(ErrorKind::NotFound.into()),
            true => Err(ErrorKind::PermissionDenied.into()),
            false => Ok(entries),
        }
    }

    fn state(&self, file: &Path) -> Result<FileState> {
        let state = self.state.lock().unwrap();
        Ok(state.file(file)?.1)
    }

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>> {
        let state = self.state.lock().unwrap();
        let (contents, _) = state.file(file)?;
        Ok(Box::new(Cursor::new(Arc::clone(contents))))
    }
}

impl Outside for Memory {
    fn head(&self) -> Option<HeadCommit> {
        self.state.lock().unwrap().head.clone()
    }

    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        let state = self.state.lock().unwrap();
        anyhow::ensure!(!state.is_git_broken, "Git is broken");
        let commit = state.commits.get(commit);
        Ok(commit.and_then(|dates| dates.get(file)).copied())
    }

    fn archive_post(&self, reference: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        let post = PostUrl::parse(&reference.url)?;
        let path = archive_path(&reference.directory, post);
        let media = |archive: &str| {
            let post = parse_archive(archive, post)?;
            anyhow::Ok(post.media(&reference.directory))
        };
        if let Ok(archive) = self.read(&path) {
            // As on disk, one that is broken or has lost its media can't be used.
            for file in media(&String::from_utf8(archive)?)? {
                self.state(&file)?;
            }
            return Ok(vec![]);
        }
        let posts = self.state.lock().unwrap().posts.clone();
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
