//! Builds the whole site into the output directory.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::Context;
use paxhtml::{RoutePath, bumpalo::Bump};
use paxsite_engine::Limits;

use crate::{
    Route, content,
    diagnostics::{Diagnostic, Diagnostics},
    fonts, image_store, js, og_image, output,
    resolved::Needs,
    rss, serve,
    site::{Disk, Head, Page, Site, SiteSettings},
    styles, syntax, timer, util, views,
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

    let (syntax, content) = timer.step("Loaded syntax and read content", |substeps| {
        let content_reports: Mutex<Vec<(&'static str, std::time::Duration)>> =
            Mutex::new(Vec::new());

        let (syntax, content) = rayon::join(syntax::highlighter, || {
            content::Content::read(drafts, &mut |label, elapsed| {
                content_reports.lock().unwrap().push((label, elapsed));
            })
        });

        substeps.step_nested("Read content", |nested| {
            for (label, elapsed) in content_reports.into_inner().unwrap() {
                nested.report(label, elapsed);
            }
        });

        anyhow::Ok((syntax, Arc::new(content?)))
    })?;
    let image_store = timer.step("Built image store", |_| {
        anyhow::Ok(Arc::new(image_store::ImageStore::new(&content)))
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
    let head = site.engine().input(&Head);
    if head.is_none() {
        eprintln!("warning: failed to read the date of HEAD from Git, using the current time");
    }
    let generation_date = head.map_or_else(chrono::Utc::now, |head| head.time);

    let pages = PageWriter {
        output_dir,
        content: &content,
        image_store: &image_store,
        site: &site,
        runtime: &runtime,
        generation_date,
        diagnostics: Mutex::default(),
    };
    let base_url = paxsite_content::CONFIG.base_url;

    pages.report(content.link_errors.clone());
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
    let mut all_redirects: Vec<&content::RedirectNode> = Vec::new();
    all_docs.extend(&content.blog.documents);
    all_docs.extend(&content.updates.documents);
    collect_notes(&content.notes.documents, &mut all_docs, &mut all_redirects);

    pages.report(colliding_documents(&all_docs));

    // Where two outputs share a path, the later step wins: baked assets and documents'
    // files, then static files, then redirects, then pages.
    timer.step("Copied documents' files", |_| {
        use rayon::prelude::*;

        all_docs.par_iter().try_for_each(|doc| {
            // Includes Bluesky assets fetched after the document's initial file scan.
            let post_output_dir = doc.route_path().dir_path(output_dir);
            for path in &content.document_asset_paths(doc) {
                let output_path = util::document_asset_output_path(
                    doc.source_path.parent().unwrap(),
                    &post_output_dir,
                    path,
                )?;
                std::fs::create_dir_all(output_path.parent().unwrap())?;
                std::fs::copy(path, &output_path)
                    .with_context(|| format!("failed to copy {path:?} to {output_path:?}"))?;
            }
            anyhow::Ok(())
        })
    })?;

    timer.step("Copied static content", |_| {
        util::copy_dir(Path::new("static"), output_dir)
    })?;

    timer.step("Wrote redirects", |_| {
        let redirects = document_redirects(base_url, &all_docs, &all_redirects);
        for redirect in redirects {
            let bump = Bump::new();
            views::redirect(
                &bump,
                base_url,
                &redirect.to_url,
                redirect.og_image_url.as_deref(),
            )
            .write_to_route(output_dir, redirect.route)?;
        }
        anyhow::Ok(())
    })?;

    let rail = content.rail();
    timer.step("Wrote content", |_| {
        use rayon::prelude::*;

        for doc in all_docs.iter().filter(|doc| !doc.summary.is_note()) {
            pages.write_page(doc.route_path(), Page::Document(doc.source_path.clone()))?;
        }
        let notes: Vec<_> = all_docs
            .iter()
            .filter(|doc| doc.summary.is_note())
            .collect();
        notes.par_iter().try_for_each(|doc| {
            let page = content.document_page(doc);
            pages.write(doc.route_path(), page.needs(), |context| {
                views::notes::note(context, &page, &rail)
            })
        })
    })?;

    let style_sources = styles::read(Path::new("."))?;

    // Spawn background image generation tasks (non-blocking)
    let og_image_handle = og_image::spawn_generation(
        Arc::clone(&content),
        output_dir,
        paxsite_content::CONFIG.author,
        styles::tokens_css(&style_sources)?,
    );
    let preview_handle =
        Arc::clone(&image_store).spawn_preview_generation(Arc::clone(&content), output_dir);

    timer.step("Wrote blog index", |_| {
        pages.write_page(Route::Blog, Page::Blog)
    })?;

    timer.step("Wrote updates index", |_| {
        pages.write_page(Route::Updates, Page::Updates)
    })?;

    timer.step("Wrote tags", |substeps| {
        substeps.step("Wrote tags index", || {
            let tags: Vec<_> = (content.tags.iter())
                .map(|(tag, documents)| (tag.clone(), documents.len()))
                .collect();
            pages.write(Route::Tags, Needs::default(), |context| {
                views::tags::index(context, &tags)
            })
        })?;

        substeps.step("Wrote individual tags", || {
            for tag_id in content.tags.keys() {
                let route = Route::Tag {
                    tag_id: tag_id.to_string(),
                };
                let page = content.tag_page(tag_id);
                pages.write(route, page.needs(), |context| {
                    views::tags::tag(context, &page)
                })?;
            }

            for (alias, canonical_tag) in &content.tag_aliases {
                if !content.tags.contains_key(canonical_tag) {
                    continue;
                }

                let route = Route::Tag {
                    tag_id: alias.to_string(),
                };
                pages.write(route, Needs::default(), |context| {
                    views::tags::tag_alias_redirect(context, canonical_tag)
                })?;
            }
            anyhow::Ok(())
        })?;

        anyhow::Ok(())
    })?;

    timer.step("Wrote credits", |_| {
        let page = content.document_page(&content.credits);
        pages.write(Route::Credits, page.needs(), |context| {
            views::credits::index(context, &page)
        })
    })?;

    timer.step("Wrote not found page", |_| {
        pages.write(Route::NotFound, Needs::default(), views::not_found::index)
    })?;

    timer.step("Wrote frontpage", |substeps| {
        substeps.step("Wrote index", || {
            let page = content.front_page();
            pages.write(Route::Index, page.needs(), |context| {
                views::frontpage::index(context, &page)
            })
        })?;
        substeps.step("Wrote deprecated about redirect", || {
            let bump = Bump::new();
            views::redirect(&bump, base_url, &Route::Index.url_path(), None)
                .write_to_route(output_dir, Route::DeprecatedAbout)
        })?;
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
        for (route, collection, title_suffix, description) in [
            (
                Route::BlogRss,
                &content.blog,
                "blog",
                paxsite_content::CONFIG.description,
            ),
            (
                Route::UpdatesRss,
                &content.updates,
                "updates",
                concat!(
                    "More-frequent, less-formal updates from Philpax, ",
                    "your friendly neighbourhood polyglot programmer/engineer, ",
                    "cursed with more projects than time."
                ),
            ),
        ] {
            substeps.step(
                &format!("Wrote {title_suffix} RSS"),
                || -> anyhow::Result<()> {
                    let items: Vec<_> = (collection.documents.iter())
                        .map(|document| rss::Item {
                            summary: Arc::clone(&document.summary),
                            body: Arc::clone(&document.body),
                        })
                        .collect();
                    let resolved = content.resolve(&image_store, rss::needs(&items));
                    let diagnostics = Diagnostics::default();
                    let output = rss::generate(
                        views::ViewContextBase::new(&resolved, generation_date),
                        &items,
                        title_suffix,
                        description,
                        route.clone(),
                        &diagnostics,
                    )?;
                    pages.keep(diagnostics);
                    RoutePath::from(route).write(output_dir, output)?;
                    Ok(())
                },
            )?;
        }
        anyhow::Ok(())
    })?;

    pages.finish();

    let scripts = js::read(Path::new("."), matches!(mode, Mode::Serve { .. }))?;
    let script = js::bundle(&scripts).map_err(|error| anyhow::anyhow!("{error}"))?;

    // Fonts are subset from the built pages, so this must come after them.
    timer.step("Wrote bundled styles and fonts", |substeps| {
        let sheet = substeps.step("Generated styles", || {
            styles::bundle(&style_sources, syntax).map_err(|error| anyhow::anyhow!("{error}"))
        })?;
        let fonts = substeps.step("Subset fonts", || {
            fonts::generate(output_dir, &sheet, &script)
        })?;
        for face in fonts.faces.iter().filter(|f| verbose || !f.cached) {
            println!("   font {face}");
        }
        substeps.step("Wrote CSS", || {
            RoutePath::from(Route::Styles).write(output_dir, [fonts.css, sheet].join("\n"))
        })?;
        anyhow::Ok(())
    })?;

    timer.step("Wrote bundled JavaScript", |_| {
        RoutePath::from(Route::Scripts).write(output_dir, script)?;
        anyhow::Ok(())
    })?;

    // Collect background tasks
    let background_tasks = vec![
        ("OG images", og_image_handle),
        ("Image previews", preview_handle),
    ];

    if let Mode::Serve { port, public } = mode {
        for (name, _) in &background_tasks {
            timer.report(name, "generating in background");
        }
        timer.finish();
        return serve::serve(output_dir, port, public, background_tasks);
    }

    for (name, handle) in background_tasks {
        timer.step(&format!("Generated {name}"), |_| {
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("{name} generation thread panicked"))?
        })?;
    }
    timer.finish();
    Ok(())
}

/// Renders pages and writes them, keeping what was found wrong with them.
struct PageWriter<'a> {
    output_dir: &'a Path,
    content: &'a content::Content,
    image_store: &'a image_store::ImageStore,
    site: &'a Site,
    runtime: &'a tokio::runtime::Runtime,
    generation_date: chrono::DateTime<chrono::Utc>,
    diagnostics: Mutex<Vec<Diagnostic>>,
}

impl PageWriter<'_> {
    /// Writes a page that the graph renders.
    fn write_page(&self, route: impl Into<RoutePath>, page: Page) -> anyhow::Result<()> {
        let rendered = self.runtime.block_on(self.site.engine().get(page))?;
        self.report(rendered.diagnostics.clone());
        let route = route.into();
        #[cfg(feature = "dump_tree")]
        if let Some(tree) = &rendered.tree {
            let name = route.filename().replace(".html", ".json");
            route
                .clone()
                .with_filename(name)
                .write(self.output_dir, tree)?;
        }
        if let Some(html) = &rendered.html {
            route.write(self.output_dir, html)?;
        }
        Ok(())
    }

    fn write(
        &self,
        route: impl Into<RoutePath>,
        needs: Needs,
        view: impl for<'a> FnOnce(views::ViewContext<'a>) -> paxhtml::Document<'a>,
    ) -> anyhow::Result<()> {
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let resolved = self.content.resolve(self.image_store, needs);
        let context = views::ViewContextBase::new(&resolved, self.generation_date);
        view(context.with_bump(&bump, &diagnostics)).write_to_route(self.output_dir, route)?;
        self.keep(diagnostics);
        Ok(())
    }

    fn keep(&self, diagnostics: Diagnostics) {
        self.report(diagnostics.take());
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

/// Documents whose page or preview would be written over an earlier document's. Their
/// names differ, but not once they are made into URLs.
fn colliding_documents(documents: &[&content::Document]) -> Vec<Diagnostic> {
    let mut owners: HashMap<String, &content::Document> = HashMap::new();
    let mut errors = Vec::new();
    for document in documents {
        for output in [document.route_path().url_path(), document.og_image_path()] {
            if let Some(owner) = owners.get(&output) {
                errors.push(Diagnostic::error(
                    &document.source_path,
                    format!(
                        "{output} is already used by {}",
                        owner.source_path.display()
                    ),
                ));
            } else {
                owners.insert(output, document);
            }
        }
    }
    errors
}

/// A redirect page to write.
struct Redirect {
    route: RoutePath,
    to_url: String,
    og_image_url: Option<String>,
}

/// The notes that redirect, then the documents with an alternate URL. Where two share a
/// route, the first is kept.
fn document_redirects(
    base_url: &str,
    documents: &[&content::Document],
    redirects: &[&content::RedirectNode],
) -> Vec<Redirect> {
    let notes = redirects.iter().map(|redirect| Redirect {
        route: Route::Note {
            note_id: redirect.id.clone(),
        }
        .route_path(),
        to_url: redirect.target_url.clone(),
        og_image_url: redirect
            .target_og_image_path
            .as_ref()
            .map(|path| format!("{base_url}{path}")),
    });
    let alternates = documents.iter().filter_map(|document| {
        Some(Redirect {
            route: document.alternate_route_path()?,
            to_url: document.route_path().url_path(),
            og_image_url: Some(format!("{base_url}{}", document.og_image_path())),
        })
    });
    let mut seen = HashSet::new();
    notes
        .chain(alternates)
        .filter(|redirect| seen.insert(redirect.route.url_path()))
        .collect()
}

/// Flatten the notes tree into the documents (and redirects) it contains.
fn collect_notes<'a>(
    folder: &'a content::DocumentFolderNode,
    docs: &mut Vec<&'a content::Document>,
    redirects: &mut Vec<&'a content::RedirectNode>,
) {
    match &folder.index {
        Some(content::DocumentLeafNode::Document(doc)) => docs.push(doc.as_ref()),
        Some(content::DocumentLeafNode::Redirect(r)) => redirects.push(r),
        None => {}
    }
    for child in folder.children.values() {
        match child {
            content::DocumentNode::Folder(f) => collect_notes(f, docs, redirects),
            content::DocumentNode::Leaf(content::DocumentLeafNode::Document(doc)) => {
                docs.push(doc.as_ref())
            }
            content::DocumentNode::Leaf(content::DocumentLeafNode::Redirect(r)) => {
                redirects.push(r)
            }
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
    fn documents_that_share_an_output_are_errors() {
        let note = |id: &[&str], source: &str| {
            let mut note = content::Document::empty();
            note.base.document_type = content::DocumentType::Note;
            note.base.id = id.iter().map(|part| part.to_string()).collect();
            note.base.source_path = source.into();
            note
        };
        let notes = [
            note(&["c"], "content/notes/C++.md"),
            note(&["c"], "content/notes/C.md"),
            note(&["a", "b"], "content/notes/A/B.md"),
            note(&["a-b"], "content/notes/A-B.md"),
        ];
        let errors: Vec<_> = colliding_documents(&notes.iter().collect::<Vec<_>>())
            .iter()
            .map(Diagnostic::to_string)
            .collect();
        assert_eq!(
            errors,
            [
                "error: content/notes/C.md: /notes/c/ is already used by content/notes/C++.md",
                "error: content/notes/C.md: /og-images/notes/c.png is already used by content/notes/C++.md",
                "error: content/notes/A-B.md: /og-images/notes/a-b.png is already used by content/notes/A/B.md",
            ]
        );
    }

    #[test]
    fn the_first_redirect_at_a_route_is_kept() {
        let mut document = content::Document::empty();
        document.base.document_type = content::DocumentType::Note;
        document.base.id = vec!["new".into()];
        document.base.alternate_id = Some(vec!["old".into()]);
        let mut other = content::Document::empty();
        other.base.document_type = content::DocumentType::Note;
        other.base.id = vec!["other".into()];
        other.base.alternate_id = Some(vec!["old".into()]);
        let redirect = content::RedirectNode {
            id: vec!["old".into()],
            target_url: "/notes/target/".into(),
            target_og_image_path: None,
            source_path: "content/notes/old.md".into(),
        };
        let targets = |redirects: &[&content::RedirectNode]| -> Vec<String> {
            document_redirects("https://example.com", &[&document, &other], redirects)
                .into_iter()
                .map(|redirect| redirect.to_url)
                .collect()
        };
        assert_eq!(targets(&[]), ["/notes/new/"]);
        assert_eq!(targets(&[&redirect]), ["/notes/target/"]);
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
