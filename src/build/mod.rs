//! `paxsite build`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::Instant,
};

use anyhow::Context as _;
use futures_util::future::join_all;
use paxsite_content::{Git, Settings};
use paxsite_engine::{Diagnostic, Engine, Limits, LocalDisk, files::file_hash};

use crate::{
    site::{Fonts, Output, RealNetwork, Site, everything, outputs, rendered_text},
    util::{self, pluralize},
};

mod directory;
mod sync;

use directory::claim_directory;
use sync::Contents;

/// Builds the site into `out`. Writes nothing if there are errors.
pub fn build(out: &Path, drafts: bool, verbose: bool) -> anyhow::Result<()> {
    // Relative, so that messages have short paths.
    let root = Path::new(".");
    let output = claim_directory(root, out)?;
    let disk = LocalDisk { root: root.into() };
    let settings = Settings {
        drafts,
        started: chrono::Utc::now(),
        repository: Arc::new(Git(root.into())),
    };
    let site = Site::new(
        Arc::new(disk),
        Arc::new(RealNetwork(root.into())),
        settings,
        Fonts { are_whole: false },
        Limits::all_cores(),
        |_| {},
    );
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut steps = Steps::new(verbose);
        let engine = site.engine();
        let mut found = fetch_posts(&site).await;
        steps.done("Read the site and fetched Bluesky posts");
        found.extend(site.problems(everything()).await);
        report(&found)?;
        let outputs = engine.get(outputs()).await?;
        steps.done("Rendered every page");

        let made = join_all(outputs.iter().map(async |(path, output)| {
            let contents = contents(engine, output.clone()).await;
            (path.clone(), contents)
        }));
        let mut files = BTreeMap::new();
        let mut failed = BTreeSet::new();
        for (path, contents) in made.await {
            match contents {
                Ok(contents) => _ = files.insert(path.into(), contents),
                Err(error) => _ = failed.insert(util::failed_to_make(&path, &error)),
            }
        }
        report(&failed)?;
        steps.done("Made fonts, images and gardens");

        let count = files.len();
        let written = output
            .write(files, async |work| engine.blocking(work).await)
            .await?;
        steps.done("Wrote the site");
        site.tidy().await;
        steps.done("Tidied the cache");
        println!(
            "Built {count} files in {:.2?}: wrote {}, deleted {}",
            steps.start.elapsed(),
            written.written,
            written.deleted
        );
        Ok(())
    })
}

/// Fetches every embedded post that isn't archived, and has the graph look at the new files.
/// Gives what went wrong.
pub async fn fetch_posts(site: &Site) -> BTreeSet<Diagnostic> {
    let missing = site.missing_posts().await;
    let network = Arc::clone(site.network());
    // One after another, since posts by one author share a picture.
    let archive = move || {
        let mut files = Vec::new();
        let mut errors = BTreeSet::new();
        for (url, documents) in missing {
            match network.archive_post(&url) {
                Ok(archived) => files.extend(archived),
                Err(error) => {
                    let message = format!("{error:#}");
                    errors.extend(
                        documents
                            .into_iter()
                            .map(|document| Diagnostic::error(document, message.clone())),
                    );
                }
            }
        }
        (files, errors)
    };
    let (files, errors) = site.engine().blocking(archive).await;
    site.engine().changed(files);
    errors
}

// --- Private implementation details ---

/// The time that each part of a build takes.
struct Steps {
    verbose: bool,
    start: Instant,
    previous: Instant,
}

impl Steps {
    fn new(verbose: bool) -> Self {
        let start = Instant::now();
        Self {
            verbose,
            start,
            previous: start,
        }
    }

    /// Ends a step, which began where the previous one ended.
    fn done(&mut self, what: &str) {
        if self.verbose {
            println!("{what} in {:.1?}", self.previous.elapsed());
        }
        self.previous = Instant::now();
    }
}

/// Prints what was found, and fails if any of it is an error.
fn report(found: &BTreeSet<Diagnostic>) -> anyhow::Result<()> {
    for diagnostic in found {
        eprintln!("{diagnostic}");
    }
    let errors = found.iter().filter(|found| found.is_error()).count();
    anyhow::ensure!(
        errors == 0,
        "the site has {errors} {}",
        pluralize("error", errors)
    );
    Ok(())
}

async fn contents(engine: &Engine, output: Output) -> anyhow::Result<Contents> {
    Ok(match output {
        Output::Text(text) => {
            let text = engine.get(rendered_text(text)).await?.text.clone();
            // The build has already stopped if any text has errors.
            Contents::Text(text.context("it has errors")?)
        }
        Output::Made(artifact) => Contents::Made(engine.make(artifact).await?.path),
        Output::File(path) => {
            let hash = Result::clone(&*engine.get(file_hash(&path)).await?);
            let hash = hash.map_err(|error| anyhow::anyhow!("{error}"))?;
            Contents::Copy { path, hash }
        }
    })
}
