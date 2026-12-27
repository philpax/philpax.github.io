//! A site in memory, so that many can be tested side by side.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    any::Any,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

use anyhow::Context as _;
use chrono::DateTime;
use paxsite_atproto::bluesky::{PostUrl, archive_path, parse_archive};
use paxsite_content::{Git, HEAD, Reference, Settings, testing::TestRepository};
use paxsite_engine::{
    AnyQuery, Diagnostic, Disk as _, Event, Limits, LocalDisk, MemoryDisk, Query, Revision,
};
use paxsite_testing::TestDir;

use super::super::{Fonts, Network, Page, RealNetwork, Site, everything, rendered_page};
use crate::build;

pub use paxsite_content::testing::{document, post};

/// A site whose files are in memory. Everything else about it is real.
pub struct TestSite {
    site: Site,
    files: Files,
    ran: Arc<Mutex<Vec<Box<dyn AnyQuery>>>>,
}

/// Files, and what a repository and the network would say about them.
#[derive(Clone)]
pub struct Files {
    pub disk: Arc<MemoryDisk>,
    pub repository: Arc<TestRepository>,
    /// The posts there are to fetch, as their archives, by URL.
    posts: Arc<Mutex<HashMap<String, String>>>,
}

/// The server's fonts, which are quicker: they are the same for every test.
pub const FONTS: Fonts = Fonts { are_whole: true };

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
        let disk = memory();
        for (path, contents) in files {
            disk.write(path, contents);
        }
        Self::with(Files::on(disk), true, FONTS)
    }

    /// The site in `tests/fixture/`, committed at the start of 2025.
    pub fn fixture() -> Self {
        Self::with(Files::fixture(memory()), true, FONTS)
    }

    pub fn with(files: Files, drafts: bool, fonts: Fonts) -> Self {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&ran);
        let settings = Settings {
            drafts,
            started: DateTime::UNIX_EPOCH,
            repository: Arc::clone(&files.repository) as _,
        };
        let on_event = move |event: Event| {
            if let Event::Starts { query } = event {
                log.lock().unwrap().push(query.boxed());
            }
        };
        let site = Site::new(
            Arc::clone(&files.disk) as _,
            Arc::new(files.clone()),
            settings,
            fonts,
            Limits::all_cores(),
            on_event,
        );
        Self { site, files, ran }
    }

    /// Writes one file and tells the site.
    pub fn save(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Revision {
        self.engine().changed(self.files.disk.write(path, contents))
    }

    /// Removes a file, or a directory with everything in it, and tells the site.
    pub fn remove(&self, path: impl AsRef<Path>) -> Revision {
        self.engine().changed(self.files.disk.remove(path))
    }

    /// Commits every file (see [`TestRepository::commit`]), and tells the site.
    pub fn commit(&self, days: u64) -> Revision {
        self.files.commit(days);
        self.changed(HEAD)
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

    /// The HTML of the page of a document, given by its path.
    pub async fn page(&self, path: &str) -> String {
        let page = self
            .get(rendered_page(Page::Document(document(path))))
            .await;
        page.text.unwrap()
    }

    /// The queries that have run since this was last called.
    pub fn ran(&self) -> Ran {
        Ran(std::mem::take(&mut *self.ran.lock().unwrap()))
    }

    pub fn files(&self) -> &Files {
        &self.files
    }
}

impl Files {
    pub fn on(disk: MemoryDisk) -> Self {
        Self {
            disk: Arc::new(disk),
            repository: Arc::default(),
            posts: Arc::default(),
        }
    }

    /// The files of `tests/fixture/`, and what it takes from the site itself.
    pub fn fixture(disk: MemoryDisk) -> Self {
        for (from, path) in paxsite_testing::fixture() {
            load(&disk, &from, path);
        }
        let files = Self::on(disk);
        files.commit(0);
        files
    }

    pub fn commit(&self, days: u64) {
        self.repository.commit(self.disk.paths(), days);
    }

    pub fn text(&self, path: impl AsRef<Path>) -> String {
        let contents = self.disk.read(path.as_ref()).unwrap();
        String::from_utf8(contents).unwrap()
    }

    /// Lets the post at `url` be fetched, as the archive `post`.
    pub fn publish_post(&self, url: &str, post: &str) {
        let mut posts = self.posts.lock().unwrap();
        posts.insert(url.to_string(), post.to_string());
    }
}

impl Network for Files {
    fn archive_post(&self, reference: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        let post = PostUrl::parse(&reference.url)?;
        let path = archive_path(&reference.directory, post);
        let posts = self.posts.lock().unwrap().clone();
        let archive = posts.get(&reference.url).context("nobody posted that")?;
        let mut files = parse_archive(archive, post)?.media(&reference.directory);
        for file in &files {
            self.disk.write(file, "media");
        }
        self.disk.write(&path, archive);
        files.push(path);
        Ok(files)
    }
}

/// An empty disk. What is made for the site is kept in a directory that all of these share, so that
/// each font is only made once.
fn memory() -> MemoryDisk {
    static ROOT: LazyLock<TestDir> = LazyLock::new(|| TestDir::new("memory"));
    MemoryDisk::new(ROOT.path().into())
}

/// Adds a file on disk, or everything in a directory.
fn load(disk: &MemoryDisk, from: &Path, to: &Path) {
    if from.is_dir() {
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            load(disk, &entry.path(), &to.join(entry.file_name()));
        }
    } else {
        disk.write(to, std::fs::read(from).unwrap());
    }
}

/// A real site, as a build has it.
pub fn on_disk(disk: Arc<LocalDisk>) -> Site {
    let root = disk.root.clone();
    let settings = Settings {
        drafts: false,
        started: DateTime::UNIX_EPOCH,
        repository: Arc::new(Git(root.clone())),
    };
    let fonts = Fonts { are_whole: false };
    let network = Arc::new(RealNetwork(root));
    Site::new(disk, network, settings, fonts, Limits::all_cores(), |_| {})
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
