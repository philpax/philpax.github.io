//! `paxsite build` and `paxsite check`: the whole site at once, and then the end.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::Instant,
};

use anyhow::Context as _;
use futures_util::future::join_all;
use paxsite_engine::Engine;

use crate::{
    counts::pluralize,
    diagnostics::Diagnostic,
    output::{self, Contents},
    session::{Purpose, Session, outputs_with_exact_fonts},
    site::{Disk, FileHash, FileHashes, Output, SiteReport},
};

/// Builds the site into `out`. Writes nothing if there are errors.
pub fn build(out: &Path, drafts: bool, verbose: bool) -> anyhow::Result<()> {
    let disk = Disk::here();
    let output = output::claim_directory(&disk.root, out)?;
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut steps = Steps::new(verbose);
        let Session {
            site,
            mut scanner,
            mut memory,
        } = open(disk, drafts);
        let engine = site.engine();
        let mut found = site.fetch_posts(&mut scanner).await?;
        steps.done("Read the documents and fetched Bluesky posts");

        let outputs = outputs_with_exact_fonts(engine).await?;
        steps.done("Rendered every page");
        found.extend(engine.get(SiteReport).await?.iter().cloned());
        report(&found)?;
        steps.done("Checked the site");

        let made = join_all(outputs.iter().map(async |(path, output)| {
            let contents = contents(engine, output.clone()).await;
            (path.clone(), contents)
        }));
        let mut files = BTreeMap::new();
        let mut failed = Vec::new();
        for (path, contents) in made.await {
            match contents {
                Ok(contents) => _ = files.insert(path, contents),
                Err(error) => failed.push(Diagnostic::failed_to_make(&path, &error)),
            }
        }
        report(&failed)?;
        steps.done("Made fonts, images and gardens");

        let count = files.len();
        let written = output
            .write(files, async |work| engine.blocking(work).await)
            .await?;
        steps.done("Wrote the site");
        memory.tidy(&site, engine.get(FileHashes).await?).await;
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
        let Session { site, .. } = open(Disk::here(), drafts);
        report(&site.engine().get(SiteReport).await?)?;
        steps.done("Checked the site");
        println!("The site has no errors");
        Ok(())
    })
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

fn open(disk: Disk, drafts: bool) -> Session {
    Session::open(Arc::new(disk), drafts, Purpose::Build, |_| {})
}

/// Prints what was found, errors first, each once however many pages it is on.
fn report(found: &[Diagnostic]) -> anyhow::Result<()> {
    let found: BTreeSet<_> = found.iter().collect();
    for diagnostic in &found {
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
            let text = text.rendered(engine).await?.text.clone();
            // The report has come first, with every error there can be.
            Contents::Text(text.context("it has errors")?)
        }
        Output::Made(artifact) => Contents::Made(engine.make(artifact).await?.path),
        Output::File(path) => {
            let hash = engine.get(FileHash(path.clone())).await?;
            let hash = Option::clone(&hash).context("it can't be read")?;
            Contents::Copy { path, hash }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        artifacts::sha256,
        site::{Io as _, TestSite},
    };

    /// Or nobody would notice that it is another by the time it is copied.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_are_copied_with_the_hash_they_were_checked_by() {
        let site = TestSite::fixture();
        let image = Path::new("content/blog/first-post/small.png").to_path_buf();
        let expected = sha256(&site.io().read(&image).unwrap());
        let copy = contents(site.engine(), Output::File(image.clone())).await;
        let Contents::Copy { path, hash } = copy.unwrap() else {
            panic!("it isn't a copy");
        };
        assert_eq!((path, hash), (image, expected));
    }
}
