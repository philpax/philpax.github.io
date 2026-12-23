//! Builds the whole site into the output directory.

use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::Context;
use futures_util::future::try_join_all;
use paxhtml::RoutePath;
use paxsite_content::DocumentType;
use paxsite_engine::{Engine, Limits, Make, Query};

use crate::{
    Route, content,
    diagnostics::Diagnostic,
    js, output, serve,
    site::{
        Disk, Feed, FontCut, Gardens, Head, Icons, OgImages, Pages, Previews, Rendered, Script,
        Site, SiteReport, SiteSettings, Stylesheet, WantedFonts,
    },
    timer, util,
};

/// Builds the site and waits for every image.
pub fn build(out: &Path, drafts: bool, verbose: bool) -> anyhow::Result<()> {
    run(Mode::Build, out, drafts, verbose)
}

/// Checks every page's links and anchors, writing nothing.
pub fn check(drafts: bool, verbose: bool) -> anyhow::Result<()> {
    run(Mode::Check, Path::new(output::DEFAULT), drafts, verbose)
}

/// Builds the site, then serves it while the images finish.
pub fn serve(drafts: bool, verbose: bool, port: u16, public: bool) -> anyhow::Result<()> {
    run(
        Mode::Serve { port, public },
        Path::new(output::DEFAULT),
        drafts,
        verbose,
    )
}

// --- Private implementation details ---

#[derive(Clone, Copy)]
enum Mode {
    Build,
    Check,
    Serve { port: u16, public: bool },
}

/// Copies each referenced shared avatar once into the output, preserving its site-root path.
fn copy_shared_avatars<'a>(
    content_root: &Path,
    output_dir: &Path,
    posts: impl IntoIterator<Item = &'a paxsite_content::bluesky::BlueskyPostData>,
) -> anyhow::Result<()> {
    let mut sources = HashSet::new();
    for post in posts {
        if let Some(filename) = &post.author_avatar_filename {
            sources.insert(paxsite_content::bluesky::shared_asset_path(
                content_root,
                filename,
            )?);
        }
    }
    for source in sources {
        let relative = source.strip_prefix(content_root)?;
        let output_path = output_dir.join(relative);
        let parent = output_path
            .parent()
            .context("shared avatar output path has no parent")?;
        std::fs::create_dir_all(parent)?;
        std::fs::copy(&source, &output_path)
            .with_context(|| format!("failed to copy {source:?} to {output_path:?}"))?;
    }
    Ok(())
}

fn run(mode: Mode, out: &Path, drafts: bool, verbose: bool) -> anyhow::Result<()> {
    let check = matches!(mode, Mode::Check);
    let mut timer = timer::Timer::new(verbose);

    let output = output::claim_directory(Path::new("."), out)?;
    let output_dir = output.path();

    if !check {
        timer.step("Cleared output directory", |_| {
            output.prepare()?;
            output.clear()
        })?;

        timer.step("Copied baked static content", |_| {
            util::copy_dir(Path::new("assets/baked/static"), output_dir)
        })?;
    }

    let content = timer.step("Read content", |substeps| {
        let content = content::Content::read(drafts, &mut |label, elapsed| {
            substeps.report(label, elapsed);
        });
        anyhow::Ok(Arc::new(content?))
    })?;
    let site = Site::scan(
        Arc::new(Disk { root: ".".into() }),
        Path::new("."),
        SiteSettings {
            drafts,
            started: chrono::Utc::now(),
        },
        Limits::all_cores(),
        |_| {},
    );
    let runtime = tokio::runtime::Runtime::new()?;
    if site.engine().input(&Head).is_none() {
        eprintln!("warning: failed to read the date of HEAD from Git, using the current time");
    }

    let pages = PageWriter {
        output_dir,
        site: &site,
        runtime: &runtime,
        diagnostics: Mutex::default(),
    };

    let report = timer.step("Checked links", |_| {
        anyhow::Ok(runtime.block_on(site.engine().get(SiteReport))?)
    })?;
    pages.report(Vec::clone(&report));
    if check {
        pages.finish();
        eprintln!("check: all links valid");
        return Ok(());
    }

    // Author avatars are shared by every post, so they are copied once to the site root.
    timer.step("Copied shared Bluesky avatars", |_| {
        copy_shared_avatars(
            Path::new(paxsite_content::CONTENT_DIR),
            output_dir,
            content.bluesky_posts.values(),
        )
    })?;

    let mut all_docs: Vec<&content::Document> = Vec::new();
    all_docs.extend(&content.blog.documents);
    all_docs.extend(&content.updates.documents);
    all_docs.extend(content.notes.documents.all_documents());

    // Where two outputs share a path, the later step wins: baked assets and documents'
    // files, then static files, then pages.
    timer.step("Copied documents' files", |_| {
        let copies = all_docs.iter().map(async |doc| {
            let directory = doc.source_path.parent().context("a file has a directory")?;
            let directory = directory.to_path_buf();
            // Includes Bluesky assets fetched after the document's initial file scan.
            let files = content.document_asset_paths(doc);
            let destination = doc.route_path().dir_path(output_dir);
            let copy = move || {
                for path in &files {
                    let output_path =
                        util::document_asset_output_path(&directory, &destination, path)?;
                    std::fs::create_dir_all(output_path.parent().unwrap())?;
                    std::fs::copy(path, &output_path)
                        .with_context(|| format!("failed to copy {path:?} to {output_path:?}"))?;
                }
                anyhow::Ok(())
            };
            site.engine().blocking(copy).await
        });
        runtime.block_on(try_join_all(copies))
    })?;

    timer.step("Copied static content", |_| {
        util::copy_dir(Path::new("static"), output_dir)
    })?;

    timer.step("Wrote pages", |_| {
        let all = runtime.block_on(site.engine().get(Pages))?;
        for (path, page) in all.iter() {
            pages.write_page(path, page.clone())?;
        }
        anyhow::Ok(())
    })?;

    timer.step("Wrote standard.site well-known", |_| {
        // Emit /.well-known/site.standard.publication pointing at the publication
        // record's (deterministic) AT-URI. No-op when standard.site is disabled.
        if let Some(publication_uri) = paxsite_content::CONFIG.publication_uri() {
            let well_known_dir = output_dir.join(".well-known");
            std::fs::create_dir_all(&well_known_dir)?;
            std::fs::write(
                well_known_dir.join("site.standard.publication"),
                publication_uri,
            )?;
        }
        anyhow::Ok(())
    })?;

    timer.step("Wrote RSS feeds", |substeps| {
        substeps.step("Wrote blog RSS", || {
            let path = Route::BlogRss.route_path().file_path(Path::new(""));
            pages.write_page(&path, Feed(DocumentType::Blog))
        })?;
        substeps.step("Wrote updates RSS", || {
            let path = Route::UpdatesRss.route_path().file_path(Path::new(""));
            pages.write_page(&path, Feed(DocumentType::Update))
        })
    })?;

    let script = timer.step("Generated the script", |_| {
        anyhow::Ok(runtime.block_on(site.engine().get(Script))?)
    })?;
    pages.finish();
    let script = script.as_ref().as_ref().expect("the report has its errors");
    let script = match mode {
        Mode::Serve { .. } => &[js::RELOAD, script].join("\n"),
        _ => script,
    };

    timer.step("Wrote styles and fonts", |substeps| {
        let engine = site.engine();
        let fonts = substeps.step("Found the characters of every page", || {
            runtime.block_on(engine.get(WantedFonts))
        })?;
        substeps.step("Cut fonts", || {
            let fonts = fonts.iter().map(|font| (font.output(), font.clone()));
            runtime.block_on(make_all(engine, output_dir, fonts, verbose))
        })?;
        engine.edit(|edit| edit.set(FontCut, Vec::clone(&fonts)));
        let sheet = runtime.block_on(engine.get(Stylesheet))?;
        let sheet = sheet.as_ref().as_ref().expect("the report has its errors");
        RoutePath::from(Route::Styles).write(output_dir, sheet)?;
        anyhow::Ok(())
    })?;

    timer.step("Wrote bundled JavaScript", |_| {
        RoutePath::from(Route::Scripts).write(output_dir, script)?;
        anyhow::Ok(())
    })?;

    timer.step("Made the icons", |_| {
        let icons = runtime.block_on(site.engine().get(Icons))?;
        let icons = icons
            .iter()
            .map(|(path, icon)| (path.clone(), icon.clone()));
        runtime.block_on(make_all(site.engine(), output_dir, icons, verbose))
    })?;

    timer.step("Grew the gardens", |_| {
        let plot = runtime.block_on(site.engine().get(Gardens))?;
        let gardens = plot.gardens.iter();
        let gardens = gardens.map(|(path, garden)| (path.clone(), garden.clone()));
        runtime.block_on(make_all(site.engine(), output_dir, gardens, verbose))
    })?;

    timer.step("Made image previews", |_| {
        let previews = runtime.block_on(site.engine().get(Previews))?;
        let previews = previews
            .iter()
            .map(|(path, preview)| (path.clone(), preview.clone()));
        runtime.block_on(make_all(site.engine(), output_dir, previews, verbose))
    })?;

    timer.step("Drew OG images", |_| {
        let images = runtime.block_on(site.engine().get(OgImages))?;
        let images = images
            .iter()
            .map(|(path, image)| (path.clone(), image.clone()));
        runtime.block_on(make_all(site.engine(), output_dir, images, verbose))
    })?;
    if let Mode::Serve { port, public } = mode {
        timer.finish();
        return serve::serve(output_dir, port, public);
    }

    timer.finish();
    Ok(())
}

/// Makes files and copies each to its path in the output.
async fn make_all<M: Make>(
    engine: &Engine,
    output_dir: &Path,
    files: impl IntoIterator<Item = (PathBuf, M)>,
    verbose: bool,
) -> anyhow::Result<()> {
    let files = files.into_iter().map(async |(path, make)| {
        let made = engine.make(Arc::new(make)).await?;
        let output = output_dir.join(&path);
        std::fs::create_dir_all(output.parent().context("a file has a directory")?)?;
        let size = std::fs::copy(&made.path, &output)
            .with_context(|| format!("failed to copy {:?} to {output:?}", made.path))?;
        if verbose {
            println!("   {}: {:.1} KiB", path.display(), size as f64 / 1024.0);
        }
        anyhow::Ok(())
    });
    try_join_all(files).await?;
    Ok(())
}

/// Renders pages and writes them, keeping what was found wrong with them.
struct PageWriter<'a> {
    output_dir: &'a Path,
    site: &'a Site,
    runtime: &'a tokio::runtime::Runtime,
    diagnostics: Mutex<Vec<Diagnostic>>,
}

impl PageWriter<'_> {
    /// Writes a page or a feed to its path in the output.
    fn write_page(&self, path: &Path, page: impl Query<Output = Rendered>) -> anyhow::Result<()> {
        let rendered = self.runtime.block_on(self.site.engine().get(page))?;
        self.report(rendered.diagnostics.clone());
        let path = self.output_dir.join(path);
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        #[cfg(feature = "dump_tree")]
        if let Some(tree) = &rendered.tree {
            std::fs::write(path.with_extension("json"), tree)?;
        }
        if let Some(text) = &rendered.text {
            std::fs::write(path, text)?;
        }
        Ok(())
    }

    fn report(&self, diagnostics: Vec<Diagnostic>) {
        self.diagnostics.lock().unwrap().extend(diagnostics);
    }

    /// Prints everything found, errors first, each once however many pages it is on. Ends
    /// the process if there were errors.
    fn finish(self) {
        let found: BTreeSet<_> = self.diagnostics.into_inner().unwrap().into_iter().collect();
        for diagnostic in &found {
            eprintln!("{diagnostic}");
        }
        if found.iter().any(Diagnostic::is_error) {
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(avatar: &str) -> paxsite_content::bluesky::BlueskyPostData {
        serde_json::from_value(serde_json::json!({
            "url": "https://bsky.app/profile/example.test/post/1",
            "author_display_name": "Example",
            "author_handle": "example.test",
            "author_avatar_filename": avatar,
            "text": "",
            "facets": [],
            "created_at": "2026-01-01T00:00:00Z",
            "like_count": 0,
            "reply_count": 0,
            "repost_count": 0,
            "quote_count": 0,
            "fetched_at": "2026-01-02T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn shared_avatars_are_copied_once_to_the_output_root() {
        let root = std::env::temp_dir().join(format!(
            "paxsite-shared-avatars-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let content_root = root.join("content");
        let output_dir = root.join("public");
        let avatars = content_root.join("_bluesky/avatars");
        std::fs::create_dir_all(&avatars).unwrap();
        std::fs::write(avatars.join("one.webp"), b"one").unwrap();
        std::fs::write(avatars.join("two.webp"), b"two").unwrap();

        let one = post("/_bluesky/avatars/one.webp");
        let two = post("/_bluesky/avatars/two.webp");
        copy_shared_avatars(&content_root, &output_dir, [&one, &one, &two]).unwrap();

        let output_avatars = output_dir.join("_bluesky/avatars");
        assert_eq!(
            std::fs::read(output_avatars.join("one.webp")).unwrap(),
            b"one"
        );
        assert_eq!(
            std::fs::read(output_avatars.join("two.webp")).unwrap(),
            b"two"
        );
        assert_eq!(std::fs::read_dir(output_avatars).unwrap().count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }
}
