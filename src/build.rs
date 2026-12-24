//! `paxsite build` and `paxsite check`: the whole site at once, and then the end.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures_util::future::join_all;
use paxsite_engine::{Engine, Limits};

use crate::{
    cache,
    diagnostics::Diagnostic,
    output::{self, Contents},
    site::{
        Disk, FileHash, FileHashes, FontCut, HashIndex, Head, Io, Output, Outputs, Scanner, Script,
        Site, SiteReport, SiteSettings, Stylesheet, WantedFonts,
    },
    util::pluralize,
};

/// How long slow results are kept that no build has used.
pub const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Builds the site into `out`. Writes nothing if there are errors.
pub fn build(out: &Path, drafts: bool, verbose: bool) -> anyhow::Result<()> {
    let output = output::claim_directory(Path::new("."), out)?;
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut steps = Steps::new(verbose);
        let (site, mut scanner) = scan_here(drafts);
        let engine = site.engine();
        let mut found = site.fetch_posts(&mut scanner).await?;
        steps.done("Read the documents and fetched Bluesky posts");

        // Fonts are cut to what the pages say, and the stylesheet names the result.
        let fonts = engine.get(WantedFonts).await?;
        engine.edit(|edit| edit.set(FontCut, Vec::clone(&fonts)));
        steps.done("Rendered every page");
        found.extend(engine.get(SiteReport).await?.iter().cloned());
        report(&found)?;
        steps.done("Checked the site");

        let outputs = engine.get(Outputs).await?;
        let made = join_all(outputs.iter().map(async |(path, output)| {
            let contents = contents(engine, output.clone()).await;
            (path.clone(), contents)
        }));
        let mut files = BTreeMap::new();
        let mut errors = 0;
        for (path, contents) in made.await {
            match contents {
                Ok(contents) => _ = files.insert(path, contents),
                Err(error) => {
                    eprintln!("error: failed to make {}: {error:#}", path.display());
                    errors += 1;
                }
            }
        }
        fail_if(errors)?;
        steps.done("Made fonts, images and gardens");

        let count = files.len();
        let written = output.write(engine, files).await?;
        steps.done("Wrote the site");
        let hashes = engine.get(FileHashes).await?;
        if engine.input(&HashIndex).as_ref() != Some(&hashes) {
            warn(cache::save(Path::new("."), cache::HASHES, &*hashes));
        }
        warn(engine.prune(UNUSED));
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

/// Prints everything that is wrong with the site, and fails if any of it is an error.
pub fn check(drafts: bool, verbose: bool) -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut steps = Steps::new(verbose);
        let (site, _) = scan_here(drafts);
        report(&site.engine().get(SiteReport).await?)?;
        steps.done("Checked the site");
        println!("The site has no errors");
        Ok(())
    })
}

/// The site in `root`, with what was remembered of its files. `build` and `serve` both start
/// with this.
pub fn scan(
    root: &Path,
    io: Arc<dyn Io>,
    drafts: bool,
    limits: Limits,
    on_query: impl Fn(&dyn Debug) + Send + Sync + 'static,
) -> (Site, Scanner) {
    let settings = SiteSettings {
        drafts,
        started: chrono::Utc::now(),
    };
    let (site, scanner) = Site::scan(io, root, settings, limits, on_query);
    if let Some(hashes) = cache::load(root, cache::HASHES) {
        site.engine().edit(|edit| edit.set(HashIndex, hashes));
    }
    if site.engine().input(&Head).is_none() {
        eprintln!("warning: failed to read the date of HEAD from Git, using the current time");
    }
    (site, scanner)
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

/// The site in the current directory, for a process that has nothing else to do.
fn scan_here(drafts: bool) -> (Site, Scanner) {
    let root = Path::new(".");
    let io = Arc::new(Disk { root: root.into() });
    scan(root, io, drafts, Limits::all_cores(), |_| {})
}

/// Prints what was found, errors first, each once however many pages it is on.
fn report(found: &[Diagnostic]) -> anyhow::Result<()> {
    let found: BTreeSet<_> = found.iter().collect();
    for diagnostic in &found {
        eprintln!("{diagnostic}");
    }
    fail_if(found.iter().filter(|found| found.is_error()).count())
}

fn fail_if(errors: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        errors == 0,
        "the site has {errors} {}",
        pluralize("error", errors)
    );
    Ok(())
}

/// Says what went wrong with the cache. The site is fine without it, and the next build only
/// takes longer.
fn warn<T>(result: anyhow::Result<T>) {
    if let Err(error) = result {
        eprintln!("warning: {error:#}");
    }
}

async fn contents(engine: &Engine, output: Output) -> anyhow::Result<Contents> {
    let text = match output {
        Output::Page(page) => engine.get(page).await?.text.clone(),
        #[cfg(feature = "dump_tree")]
        Output::Tree(page) => engine.get(page).await?.tree.clone(),
        Output::Feed(feed) => engine.get(feed).await?.text.clone(),
        Output::Stylesheet => engine.get(Stylesheet).await?.as_ref().clone().ok(),
        Output::Script => engine.get(Script).await?.as_ref().clone().ok(),
        Output::Text(text) => Some(text),
        Output::Artifact(artifact) => {
            return Ok(Contents::File {
                path: engine.make(artifact).await?.path,
                hash: None,
            });
        }
        Output::File(path) => {
            let hash = engine.get(FileHash(path.clone())).await?;
            return Ok(Contents::File {
                path,
                hash: Option::clone(&*hash),
            });
        }
    };
    // The report has come first, with every error there can be.
    text.map(Contents::Text).context("it has errors")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{artifacts::sha256, site::TestSite};

    /// Or nobody would notice that it is another by the time it is copied.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_are_copied_with_the_hash_they_were_checked_by() {
        let site = TestSite::fixture();
        let image = Path::new("content/blog/first-post/small.png").to_path_buf();
        let expected = sha256(&site.io().read(&image).unwrap());
        let copy = contents(site.engine(), Output::File(image.clone())).await;
        let Contents::File { path, hash } = copy.unwrap() else {
            panic!("it isn't a file");
        };
        assert_eq!((path, hash), (image, Some(expected)));
    }
}
