//! `paxsite build` and `paxsite check`: the whole site at once, and then the end.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use anyhow::Context as _;
use futures_util::future::try_join_all;
use paxsite_engine::{Engine, Limits};

use crate::{
    Route, content,
    diagnostics::Diagnostic,
    js, output, serve,
    site::{
        Disk, FontCut, Head, Output, Outputs, Script, Site, SiteReport, SiteSettings, Stylesheet,
        WantedFonts,
    },
};

/// Builds the site into `out`. Writes nothing if there are errors.
pub fn build(out: &Path, drafts: bool, verbose: bool) -> anyhow::Result<()> {
    let output = output::claim_directory(Path::new("."), out)?;
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut steps = Steps::new(verbose);
        // Fetches new Bluesky posts, which are then files like any other.
        content::Content::read(drafts)?;
        steps.done("Fetched Bluesky posts");
        let site = scan(drafts);
        let engine = site.engine();
        steps.done("Found the site's files");

        // Fonts are cut to what the pages say, and the stylesheet names the result.
        let fonts = engine.get(WantedFonts).await?;
        engine.edit(|edit| edit.set(FontCut, Vec::clone(&fonts)));
        steps.done("Rendered every page");
        report(&engine.get(SiteReport).await?)?;
        steps.done("Checked the site");

        let outputs = engine.get(Outputs).await?;
        let files = outputs.iter().map(async |(path, output)| {
            let contents = contents(engine, output.clone()).await;
            let contents = contents.with_context(|| format!("failed to make {path:?}"))?;
            anyhow::Ok((path, contents))
        });
        let files = try_join_all(files).await?;
        steps.done("Made fonts, images and gardens");

        output.prepare()?;
        output.clear()?;
        for (path, contents) in &files {
            let path = output.path().join(path);
            std::fs::create_dir_all(path.parent().context("a file has a directory")?)?;
            match contents {
                Contents::Text(text) => std::fs::write(&path, text),
                Contents::File(file) => std::fs::copy(file, &path).map(|_| ()),
            }
            .with_context(|| format!("failed to write {path:?}"))?;
        }
        steps.done("Wrote the site");
        println!(
            "Built {} files in {:.2?}",
            files.len(),
            steps.start.elapsed()
        );
        Ok(())
    })
}

/// Prints everything that is wrong with the site, and fails if any of it is an error.
pub fn check(drafts: bool, verbose: bool) -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut steps = Steps::new(verbose);
        let site = scan(drafts);
        report(&site.engine().get(SiteReport).await?)?;
        steps.done("Checked the site");
        println!("The site has no errors");
        Ok(())
    })
}

/// Builds the site, then serves the output directory.
pub fn serve(drafts: bool, verbose: bool, port: u16, public: bool) -> anyhow::Result<()> {
    build(Path::new(output::DEFAULT), drafts, verbose)?;
    let script = Path::new(output::DEFAULT).join(Route::Scripts.url_path().trim_start_matches('/'));
    let bundle = std::fs::read_to_string(&script)?;
    std::fs::write(&script, [js::RELOAD, &bundle].join("\n"))?;
    serve::serve(Path::new(output::DEFAULT), port, public)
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

fn scan(drafts: bool) -> Site {
    let settings = SiteSettings {
        drafts,
        started: chrono::Utc::now(),
    };
    let io = Arc::new(Disk { root: ".".into() });
    let site = Site::scan(io, Path::new("."), settings, Limits::all_cores(), |_| {});
    if site.engine().input(&Head).is_none() {
        eprintln!("warning: failed to read the date of HEAD from Git, using the current time");
    }
    site
}

/// Prints what was found, errors first, each once however many pages it is on.
fn report(found: &[Diagnostic]) -> anyhow::Result<()> {
    let found: BTreeSet<_> = found.iter().collect();
    for diagnostic in &found {
        eprintln!("{diagnostic}");
    }
    let errors = found.iter().filter(|found| found.is_error()).count();
    anyhow::ensure!(errors == 0, "the site has {errors} errors");
    Ok(())
}

/// What to write to a file.
enum Contents {
    Text(String),
    /// A copy of the file at this path.
    File(PathBuf),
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
            return Ok(Contents::File(artifact.make(engine).await?.path));
        }
        Output::File(path) => return Ok(Contents::File(path)),
    };
    // The report has come first, with every error there can be.
    text.map(Contents::Text).context("it has errors")
}
