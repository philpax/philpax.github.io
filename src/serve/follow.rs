//! Follows the files, and tells browsers what has changed.

use std::{
    collections::BTreeSet,
    convert::Infallible,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::future::join_all;
use paxsite_engine::{Panicked, Revision};
use tokio::time::sleep;

use super::{
    Server,
    watcher::{Change, Changes},
};
use crate::{
    build::UNUSED,
    cache,
    diagnostics::Diagnostic,
    site::{Artifact, Output, Scanner, Served, SiteState, WholeSite},
    util::pluralize,
};

impl Server {
    /// Brings everything up to date after each change, for as long as the server runs. Nothing
    /// else edits the graph.
    pub async fn follow(&self, mut changes: Changes, mut scanner: Scanner) -> anyhow::Result<()> {
        let mut timing = None;
        loop {
            // The next change doesn't wait for the work that the last one made. It drops it, and
            // whatever that was still doing stops.
            let change = tokio::select! {
                change = changes.next() => change?,
                never = self.catch_up(timing.take()) => match never {},
            };
            timing = self.apply(change, &mut scanner);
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

    /// Does everything that a change asks for, the most urgent first, and then waits.
    async fn catch_up(&self, timing: Option<Timing>) -> Infallible {
        self.update_browsers(timing).await;
        match self.check_site().await {
            Ok((revision, site)) => {
                self.settled.send_replace(Some(revision));
                // Once there has been nothing new for a while.
                sleep(Duration::from_secs(1)).await;
                self.tidy(&site).await;
            }
            Err(panicked) => eprintln!("error: {panicked}"),
        }
        std::future::pending().await
    }

    /// Reloads every open page that is out of date.
    async fn update_browsers(&self, timing: Option<Timing>) {
        let reloaded = AtomicUsize::new(0);
        join_all(self.browsers.paths().into_iter().map(async |path| {
            // Each is told as soon as its own page is there.
            match self.site.engine().get(Served(path.clone())).await {
                Ok(page) => {
                    let count = self.browsers.reload_others(&path, &page.version);
                    reloaded.fetch_add(count, Ordering::Relaxed);
                }
                Err(panicked) => eprintln!("error: {panicked}"),
            }
        }))
        .await;
        if let Some(timing) = timing.filter(|_| self.verbose) {
            let queries = self.queries.load(Ordering::Relaxed);
            timing.print(queries, reloaded.into_inner());
        }
    }

    /// Brings the rest of the site up to date, and prints what is wrong with it.
    async fn check_site(&self) -> Result<(Revision, Arc<SiteState>), Panicked> {
        let engine = self.site.engine();
        let (revision, site) = engine.get_with_revision(WholeSite).await;
        let site = site?;
        // Everything that is still of use has now been asked for: by this, or for the pages
        // that are open.
        engine.collect(revision);
        self.print(&site.diagnostics);

        // Every page shows these, and a garden takes a while to grow.
        let artifacts = site.outputs.values().filter_map(|output| match output {
            Output::Artifact(artifact @ (Artifact::Icon(_) | Artifact::Garden(_))) => {
                Some(artifact.clone().make(engine))
            }
            _ => None,
        });
        for made in join_all(artifacts).await {
            if let Err(error) = made {
                eprintln!("error: {error:#}");
            }
        }
        Ok((revision, site))
    }

    /// Prints what is wrong with the site, unless it was the last thing printed.
    fn print(&self, diagnostics: &Arc<Vec<Diagnostic>>) {
        let before = std::mem::replace(&mut *self.printed.lock(), Arc::clone(diagnostics));
        if before == *diagnostics {
            return;
        }
        for diagnostic in diagnostics.iter().collect::<BTreeSet<_>>() {
            eprintln!("{diagnostic}");
        }
        let has_errors = |all: &[Diagnostic]| all.iter().any(Diagnostic::is_error);
        if has_errors(&before) && !has_errors(diagnostics) {
            eprintln!("The site has no errors");
        }
    }

    /// Saves what the next start can use, and deletes what nothing has used for long.
    async fn tidy(&self, site: &SiteState) {
        let previous = self.saved.lock().replace(Arc::clone(&site.hashes));
        if previous.as_ref() == Some(&site.hashes) {
            return;
        }
        let (root, hashes) = (self.root.clone(), Arc::clone(&site.hashes));
        let engine = self.site.engine();
        let pruning = engine.clone();
        let tidied = engine.blocking(move || {
            cache::save(&root, cache::HASHES, &*hashes)?;
            pruning.prune(UNUSED)
        });
        if let Err(error) = tidied.await {
            eprintln!("warning: {error:#}");
        }
    }
}

// --- Private implementation details ---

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
