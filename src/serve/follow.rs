//! Follows the files, and tells browsers what has changed.

use std::{
    collections::BTreeSet,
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
    Saved, Server,
    watcher::{Change, Changes},
};
use crate::{
    build::UNUSED,
    cache,
    diagnostics::Diagnostic,
    fonts::{self, Font},
    site::{Artifact, FontCut, Output, Scanner, Served, SiteState, WholeSite},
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
            tokio::select! {
                change = changes.next() => timing = self.apply(change?, &mut scanner),
                fonts = self.catch_up(timing.take()) => {
                    self.site.engine().edit(|edit| edit.set(FontCut, fonts));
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

    /// Does everything that a change asks for, the most urgent first, and then waits. Gives the
    /// fonts to serve from now on, if there have to be others.
    async fn catch_up(&self, timing: Option<Timing>) -> Vec<Font> {
        self.update_browsers(timing).await;
        match self.check_site().await {
            Ok((revision, site)) => {
                if let Some(fonts) = self.cut_fonts(&site).await {
                    return fonts;
                }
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

    /// Cuts the fonts again if the pages ask for characters that nobody had asked for. This takes
    /// seconds, and a change in the meantime doesn't stop it: whoever needs the same fonts after
    /// that finds them made, or waits for the rest of the same work.
    async fn cut_fonts(&self, site: &SiteState) -> Option<Vec<Font>> {
        let engine = self.site.engine();
        let current = engine.input(&FontCut).unwrap_or_default();
        let has_errors = site.diagnostics.iter().any(Diagnostic::is_error);
        let fonts = fonts::recut(&current, &site.fonts, has_errors)?;
        let made = fonts.iter().map(|font| engine.make(Arc::new(font.clone())));
        for made in join_all(made).await {
            if let Err(error) = made {
                eprintln!("error: {error:#}");
                return None;
            }
        }
        Some(fonts)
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
