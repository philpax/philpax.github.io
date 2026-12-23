//! Follows the files, and tells browsers what has changed.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use futures_util::future::join_all;

use super::{
    Server,
    watch::{Change, Changes},
};
use crate::{site::Served, util::pluralize};

impl Server {
    /// Brings everything up to date after each change, for as long as the server runs. Nothing
    /// else edits the graph.
    pub async fn follow(&self, mut changes: Changes) -> anyhow::Result<()> {
        let mut timing = None;
        loop {
            // The next change doesn't wait for the work that the last one made. It drops it, and
            // whatever that was still doing stops.
            let change = tokio::select! {
                change = changes.next() => change?,
                never = self.catch_up(timing.take()) => match never {},
            };
            timing = self.apply(change);
        }
    }

    /// Tells the graph of a change. `None` if there was nothing to it.
    fn apply(&self, change: Change) -> Option<Timing> {
        let start = Instant::now();
        let before = self.site.engine().revision();
        self.queries.store(0, Ordering::Relaxed);
        if change.head {
            self.site.rescan_head();
        }
        let after = self.site.rescan(change.paths.iter().cloned());
        (after != before).then(|| Timing {
            paths: change.paths.into_iter().collect(),
            start,
            scan: start.elapsed(),
        })
    }

    /// Does everything that a change asks for, the most urgent first, and then waits.
    async fn catch_up(&self, timing: Option<Timing>) -> std::convert::Infallible {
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
        std::future::pending().await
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
