//! Content in memory, for tests.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    sync::Mutex,
};

use chrono::{DateTime, Days};
use paxsite_engine::{Diagnostic, Engine, Limits, MemoryDisk, Query, Revision};

use crate::{DocumentFile, FileDates, HEAD, HeadCommit, Repository, Settings};

/// Documents in memory, in an engine of their own.
pub struct TestContent {
    engine: Engine,
    disk: Arc<MemoryDisk>,
    repository: Arc<TestRepository>,
}

impl TestContent {
    /// Files by their paths from the site root. Whatever every site has and isn't among them is
    /// there without contents.
    pub fn of(files: &[(&str, &str)]) -> Self {
        let disk = MemoryDisk::default();
        for (path, contents) in [
            ("content/about.md", "+++\ntitle = \"About\"\n+++\n"),
            ("content/credits.md", "+++\ntitle = \"Credits\"\n+++\n"),
            ("content/tags.toml", ""),
            ("content/blog/.gitkeep", ""),
            ("content/updates/.gitkeep", ""),
            ("content/notes/.gitkeep", ""),
        ]
        .iter()
        .chain(files)
        {
            disk.write(path, contents);
        }
        Self::with(Arc::new(disk), Arc::default(), true)
    }

    /// The same files, for a site without drafts.
    pub fn without_drafts(&self) -> Self {
        Self::with(Arc::clone(&self.disk), Arc::clone(&self.repository), false)
    }

    pub fn save(&self, path: &str, contents: impl AsRef<[u8]>) -> Revision {
        self.engine.changed(self.disk.write(path, contents))
    }

    /// Commits every file (see [`TestRepository::commit`]).
    pub fn commit(&self, days: u64) -> Revision {
        self.repository.commit(self.disk.paths(), days);
        self.engine.changed([HEAD.into()])
    }

    pub async fn get<Q: Query<Output: Clone>>(&self, query: Q) -> Q::Output {
        match self.engine.get(query).await {
            Ok(value) => (*value).clone(),
            Err(panicked) => panic!("{panicked}"),
        }
    }

    /// Everything that is wrong with what a query gives, in order and each once.
    pub async fn problems(&self, query: impl Query) -> Vec<String> {
        let found = self.engine.reports::<Diagnostic>(query).await.unwrap();
        let mut found: Vec<_> = found.iter().map(ToString::to_string).collect();
        found.sort();
        found.dedup();
        found
    }

    fn with(disk: Arc<MemoryDisk>, repository: Arc<TestRepository>, drafts: bool) -> Self {
        let settings = Settings {
            drafts,
            started: DateTime::UNIX_EPOCH,
            repository: Arc::clone(&repository) as _,
        };
        let engine = Engine::new(Arc::clone(&disk) as _, PathBuf::new(), Limits::all_cores());
        Self {
            engine: engine.with_context(settings),
            disk,
            repository,
        }
    }
}

/// What a repository would say.
#[derive(Default)]
pub struct TestRepository(Mutex<State>);

#[derive(Default)]
struct State {
    dates: HashMap<PathBuf, FileDates>,
    /// The dates as of each commit, by its id.
    commits: HashMap<String, HashMap<PathBuf, FileDates>>,
    head: Option<HeadCommit>,
    is_broken: bool,
}

impl TestRepository {
    /// Commits these files, `days` after the start of 2025.
    pub fn commit(&self, paths: impl IntoIterator<Item = PathBuf>, days: u64) {
        let start = DateTime::from_timestamp(1_735_689_600, 0).unwrap();
        let time = start + Days::new(days);
        let mut state = self.0.lock().unwrap();
        for path in paths {
            let dates = state.dates.entry(path).or_insert(FileDates {
                first_commit: time,
                last_commit: time,
            });
            dates.last_commit = time;
        }
        let id = format!("commit on day {days}");
        let dates = state.dates.clone();
        state.commits.insert(id.clone(), dates);
        state.head = Some(HeadCommit { id, time });
    }

    /// Makes [`Repository::dates`] fail, or work again.
    pub fn set_broken(&self, is_broken: bool) {
        self.0.lock().unwrap().is_broken = is_broken;
    }
}

impl Repository for TestRepository {
    fn head(&self) -> Option<HeadCommit> {
        self.0.lock().unwrap().head.clone()
    }

    fn dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        let state = self.0.lock().unwrap();
        anyhow::ensure!(!state.is_broken, "Git is broken");
        let commit = state.commits.get(commit);
        Ok(commit.and_then(|dates| dates.get(file)).copied())
    }
}

pub fn document(path: &str) -> DocumentFile {
    DocumentFile::at(Path::new(path)).unwrap()
}

/// The file of a post from a day in January 2025, with `more` in its frontmatter.
pub fn post(title: &str, day: u32, more: &str) -> String {
    format!("+++\ntitle = \"{title}\"\ndatetime = 2025-01-{day:02}T00:00:00Z\n{more}\n+++\nText.")
}
