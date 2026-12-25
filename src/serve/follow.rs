//! Follows the files, and tells browsers what has changed.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::future::join_all;
use paxsite_content::Location;
use paxsite_engine::{Make as _, Revision};
use tokio::{
    task::{JoinHandle, spawn_blocking},
    time::sleep,
};

use super::{
    OnSettled, Server,
    watcher::{Change, Changes},
};
use crate::{
    counts::pluralize,
    diagnostics::Diagnostic,
    gardens::Garden,
    icon::Icon,
    markdown::Reference,
    session::{Memory, NewFonts, recut},
    site::{Output, Scanner, SiteState, TextOutput, WholeSite},
};

/// What belongs to the one task that follows the files. Nothing else edits the graph.
pub struct Follower {
    pub changes: Changes,
    pub scanner: Scanner,
    pub memory: Memory,
    pub on_settled: OnSettled,
}

impl Server {
    /// Brings everything up to date after each change, for as long as the server runs.
    pub async fn follow(&self, follower: Follower) -> anyhow::Result<()> {
        let Follower {
            mut changes,
            mut scanner,
            mut memory,
            on_settled,
        } = follower;
        let mut timing = None;
        let mut fetch: Option<Fetch> = None;
        // The posts not to fetch again, whether or not that worked, until a document beside them is
        // saved.
        let mut asked = HashSet::new();
        loop {
            let may_fetch = fetch.is_none();
            // The next change drops the work that is still to be done for the last one.
            tokio::select! {
                change = changes.next() => {
                    let change = change?;
                    // Only documents count, since fetching writes other files beside them.
                    let documents = change.paths.iter().filter(|path| Location::of(path).is_some());
                    asked.retain(|post: &Reference| {
                        let mut directories = documents.clone().map(|path| path.parent());
                        !directories.any(|directory| directory == Some(&*post.directory))
                    });
                    timing = self.apply(change, &mut scanner);
                }
                error = finish(&mut fetch) => if let Some(Fetch { post, document, .. }) = fetch.take() {
                    let error = error.map(|error| Diagnostic::error(document, error));
                    self.errors.post_fetched(post, error);
                },
                need = self.catch_up(
                    timing.take(), may_fetch, &asked, &on_settled, &mut memory
                ) => match need {
                    Need::Fonts(fonts) => fonts.put_to_use(self.site.engine()),
                    Need::Post(post, document) => {
                        asked.insert(post.clone());
                        // A task of its own, so that no change stops it. The watcher reports the
                        // files that it writes.
                        let task = spawn_blocking(self.site.post_fetcher(post.clone()));
                        fetch = Some(Fetch { post, document, task });
                    }
                }
            }
        }
    }

    /// Tells the graph of a change. `None` if that makes no difference to it.
    fn apply(&self, change: Change, scanner: &mut Scanner) -> Option<Timing> {
        let start = Instant::now();
        let before = self.site.engine().revision();
        self.queries.store(0, Ordering::Relaxed);
        if change.head {
            scanner.rescan_head();
        }
        let after = scanner.rescan(change.paths.iter().cloned());
        (after != before).then(|| Timing {
            paths: change.paths.into_iter().collect(),
            start,
            scan: start.elapsed(),
        })
    }

    /// Does everything that a change calls for, the most urgent first, and then waits for ever.
    /// Returns only if the loop has something to do. `asked` are the posts not to fetch again.
    async fn catch_up(
        &self,
        timing: Option<Timing>,
        may_fetch: bool,
        asked: &HashSet<Reference>,
        on_settled: &OnSettled,
        memory: &mut Memory,
    ) -> Need {
        self.update_browsers(timing).await;
        if let Some((revision, site)) = self.check_site().await {
            let mut missing = site.missing_posts.iter();
            if may_fetch
                && let Some((post, document)) = missing.find(|(post, _)| !asked.contains(post))
            {
                return Need::Post(post.clone(), document.clone());
            }
            if let Some(fonts) = self.cut_fonts(&site).await {
                return Need::Fonts(fonts);
            }
            on_settled(revision);
            // Only once nothing has changed for a while.
            sleep(Duration::from_secs(1)).await;
            memory.tidy(&self.site, Arc::clone(&site.hashes)).await;
        }
        std::future::pending().await
    }

    /// Reloads every open page that is out of date.
    async fn update_browsers(&self, timing: Option<Timing>) {
        let reloaded = AtomicUsize::new(0);
        join_all(self.browsers.paths().into_iter().map(async |path| {
            // Each reloads as soon as its own page is ready.
            let shown = self.shown(&path).await;
            let count = self.browsers.reload_others(&path, &shown.version);
            reloaded.fetch_add(count, Ordering::Relaxed);
        }))
        .await;
        if let Some(timing) = timing.filter(|_| self.verbose) {
            let queries = self.queries.load(Ordering::Relaxed);
            timing.print(queries, reloaded.into_inner());
        }
    }

    /// Brings the rest of the site up to date, and reports its errors. `None` if a query panicked.
    async fn check_site(&self) -> Option<(Revision, Arc<SiteState>)> {
        let engine = self.site.engine();
        let (revision, site) = engine.get_with_revision(WholeSite).await;
        let site = match site {
            Ok(site) => site,
            Err(panicked) => {
                self.errors.not_checked(Diagnostic::general(panicked));
                self.tell_everyone().await;
                return None;
            }
        };
        // Everything that is still of use has now been asked for: by this, or for the pages
        // that are open.
        engine.collect(revision);
        self.errors.checked(&site);
        self.tell_everyone().await;
        self.remember_site(&site).await;

        // Every page shows these, and a garden takes a while to grow. `make` reports what fails.
        let on_every_page = [Icon::KIND, Garden::KIND];
        let artifacts = site
            .outputs
            .iter()
            .filter_map(|(path, output)| match output {
                Output::Made(artifact) if on_every_page.contains(&artifact.kind()) => {
                    Some(self.make(path, artifact))
                }
                _ => None,
            });
        join_all(artifacts).await;
        Some((revision, site))
    }

    /// Keeps whatever has no errors, to be served in place of a later version that has some.
    pub async fn remember_site(&self, site: &SiteState) {
        for (path, output) in site.outputs.iter() {
            if let Output::Text(text) = output {
                let rendered = text.rendered(self.site.engine()).await;
                self.good.keep(path, &rendered);
            }
        }
        if site.is_complete {
            self.good.keep_outputs(&site.outputs);
        }
    }

    /// Cuts new fonts if the pages need them.
    async fn cut_fonts(&self, site: &SiteState) -> Option<NewFonts> {
        let engine = self.site.engine();
        let sheet = TextOutput::Stylesheet.rendered(engine).await;
        let is_broken = sheet.text.is_none();
        if is_broken {
            // The last good one is still served, and names the fonts that there are now.
            return None;
        }
        let (fonts, error) = match recut(engine, site).await {
            Ok(fonts) => (fonts, None),
            Err(error) => (None, Some(Diagnostic::general(format!("{error:#}")))),
        };
        self.errors.fonts_cut(error);
        self.tell_everyone().await;
        fonts
    }
}

// --- Private implementation details ---

/// What [`Server::catch_up`] leaves to the loop.
enum Need {
    Fonts(NewFonts),
    /// To fetch a post, with a document that embeds it.
    Post(Reference, PathBuf),
}

/// A Bluesky post that is being fetched. Only one is at a time, since posts by one author share the
/// file of their picture.
struct Fetch {
    post: Reference,
    document: PathBuf,
    task: JoinHandle<anyhow::Result<()>>,
}

/// Waits until the post has been fetched, for ever if there is none. Returns what went wrong.
async fn finish(fetch: &mut Option<Fetch>) -> Option<String> {
    let Some(fetch) = fetch else {
        return std::future::pending().await;
    };
    let fetched = (&mut fetch.task).await;
    let fetched = fetched.unwrap_or_else(|panicked| Err(panicked.into()));
    fetched.err().map(|error| format!("{error:#}"))
}

struct Timing {
    paths: Vec<PathBuf>,
    start: Instant,
    scan: Duration,
}

impl Timing {
    fn print(&self, queries: usize, pages: usize) {
        let what = match &self.paths[..] {
            [] => "the commit".to_string(),
            [path] => path.display().to_string(),
            [path, others @ ..] => format!("{} and {} more", path.display(), others.len()),
        };
        let total = self.start.elapsed();
        println!(
            "{what}: {queries} queries ran, {pages} {} reloaded, {total:.1?} (scan {:.1?})",
            pluralize("page", pages),
            self.scan
        );
    }
}
