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
use paxsite_engine::{Artifact, Make as _, Revision};
use tokio::{
    task::{JoinHandle, spawn_blocking},
    time::sleep,
};

use super::{
    Saved, Server,
    recut::recut,
    watcher::{Change, Changes},
};
use crate::{
    build::UNUSED,
    cache,
    diagnostics::{self, Diagnostic},
    fonts::Font,
    gardens::Garden,
    icon::Icon,
    markdown::Reference,
    site::{FontCut, Output, Scanner, SiteState, Stylesheet, WholeSite},
    util::pluralize,
};

impl Server {
    /// Brings everything up to date after each change, for as long as the server runs. Nothing
    /// else edits the graph.
    pub async fn follow(&self, mut changes: Changes, mut scanner: Scanner) -> anyhow::Result<()> {
        let mut timing = None;
        let mut fetch: Option<Fetch> = None;
        // The posts that have been fetched or couldn't be, since a document beside them was saved.
        let mut asked = HashSet::new();
        loop {
            let may_fetch = fetch.is_none();
            // The next change doesn't wait for the work that the last one made. It drops it, and
            // whatever that was still doing stops.
            tokio::select! {
                change = changes.next() => {
                    let change = change?;
                    // Fetching makes files of its own in there, and is no reason to do it again.
                    let documents = change.paths.iter().filter(|path| Location::of(path).is_some());
                    asked.retain(|post: &Reference| {
                        let mut directories = documents.clone().map(|path| path.parent());
                        !directories.any(|directory| directory == Some(&*post.directory))
                    });
                    timing = self.apply(change, &mut scanner);
                }
                error = finish(&mut fetch) => if let Some(Fetch { post, document, .. }) = fetch.take() {
                    let mut errors = self.errors.lock();
                    match error {
                        Some(error) => errors.posts.insert(post, Diagnostic::error(document, error)),
                        None => errors.posts.remove(&post),
                    };
                },
                need = self.catch_up(timing.take(), may_fetch, &asked) => match need {
                    Need::Fonts(fonts) => {
                        self.site.engine().edit(|edit| edit.set(FontCut, fonts));
                    }
                    Need::Post(post, document) => {
                        asked.insert(post.clone());
                        // On its own, so that no change stops it. The watcher sees the files.
                        let task = spawn_blocking(self.site.post_fetcher(post.clone()));
                        fetch = Some(Fetch { post, document, task });
                    }
                }
            }
        }
    }

    /// Tells the graph of a change. `None` if there was nothing to it.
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

    /// Does everything that a change asks for, the most urgent first, and then waits. Gives what
    /// has to be done outside of this, if anything: `asked` are the posts not to fetch again.
    async fn catch_up(
        &self,
        timing: Option<Timing>,
        may_fetch: bool,
        asked: &HashSet<Reference>,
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
            self.settled.send_replace(Some(revision));
            // Once there has been nothing new for a while.
            sleep(Duration::from_secs(1)).await;
            self.tidy(&site).await;
        }
        std::future::pending().await
    }

    /// Reloads every open page that is out of date.
    async fn update_browsers(&self, timing: Option<Timing>) {
        let reloaded = AtomicUsize::new(0);
        join_all(self.browsers.paths().into_iter().map(async |path| {
            // Each is told as soon as its own page is there.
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

    /// Brings the rest of the site up to date, and says what is wrong with it. `None` if that is
    /// something nobody thought of.
    async fn check_site(&self) -> Option<(Revision, Arc<SiteState>)> {
        let engine = self.site.engine();
        let (revision, site) = engine.get_with_revision(WholeSite).await;
        let site = match site {
            Ok(site) => site,
            Err(panicked) => {
                self.errors.lock().site = Arc::new(vec![Diagnostic::general(panicked)]);
                self.tell_everyone().await;
                return None;
            }
        };
        // Everything that is still of use has now been asked for: by this, or for the pages
        // that are open.
        engine.collect(revision);
        {
            let mut errors = self.errors.lock();
            errors.site = Arc::clone(&site.diagnostics);
            let is_wanted = |path: &PathBuf, artifact: &Artifact| match site.outputs.get(path) {
                Some(Output::Made(wanted)) => wanted == artifact,
                _ => false,
            };
            (errors.failed).retain(|path, (artifact, _)| is_wanted(path, artifact));
            (errors.posts).retain(|post, _| site.missing_posts.contains_key(post));
        }
        self.tell_everyone().await;
        self.remember_site(&site).await;

        // Every page shows these, and a garden takes a while to grow. What fails is told there.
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

    /// Cuts the fonts again if the pages ask for characters that nobody had asked for. This takes
    /// seconds, and a change in the meantime doesn't stop it: whoever needs the same fonts after
    /// that finds them made, or waits for the rest of the same work.
    async fn cut_fonts(&self, site: &SiteState) -> Option<Vec<Font>> {
        let engine = self.site.engine();
        if engine
            .get(Stylesheet)
            .await
            .is_ok_and(|sheet| sheet.text.is_none())
        {
            // The last good one goes on being served, and names the fonts there are.
            return None;
        }
        let current = engine.input(&FontCut).unwrap_or_default();
        let has_errors = site.diagnostics.iter().any(Diagnostic::is_error);
        let fonts = recut(&current, &site.fonts, has_errors);
        let wanted = fonts.iter().flatten();
        let made = wanted.map(|font| engine.make(Artifact::new(font.clone())));
        let made: Result<Vec<_>, _> = join_all(made).await.into_iter().collect();
        let error = made.err().map(|error| format!("{error:#}"));
        let has_failed = error.is_some();
        self.errors.lock().fonts = error;
        self.tell_everyone().await;
        fonts.filter(|_| !has_failed)
    }

    /// Saves what the next start can use, and deletes what nothing has used for long.
    async fn tidy(&self, site: &SiteState) {
        let engine = self.site.engine();
        let now = Saved {
            hashes: Some(Arc::clone(&site.hashes)),
            fonts: engine.input(&FontCut),
        };
        let (hashes, fonts) = (now.hashes.clone(), now.fonts.clone());
        {
            let mut saved = self.saved.lock();
            if *saved == now {
                return;
            }
            *saved = now;
        }
        let (root, pruning) = (self.root.clone(), engine.clone());
        let tidied = engine.blocking(move || {
            cache::save(&root, cache::HASHES, &hashes.as_deref())?;
            cache::save(&root, cache::FONTS, &fonts.as_deref())?;
            pruning.prune(UNUSED)
        });
        if let Err(error) = tidied.await {
            diagnostics::warn(format!("{error:#}"));
        }
    }
}

// --- Private implementation details ---

/// What only the loop can do for the site.
enum Need {
    /// To serve these fonts from now on.
    Fonts(Vec<Font>),
    /// To fetch a post, which this document embeds.
    Post(Reference, PathBuf),
}

/// A Bluesky post on its way. Only one is at a time, since posts by one author share a picture.
struct Fetch {
    post: Reference,
    document: PathBuf,
    task: JoinHandle<anyhow::Result<()>>,
}

/// Waits until a post has been fetched, for ever if there is none. Gives what went wrong.
async fn finish(fetch: &mut Option<Fetch>) -> Option<String> {
    let Some(fetch) = fetch else {
        return std::future::pending().await;
    };
    let fetched = (&mut fetch.task).await;
    let fetched = fetched.unwrap_or_else(|panicked| Err(panicked.into()));
    fetched.err().map(|error| format!("{error:#}"))
}

/// What a change was, and how long it took.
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
