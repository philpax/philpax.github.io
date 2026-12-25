# Incremental build pipeline (issue #28)

Status: finished, and kept as a record of how and why the pipeline was built. What is true now is in `CONTRIBUTING.md` and the code. Written against `main` at `cc76f40f7e4720f4f1d67fc4b96cdd7cfb9dea28`; line numbers refer to that commit.

## Goal

Replace the recompute-everything build with a parallel incremental graph over declared inputs. `paxsite serve` stays running and only needs a restart for Rust changes: saving a Markdown file sends a reload to the pages it affects in under 5ms. `paxsite build` writes the site, removes stale output and exits. A clean build and an incremental build of the same inputs produce identical output.

## Implementation Summary

**Approach.** A small engine of our own, `paxsite-engine`, runs the site as a graph of async queries. Everything the site produces is a query: parsed documents, summaries, pages, styles, images, fonts, gardens. Two front ends use it: `build` (writes changed files, deletes the rest, exits) and `serve` (axum, live reload).

**Concurrency.** The aim is maximum parallelism, with none of it managed by the site's code.

- Asking for a query starts it as a tokio task, so asking for 160 at once runs as many at once as there are cores. Waiting never holds a thread.
- An edit never waits. It creates a new revision of the inputs, and running work keeps the revision it started with until it notices it is out of date and stops.
- Slow work (font cuts, OG images, previews, gardens) runs on tokio's blocking pool, is saved to disk, and carries on across edits.
- Only the engine and `src/serve/` may contain threads, tasks, locks or channels. The rest of the site is queries and plain functions.

**Why our own engine.** The operator chose this after a comparison. Salsa does not start work itself, and a salsa edit waits until every other database handle is dropped, which pushed retry, locking and single-writer rules into the site. picante and qbice do not run queries in parallel themselves and are young. turbo-tasks and DICE do, but need nightly Rust and are not properly published. Ours can be small because it serves one program: no macros, no generic persistence, no eviction policy.

**Decisions made with the operator**

- 5ms is measured from save to reload message sent. Browser load time is excluded.
- CSS and JS are content: read from disk, not compiled in.
- The footer date and RSS build date come from the `HEAD` commit, not the clock.
- A full page reload is enough; no DOM patching.
- comrak replaces markdown-rs. Lightning CSS bundles and minifies CSS; oxc minifies JS. No JS bundler: the scripts have no imports.
- Data that one page reads from another is split finely; a rendered page is one query.
- Asset baking joins the build, with Églantine as a git submodule. `music-export` stays a manual command, because it needs a private server and its output cannot be rebuilt from the repository.
- Only slow results are saved to disk. All the HTML takes about 60ms on one core, so saving it would gain little.
- Work happens on a branch, in granular commits made along the way.

**Measurements** (optimised, one thread, fastest of many runs; from a benchmark that is not in the repository)

| | |
|---|---|
| Parse all docs: markdown-rs / comrak | 43ms / 1.9ms |
| Parse largest doc (79KB): markdown-rs / comrak | 6.0ms / 0.31ms |
| Rendered pages identical after switching to comrak | 184 of 184 |
| Render: all documents / median page / slowest page | 40-59ms / 0.3-0.4ms / 2.6-3.1ms |
| Highlighting, in the page that has most of it | 2.5ms of 2.7ms |
| Lightning CSS bundle + minify | ~2ms (12ms under heavier load) |
| Stylesheet gzipped, before / after | 19.5KB / 10.9KB |
| Git dates, one `git log --follow` per file, serial | 1.06s for 160 files |

The Music note was not measured: the benchmark skipped the library.

**Touch points.** New `paxsite-engine`. Root crate `paxsite`: `src/main.rs`, `src/content.rs`, `src/markdown.rs`, `src/views/**`, `src/image_store.rs`, `src/serve.rs`, `src/styles`, `src/js`, `src/fonts`, `src/og_image`, `src/rss.rs`, `src/util.rs`. `paxsite-content` (`lib.rs`, `md.rs`, `bluesky.rs`), `paxsite-cli` call sites, `bake_assets` (removed), `assets/`, `.github/workflows/{ci,deploy}.yml`, `.cargo/config.toml`, `.vscode/settings.json`, `README.md`, `CONTRIBUTING.md`.

**Non-goals.** A general-purpose engine or publishing it; saving light queries to disk; section-level render caching; hot-swapping CSS or DOM; changing the design or content of any page; changing the standard.site record format.

## Implementation Plan

Eight phases on one branch.

### Working rules for the executing session

- **Branch**: create `incremental-build` from `main`. Do not push, merge or rewrite history; the operator does that.
- **Commits**: the operator has authorised committing this plan's work to that branch as it goes, without asking each time. Load the `committing` skill and follow it, including its message format and attribution trailer. One coherent change per commit, with its tests: swapping the Markdown library is one commit. Each phase lists its commits; split further when a change turns out to be two, but do not merge them.
- Every commit should compile. Only the last one has to pass everything CI runs.
- **Plan in the repository**: the branch's first commit copies this file to `docs/incremental-build.md`, headed with its status and the `main` commit it was written against, since its line numbers refer to that. From then on that copy is the plan. When the work departs from it, update it in the same commit. Record the measured results there too.
- Stage by path, never `git add -A`. The working tree has untracked drafts under `content/`: leave them alone, and do not name them in commits, documentation or tests, because the repository is public.
- Fix review findings in new commits.
- CONTRIBUTING.md tells agents not to run builds or release mode because a watcher is running. None is, so build and run normally, optimised where the plan measures or compares output. Phase 8 updates that rule.
- Line numbers below refer to `main` as it is before this work.

### Phase 1: commands, determinism, parser, errors

**Commits:** Remove fast mode · Replace flags and cargo features with build, check and serve commands · Add `--out` and refuse directories the builder does not own · Emit social meta tags in a fixed order · Date the site from HEAD · Fix document order and output precedence · Replace markdown-rs with comrak · Collect diagnostics while rendering · Report content errors instead of panicking · Resolve image previews within the document's directory

1. **Commands.** Remove `--fast` first, with `copy_or_symlink`, `ViewContextBase::fast` and every branch on it in the root crate. `paxsite-content` keeps its `fast` parameter until Phase 4, with the root crate passing `false`, because `paxsite-cli` passes `true`. Then use `clap`: `paxsite build [--out DIR] [--drafts]`, `paxsite check [--drafts]`, `paxsite serve [--port 8192] [--public] [--no-drafts]`, global `-v`. No subcommand means `build`. `serve` includes drafts by default, matching how it is used now. The `serve` and `draft` cargo features go away: `reload.js` and drafts become runtime choices. `dump_tree` stays. Until Phase 7, `serve` builds to the output directory and runs today's `src/serve.rs` over it. Update `.vscode/settings.json`; `deploy.yml` runs `cargo run --release -- build`.
2. **`--out <dir>`** replaces the hard-coded `public` in `main.rs`; the default stays `public`. The builder deletes things there, so guard it from the start (`output::claim_directory`). Refuse a path that is, or contains, the site root, or lies inside `content/`, `static/`, `assets/` or `.git/`. Refuse a non-empty directory other than `<site root>/public` unless it holds a `.paxsite-output` marker, written when the builder creates or first claims an empty one. The marker is never written to `public`, is exempt from clearing and cleanup, and is ignored when comparing outputs.
3. **Deterministic output**
   - `SocialMeta::into_social_meta` (`src/views/mod.rs:168`) returns a `HashMap`, so meta tag order changes every run. Return a `Vec` in the order already written there.
   - `generation_date` (`main.rs:217`) and `last_build_date` (`rss.rs:39`) use the clock. Use the `HEAD` commit time (`git log -1 --format=%cI`), falling back to the clock with a warning when git is unavailable.
   - Sort `read_dir` results in `Document::read` and `DocumentCollection::read`. Break ties in the date sort by id.
   - Give output path collisions a fixed precedence: generated page, redirect, `static/`, then generated or baked assets. Today a page and an alternate-URL redirect at the same path race.
4. **Capture a baseline.** Dates now come from `HEAD`, so later commits would change every page. Pin the inputs: `git clone` the repository to a temporary directory at this commit, and always run the binary under test inside that clone, never committing there. With steps 1-3 done and nothing else, build it with drafts to another. Later phases build the same clone to a new directory and compare with `diff -r`. From Phase 2, copy the branch's `assets/styles` and `assets/scripts` into the clone. From Phase 5, also copy `assets/source/gardens.toml` and the checked-out `assets/source/eglantine/`, and delete the clone's `assets/baked/static/margins/`, `icon.png` and `favicon.ico`, so the comparison cannot pass by copying old files. None of this moves the clone's `HEAD`.
5. **Own AST + comrak**, in one commit (`paxsite-content/src/md.rs`)
   - Define an owned `Node` enum with only the variants the site renders: Root, Heading, Text, Paragraph, Strong, Emphasis, Delete, List, ListItem, Code, Blockquote, Break, InlineCode, Image, Link, Html, FootnoteReference, FootnoteDefinition, Table, TableRow, TableCell, ThematicBreak. Keep mdast's field names so view changes are mechanical. Derive `Debug, Clone, PartialEq, Eq, Hash`; provide `children()`.
   - `parse_markdown` uses `comrak` 1.4 (`default-features = false`) with strikethrough, table, autolink, tasklist and footnotes. `comrak_node` in the benchmark's `repo/src/bench.rs` is a working adapter. It merges adjacent text nodes, which the `[^x]` broken-reference scan relies on.
   - Set `parse.leave_footnote_definitions = true`, which the benchmark adapter does not. Otherwise comrak moves definitions to the end and drops unreferenced ones, changing `markdown_to_plaintext` (standard.site `textContent`).
   - Remove the `markdown` dependency and its profile entries. Before that, compare old and new `markdown_to_plaintext` over every document and record the result in the commit message. The benchmark got 117 of 132 without that option; the target is all.
6. **Errors instead of panics.** A long-lived server must survive a half-written document.
   - Add `Diagnostic { severity, source: Option<PathBuf>, message }` and a `RefCell<Vec<Diagnostic>>` sink on `ViewContext`, per render like the bump.
   - Convert content-driven panics and `expect`s to a pushed error plus `Element::Empty`: `markdown.rs` lines 440, 508, 518, 529, 704, 768, the `expect`s in `convert_html` and `try_convert_paired_element`; `components/pr_meta.rs:29`; `components/date.rs:52`; `components/document_meta.rs:111`; `listings.rs:179`; `views/notes/mod.rs:22`; the `tag_descriptions[tag_id]` index in `views/tags.rs`. Turn the converter's and highlighter's `eprintln!` warnings into warnings in the same sink.
   - A page with any error is a failed page. A build prints all errors and exits 1. Until Phase 6 it may already have written some output.
7. **Preview lookup.** `ImageStore::resolve_preview_url` matches by file name across the whole site. Resolve the URL against the document's directory and look up that exact path.

### Phase 2: CSS and JS from disk

**Commits:** Move styles and scripts to `assets/` · Read styles and scripts at run time · Bundle and minify styles with Lightning CSS · Minify scripts with oxc

1. Move the CSS from `src/styles/` to `assets/styles/`, and `website.js`, `bluesky.js`, `shader.js` and `bluesky.test.cjs` from `src/js/` to `assets/scripts/`.
2. `src/styles/mod.rs`: drop `SITE_FILES`, `inline_imports` and `import_name`. Bundle with `lightningcss` (`=1.0.0-alpha.72`) through a `SourceProvider` over a map of the files. The entry is a virtual file importing `document.css`, `site/site.css` and a virtual `syntax.css` (the generated highlighter theme), in today's order. Minify with no browser targets, so `light-dark()`, `@scope` and `oklch()` are kept. The `@font-face` rules are prepended afterwards, unminified; font character collection reads the sheet without them.
3. `tokens_css()` (used by `og_image`) and the font tests read `assets/styles/site/tokens.css` from disk; tests locate it with `env!("CARGO_MANIFEST_DIR")`.
4. `src/js/mod.rs`: concatenate the three scripts in today's order and minify with `oxc`, moved to `[workspace.dependencies]` at the 0.156 `bake_assets` already uses, plus the `minifier` feature. Parse as a classic script and leave top-level names unmangled. Parse each file separately first, so an error names its file.
5. `fonts::text::css_content_strings` must find the same characters in the minified sheet as in the source.

### Phase 3: the engine

**Commits:** Add the engine crate with inputs and revisions · Run queries as tasks and share them · Reuse results whose dependencies have not changed · Stop work for superseded revisions · Report panics as errors · Run and save slow work · Drop results nothing uses · Check the engine against a naive evaluator

`paxsite-engine` knows nothing about the site. Budget about 1,500 lines with tests; if it passes 2,500, stop and tell the operator.

**API**

```rust
pub trait Query: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    type Output: PartialEq + Send + Sync + 'static;
    const LEVEL: u32;
    fn run(self, cx: Cx<Self>) -> impl Future<Output = Self::Output> + Send;
}
pub trait Input: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    type Value: PartialEq + Send + Sync + 'static;
}
/// Slow, pure work: the result depends only on `self`. `root` is where its relative
/// paths start; it is not part of the key.
pub trait Make: Serialize + Send + Sync + 'static {
    const KIND: &'static str;
    const EXTENSION: &'static str;
    fn version() -> String;
    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>>;
}

impl<C: Query> Cx<C> {
    async fn get<Q: Query>(&self, q: Q) -> Arc<Q::Output>;
    async fn all<Q: Query>(&self, qs: Vec<Q>) -> Vec<Arc<Q::Output>>;
    async fn try_all<Q: Query>(&self, qs: Vec<Q>) -> Vec<Result<Arc<Q::Output>, Panicked>>;
    fn input<I: Input>(&self, i: I) -> Option<Arc<I::Value>>;
    fn io<T: Send + Sync + 'static>(&self) -> &T;                    // what the engine was made with
    async fn blocking<T>(&self, f: impl FnOnce() -> T + Send + 'static) -> T;
}
impl Engine {
    fn new(io: impl Send + Sync + 'static, root: PathBuf, cache: PathBuf, limits: Limits) -> Engine;
    async fn blocking<T>(&self, f: impl FnOnce() -> T + Send + 'static) -> T;
    fn edit(&self, f: impl FnOnce(&mut Edit)) -> Revision;            // never waits
    async fn get<Q: Query>(&self, q: Q) -> Result<Arc<Q::Output>, Panicked>;
    async fn make<M: Make>(&self, m: Arc<M>) -> anyhow::Result<Made>; // path and hash
}
```

**How it works**

1. **Revisions.** The inputs are an immutable value behind an `Arc`, one copy-on-write table per input type; each entry keeps the revision it last changed in, and a removed input leaves a marker. `edit` compares old and new values, and creates a revision only if something differs. Edits from different places are applied one at a time, under a short lock held only for the copy and swap, so none is lost.
2. **Results.** Each query has a node holding its latest value, what it read, `changed_at` and `verified_at`. If a re-run gives an equal value, `changed_at` stays put, so nothing above it re-runs. Two rules keep revisions apart:
   - A query only ever reads values verified at **its own** revision. If a node has moved on to a newer one, the reader is superseded and stops.
   - A result is stored only if its revision is **still the newest**, checked under the node's lock. Anything a superseded revision produces is thrown away, however correct it looks: it may be built on a value that was itself thrown away, and storing it would let a later check trust it.
3. **Checking.** A result is current if nothing it read has changed since `verified_at`. Check this with a plain recursive function that starts no tasks; `verified_at` means each node is visited once per revision. Mark a node verified only if, under its lock, it still holds the value that was checked. Only when something needs re-running does the async path take over. Reads made together by `all` are recorded as a group and checked together; groups are checked in the order they were read, so a query is never asked for something its re-run would no longer want.
4. **Running.** A query that needs to run becomes a tokio task, whoever asked. Later requests for it in the same revision wait for that task. A request from a newer revision starts its own.
   - Checking for a value, finding a running task and registering a new one happen under one lock, so there is no gap in which a request can miss a result. No lock is held across an `await`.
   - Running entries are keyed by revision. A guard in the task clears its entry and wakes everyone waiting, whether it finishes, panics or is dropped.
5. **Superseded work.** Each revision has a `CancellationToken`. `edit` installs the new revision first and then cancels the old token, so nobody restarts on a revision that is already dead. Every query task runs under its token, and checks it before its first poll and in every `Cx` read. The first check matters because `run_until_cancelled` polls the query before the token: without it, hundreds of queued pages would still render. `Engine::get` starts again on the newest revision when it is superseded, and checks once more before returning, so callers get a current answer and never see cancellation. Dropping its future stops the restarts.
6. **Cycles** cannot be written: `get`, `all` and `try_all` contain `const { assert!(Q::LEVEL < C::LEVEL) }`, so a query can only read queries of a lower level. Without this, two tasks could wait on each other forever.
7. **Panics** in a query are caught by its task. They pass to whoever is waiting and come out of `Engine::get` as `Panicked { query, message }`; `try_all` stops them spreading. A panic also discards the node's older value, and reading a node with no value counts as a change. Otherwise a fixed query could return a value equal to the old one, and whoever recorded the panic would never hear. A result that saw a panic through `try_all` is always re-run in the next revision, in case the panic went away without an edit.
8. **Slow work.** `make` hashes the serialised value with `KIND` and `version()`, and returns `<cache>/artifacts/<kind>/<hash>.<ext>` if it exists. The site passes `.cache`; tests pass a temporary directory. Otherwise it runs on tokio's blocking pool, writes through a temporary file and rename, and refreshes the file's modification time on later hits. It belongs to no revision, so edits neither cancel it nor wait for it, and two requests for the same thing share one run. Failures are not remembered. A semaphore limits how many run at once: every core for `build`, half of them for `serve`, so an edit always finds a free core. The same limit keeps large images from all being decoded at once.
9. `blocking` runs short blocking work, such as a git process, under a limit of one per core. The permit moves into the closure, so work whose caller was cancelled still counts until it ends.
10. **Cleanup.** `Engine::collect(revision)` drops nodes last verified before `revision`, skipping running ones. The caller passes a revision in which it has just asked for the whole site; passing the newest one would empty the graph if an edit had just landed. `Engine::prune(max_age)` deletes old files from the kind directories in `.cache/artifacts/` and nothing else: `.cache/` also holds unrelated files of the operator's.
11. An optional hook reports each query that runs, for tests and `-v`.

**Dependencies**: tokio, tokio-util, dashmap, parking_lot, futures-util, serde, serde_json, sha2. All are already in the lockfile.

### Phase 4: pages on the graph

**Commits:** Split document parsing from reading · Add golden pages for a fixture site · Give views summaries and gathered data instead of `Content` · Scan the site into engine inputs · Add file, date and document queries · Add summary, listing and link queries · Render posts and updates from the graph · Render notes from the graph · Render tag pages from the graph · Render the front page, credits and 404 from the graph · Generate feeds from the graph · Build styles and scripts from the graph · Check links and site errors in the graph · Measure an edit in process

**Golden pages.** `tests/golden.rs` runs the built binary, so the same test covers the old renderer and the new. It copies `tests/fixture/` to a temporary directory, commits it to a new git repository with fixed dates, runs `paxsite build` there, and compares HTML, RSS and the file list with `tests/golden/`. The fixture has its own small `assets/`: a short stylesheet naming one garden, the real fonts copied in, and the submodule once Phase 5 needs it. Font file names contain a hash that changes with the font code, so the file list replaces it with a placeholder. Capture the goldens from the old renderer, before any page moves.

**Views first.** `ViewContextBase`, `MarkdownConverter`, `summary`, `summary_list`, `dated_list` and `document_meta` are shared by every page type, so their signatures must change once, for all of them. Do that in its own commit, with `Summary` and `Resolved` (below) built from the old `Content`. Each later commit then only changes where one page type's data comes from, and unconverted pages keep the old loops.

**Inputs** (`src/site/inputs.rs`). Keep these tiny, so loading and editing are fast. Paths stay relative to the site root (`content/...`), so output does not change.

- `Dir(path)`: the names and kinds of its entries.
- `Stamp(path)`: length, modification time, time of the last change to its metadata, inode number, and a counter raised every time the watcher reports the file. The counter matters because two quick saves can share a length and a timestamp.
- `Head`: the `HEAD` commit and its time. `Settings`: drafts, base URL and similar. `FontCut`: the font files in use (Phase 5). `HashIndex`: the remembered file hashes, loaded once at start.

`Site::scan(root)` walks `content`, `static`, `assets/baked`, `assets/styles`, `assets/scripts` and `assets/source` (of the submodule, only `src/**/*.ts` and `figures/*.png`). `Scanner::rescan(paths)` updates the entries for changed paths; a site has one `Scanner`, and using it takes `&mut`. Ignore `*~`, `*.swp`, `*.swo`, `*.swx`, `.#*`, `#*#`, `4913` and `*.tmp`. The engine is made with a `SiteIo`, which queries reach through `cx.io()`: reading a file, asking git for a file's dates, and fetching a Bluesky post. The real one uses the disk, git and the network. `TestSite` uses a map of files, a map of dates and a fake fetcher, so many can run side by side.

**Queries** (`src/site/`)

| Query | Reads | Why it is separate |
|---|---|---|
| `Text(path)` | `Stamp` | Reads the file. Equal text stops here |
| `FileHash(path)`, `ImageSize(path)` | `Stamp` | Uses `HashIndex` when the path and everything in `Stamp` but the counter match, so 400MB of media is not re-read each start. `FileHashes` collects them all, and the front ends save that to `.cache/hashes.json` when they finish or go idle. Queries never write it |
| `GitDates(path)` | `Head` | Runs `git log --format=%cI --follow <commit> -- <path>` through `blocking`, with the commit from `Head`: what is checked out can be something else for a moment. Keep that exact command: a single-pass `git log --name-status` got the creation date wrong for 27 of 160 files |
| `Dates(path)` | `GitDates`; `Stamp` only if the file has no commits | Editing a committed file does not re-run git |
| `Raw(path)` | `Text` | Frontmatter and body; a `Result` |
| `Body(path)` | `Raw` | AST and word count |
| `Anchors`, `Links`, `Embeds`, `UsesMusicLibrary` `(path)` | `Body` | Small facts that rarely change when a body does |
| `Summary(path)` | `Raw`, `Body`'s first paragraph, `Dates`, tag aliases; the date of `music.json` if it uses the library | Title and short text (with their ASTs), excerpt, dates, tags, status, author, draft, route. **No word count**, which listings do not show |
| `Collection(kind)`, `RecentNotes` | `Dir`, `Summary` | `RecentNotes` returns only the five chosen files |
| `RailTree` | `Dir`, note titles, routes and dates | No excerpts, so editing one does not re-render every note |
| `NoteChildren(path)`, `NoteFolders(path)` | `Dir`, `Summary` | The appended index and the breadcrumbs |
| `TagConfig`, `TagIndex`, `TagMembers(tag)` | `tags.toml`, `Summary` | |
| `LinkTarget(path)` | `Raw`'s draft flag and redirect status, `Settings` | The route, or nothing for drafts in a build without them and for `#REDIRECT=` notes (`paxsite-content/src/lib.rs:655`, `:834`), so a published post cannot ship a dead link |
| `ResolveLink(dir, url)` | `Dir`, `LinkTarget` | |
| `NeedsPreview(path)` | `ImageSize` | |
| `BlueskyPost(url, dir)` | `Dir`, `Text` of its `post.json` | `Missing` when there is no archive yet |
| `MusicLibrary`, `MostListened` | `music.json`; the route of the note that uses the library | |
| `Highlight(language, code, kind)` | nothing | Runs in parallel per block |
| `Page(page)` | the above | HTML, or its errors |
| `Feed(kind)`, `Script`, `Sheet` | | `Sheet` has no font rules |
| `Stylesheet` | `Sheet`, `FontCut` | A new font cut does not re-run the bundler |
| `LinkErrors(path)` | `Links`, target `Anchors` | Same messages as `validate_document_links` |
| `SiteDiagnostics` | see below | Errors that belong to the site and not to one page |

**Pages gather, then render.** `Page::run` first collects everything it needs, with `all`: its own document, the summaries and trees it shows, and a `Resolved` value covering everything the ASTs it will render refer to, titles and short texts included:

- links, images, code blocks and inline code, and `<BlueskyPost>` embeds;
- the image in `<CityPoster image>`, which is an attribute inside an HTML node and uses the `_small` preview;
- the music library, for `<MusicLibrary />`;
- the document's own `hero.jpg` and `hero.txt`;
- for redirects, the target's route and preview image.

`Resolved` is keyed by source directory and URL together, because feeds and listings render several documents whose relative links differ. The page then calls its view, an ordinary function from that data to HTML, with no `await` in it. This is required, not a preference: `paxhtml`'s arena cannot be held across an `await` in a task that moves between threads. `ViewContextBase` loses `content` and `image_store` and gains `resolved: &Resolved`. If the converter meets something `Resolved` lacks, that is a bug in the gathering: highlight inline, or push an error for a link, image or embed. Views that show other documents (`listings::summary`, `dated_list`, `notes_index`, `tags`, `frontpage`) take `&Summary`; `document_meta` takes `&Summary` plus an optional word count. The highlighter becomes a process-wide `LazyLock`.

**Broken documents.** Bad frontmatter is an early `bail!` today (`paxsite-content/src/lib.rs:348`, `:351`, `:357`). A file that does not parse keeps its page, whose route comes from its path. `Summary` falls back to a title from the file name (for a post, its folder's name), dates from `Dates`, and no tags, excerpt or alternate redirect; `Page` fails with the error. Listings use the fallback, so indexes still render. Links to headings in such a document are not checked. A missing `hero.txt` (`lib.rs:409`) is an error on that page.

**Site errors**, all fatal in a build today, are reported by `SiteDiagnostics`: an invalid `tags.toml`; a used tag with no description (`content.rs:430`); a post folder with no `index.md` (`lib.rs:651`); an unresolved redirect (`lib.rs:1408`); a missing `about.md` or `credits.md` (`lib.rs:770-784`); a missing or invalid `music.json` (`content.rs:243`); a stylesheet or script that does not parse; and, from Phase 5, an invalid `gardens.toml`, a sheet naming a garden it lacks, and an empty submodule. `build` and `check` fail on them. So that `serve` can render the rest: a missing description is empty, a folder without `index.md` has no page, an unresolved redirect gets an error page, and an invalid `tags.toml` counts as empty, in which case missing descriptions are not reported. The same goes for `gardens.toml` and missing gardens.

**Other changes**

- `paxsite-content`: split `Document::read` into a pure `parse(path, text, ...)` and a disk wrapper. Drop the `fast` parameter from `Content::read` and `Document::read`, which only `paxsite-cli` then uses, and always use modification times there.
- The `MusicLibrary` date rule (`content.rs:214`) moves into `Summary`. Phase 1's drafts option becomes part of `Settings`.
- Replace the `Content::empty()` fixtures in `views/**`, `markdown.rs` and `content.rs` with plain view data, or a `TestSite`.
- `dump_tree`: under that feature, `Page` returns the JSON tree alongside the HTML.

**Checkpoint.** In the last measuring commit, time an edit in process: from `edit` to the finished HTML of the largest document, optimised, on real content. The target is under 4ms, which leaves 1ms for the watcher and the message. If it misses, profile before going on, and take the figures to the operator if the engine is the cause.

### Phase 5: slow work and asset baking

**Commits:** List every page in the graph · Cut fonts through the engine · Make image previews through the engine · Draw OG images through the engine · Build the icons from source · Add Églantine as a submodule · Grow the margin gardens during the build · Remove bake_assets and its output · Drop rayon · Keep slow results between deploys

1. Each kind is a `Make`, and its generator returns bytes instead of writing to the output directory:
   - `Preview`: source path and hash, size, filter. Covers `_preview` and `_small`.
   - `Og`: every field of today's `Preview` struct, author, `tokens.css`, and the path and hash of the icon source, hero image and font sources.
   - `Font`: face, axes, source hash, and the characters requested. Replaces `.cache/fonts/`.
   - `Icon`: `icon.png` at 128px and `favicon.ico` at 32px, from `assets/source/icon.png`. `Og` resizes the icon itself instead of reading `assets/baked/static/icon.png`, so no `Make` depends on another.
   - `Garden`: settings, figure hash, library hash.
2. A `Make` that reads a file must check that the bytes it read match the hash it was given, and fail if not. Otherwise a file edited in between is saved under the wrong key.
3. `version()` hashes the generator's own source (`include_str!` of its files) plus a manual constant for dependency upgrades (`resvg`, `image`, `hb-subset`), with a comment saying when to raise it.
4. **Fonts.** `PageCharacters(page)` reads `Page`; `WantedFonts` merges them for each face. `Stylesheet` must not read `WantedFonts`, or every edit would wait for the whole site. So the cut in use is the `FontCut` input: `build` asks for `WantedFonts`, makes the fonts, sets `FontCut`, and then asks for `Stylesheet`. `serve` does the same in the background (Phase 7). `FontCut` records the characters requested for each face and is remembered in `.cache/fonts.json`, which the front ends read at start and write after a cut. Both this and `hashes.json` sit outside `.cache/artifacts/`, so pruning cannot delete them.
5. **Églantine** is a submodule at `assets/source/eglantine`, from `https://github.com/cadaeix/eglantine-marginalia.git` at `30b7820c1310b7bbe5741e45da46b7b87c27c6ef`, with `shallow = true`. Drop `fetch_library`, `flate2` and `tar`. Set `submodules: true` on `actions/checkout` in both workflows. An empty directory is a site error that says to run `git submodule update --init`.
6. **Gardens** (`src/gardens.rs`, from `margins.rs`)
   - The `GARDENS` table moves to `assets/source/gardens.toml`.
   - `Library` strips the types with oxc and gives the modules and their hash. `GardenNames` runs it once in QuickJS to list the plants and figures it knows. `Gardens` checks the table against those names, so `build`, `check` and `serve` all report an unknown one.
   - Growing one garden makes its own QuickJS runtime and drops it. Loading the library each time costs a little, but gardens then grow in parallel and share nothing.
   - Add `opt-level = 3` entries for `rquickjs-core`, `rquickjs-sys` and the oxc crates to `[profile.dev.package]`. Update the comment in `margins.css` that points to `bake_assets/src/margins.rs`.
   - Before deleting `assets/baked/static/margins`, `icon.png` and `favicon.ico`, check the new output matches them byte for byte, and record the result and the time taken in the commit message. If they differ, stop and show the operator.
7. Leave `assets/baked/music.json` and `assets/baked/static/music-covers/` where they are. Moving `music.json` would change its last commit date, which the Music note displays.
8. `deploy.yml`: `actions/cache` on `.cache/artifacts`, key `artifacts-${{ github.sha }}`, restore-key `artifacts-`.

### Phase 6: `paxsite build`

**Commits:** List every output in the graph · Write only what changed and delete the rest · Fetch Bluesky embeds before rendering · Remove the old content loader · Remember file hashes between runs · Report the first error of a stylesheet · Test that incremental and clean builds match

1. **`Outputs`** maps every output path to a page, copied file, `Make` or literal. It is the only list of what exists, and the writer deletes anything missing from it, so an omission removes live files. It covers: pages, redirects, alternate URLs, tag aliases, `static/`, baked files, icons, gardens, post media and shared avatars, previews, OG images (tag descriptions feed theirs), fonts, feeds, the stylesheet, the script and the `.well-known` file. A document that does not parse stays in it.
2. **`build`**: check that the directory may be used, without writing to it; fetch Bluesky; ask for the fonts, `Outputs`, every page and every diagnostic. If there are errors, print them all, write nothing and exit 1. Otherwise ask for every `Make` at once, write the marker if the directory needs one, and write the site.
3. **Writing**
   - Skip a file whose bytes already match. Otherwise write a temporary file beside it and rename.
   - **Never write through an existing path.** `public/` currently contains 221 symlinks left by fast mode, pointing into `content/`, `static/` and `assets/`; writing to one would overwrite the source. Use `symlink_metadata`, treat any symlink as different, and rely on rename to replace the link itself. If a file is where a directory is needed, or the reverse, remove it first.
   - Then delete everything not in `Outputs`, except the marker, without following links, and remove empty directories.
   - Prune slow results unused for 30 days.
4. **Bluesky**: fetch every embed without an archive, the same ones as `serve` does. Archives that are there are left as they are: one that is broken or has lost some of its media is an error that the graph reports. Rescan the files that are new. A post that can't be fetched is an error, and doesn't stop the others. Run it through `Engine::blocking`: it uses `reqwest::blocking`, which panics if its client is built inside an async task, and it builds one only when something needs fetching, so archived posts alone would never show the mistake.

### Phase 7: `paxsite serve`

**Commits:** Add the serve profile and alias · Serve pages from the graph with axum · Watch sources and reload open pages · Measure reload latency · Check the rest of the site after an edit · Cut fonts in the background · Show errors over the last good page · Fetch new Bluesky embeds while serving

1. **Server** (`src/serve/`): axum 0.8 with `ws`, and `ServeFile` from tower-http 0.7 for media, which adds the range requests video seeking needs. Use 0.7, not the 0.6 already in the lockfile, which revalidates only by whole-second modification time. Look requests up in `Outputs`, never on the filesystem; a directory URL means its `index.html`, for static files such as `static/experimental/*/` as well as pages. Unknown paths get the 404 page with status 404. `/foo` redirects to `/foo/` when that is a page. Send `no-store` for pages, styles and scripts, and `no-cache` for other files, so a browser revalidates a replaced image. Remove `src/serve.rs`, `sha1` and `reload.js`.
2. **Handlers** just call `engine.get(...)`, which always answers from the newest revision. For a page they ask for one query, `Served(page)`, which holds the HTML and its `PageVersion` together. Two separate requests could straddle an edit and send old HTML marked as new, and that browser would never be told to reload. OG images and previews are made when first requested. Missing icons and gardens are requested at start and when their settings change.
3. **Watcher**: `notify` 9.0 with `EventKindMask::ACCESS_CLOSE | CREATE | REMOVE | MODIFY_NAME`, on `content`, `static`, `assets`, and the directory of `git rev-parse --git-path logs/HEAD`.
   - On Linux act on close-after-write and rename, with no debounce, then drain whatever else is queued. Elsewhere, use data-modified events with a 10ms quiet period.
   - Rescan a created directory. Ignore a created file until it is closed, with a recheck after 50ms for links.
   - A removal waits 50ms before it applies: vim and others move the original away before writing the new one.
   - An overflow event rescans everything, and watches it again.
   - `notify` does not follow links here. The watcher keeps a list of them, since a file behind one has two names and an event only gives one.
   - The site's root is watched too, for `content`, `static` and `assets` going away and coming back.
4. **After a change**, one loop calls `Scanner::rescan`, asks for the `PageVersion` of every open page at once, and sends `reload` where it differs from what that browser has. It then asks for `SiteReport` (every page's errors, `LinkErrors`, `SiteDiagnostics`, `WantedFonts`, missing embeds, and also `Outputs` and `FileHashes`, so that it covers the whole site and `collect` drops nothing still in use) **while also waiting for the next change**, with `select!`. A change drops the report's future before calling `edit`; the edit then supersedes the tasks behind it. Awaiting the report alone would make the next edit wait for the whole site. When a report completes, call `collect` with its revision.
5. **`PageVersion(page)`** hashes what a browser gets for the page, and nothing else: the HTML that is served, and the contents of each local file that it names (for a `Make`, its key), the stylesheet and the script among them, and of those that the stylesheet names. All of them count as they are served at that moment, so a last good copy counts in place of what has an error. Find the names by scanning the finished HTML and CSS for local URLs, in the graph, and look them up in the server, which has the last good copies. Replacing an image with one of the same size then still counts, and an error that changes nothing of what is served doesn't.
6. **Live reload**: the server appends `<script src="/__live.js" data-socket="/__live" data-version="<PageVersion>">` to HTML as it sends it, so the graph's pages stay identical to a build's. The client opens a WebSocket with its path and version. The server replies `reload` at once if that is out of date, which covers an edit landing while the page loaded. The version begins with when the server started, so a page from before a restart is out of date too.
7. **Fonts**: if `WantedFonts` has a character that `FontCut` did not **request**, make the new cut and set `FontCut`, which reloads open pages. While the site has errors, the new cut also keeps every character of the old one, since a page that can't be rendered asks for none. Compare with what was requested, not with what the font contains: the content has characters no face has, such as emoji, and comparing glyphs would cut again forever. An edit drops whatever waits for a cut and compares again, so a finished cut that no longer covers the newest `WantedFonts` is ignored. Unused characters do not trigger a cut. The last cut is kept in `.cache/fonts.json` for the next start.
8. **Errors**: keep the last good version of each page and send it with the errors laid over it; a page that never rendered gets an error page. Its version is that of what is served in its place, computed in one place (`Server::shown`) for the response and for the comparison. If the two disagreed, the page would reload forever; if the version had anything of the error in it, every open page would reload to an identical one whenever something broke, and again once it was mended. While something that decides which outputs there are can't be read (a directory, a document, `tags.toml`, `gardens.toml`), a path missing from `Outputs` is also answered with its last good copy. A listing that can still be rendered is shown as it is, without the broken document. If the stylesheet or script does not parse, keep sending the last good one; no fonts are cut until the stylesheet is mended, because it names the ones it was made with. Site errors are listed on every page and errors elsewhere as a count. These change without the page changing, so they travel in their own `errors` message, sent on connecting and whenever the set changes, along with any `Make` failure and any panic.
9. **Bluesky**: fetch every embed without an archive, one at a time and outside the engine's limits, once the site has been checked. Archives that are there are left as they are. A new embed shows a placeholder while it is fetched; the archive appearing on disk triggers the re-render. A failure is a diagnostic, retried on the next save of a document in the same directory.
10. **Timing**: with `-v`, print one line per change: `notes/x.md: 3 queries ran, 1 page, 1.8ms (scan 0.1, pages 1.6, send 0.1)`.
11. **Running it**: `[profile.serve]` inherits `release` with `incremental = true`, `codegen-units = 256` and `debug = "line-tables-only"`. Add `serve = "run --profile serve -- serve"` to `[alias]` in `.cargo/config.toml`. Restarting on Rust changes is then `cargo watch -w src -w paxsite-engine/src -w paxsite-content/src -w paxsite-music/src -w Cargo.toml -x serve`.

Measure latency as soon as reloading works, as listed, then again at the end of the phase, and record both in commit messages. AC.9 is met by the second.

### Phase 8: cleanup and docs

**Commits:** Remove code the graph replaced · Build the site and run the script tests in CI · Document the engine, the graph and the new commands · Mark the plan as finished

Remove what is left of `copy_dir`, `ImageStore` and `Timer`, and stale profile entries. Update the documentation (below). Before the final commit, run everything in AC.15 on exactly what it will contain, run the AC.9 test once more, and put `Closes #28` in its body. Then report the branch to the operator for merging. Delete the benchmark directory once the operator agrees.

## Acceptance Criteria

**The site**

- **AC.1** Editing a note's body, outside its first sentence, headings and links, re-runs `Page` for that note only.
- **AC.2** Changes spread exactly as far as they should. Renaming a note (its title is its file name) re-renders all notes through the rail, plus its tag pages and parent. Editing a post's title re-renders its page and the listings showing it, but no notes. Editing an excerpt re-renders the note, its parent and its tag pages, but no other notes, and the front page only if the note is listed there. A heading rename re-checks links only in documents that link there. A dates-only change re-parses nothing.
- **AC.3** After any sequence of edits, additions, deletions and renames, every output equals that of a fresh engine over the same files, byte for byte.
- **AC.4** Two `build`s of the same commit into different directories are identical, and a second `build` into the same directory writes no files.
- **AC.5** `build` removes output for a deleted document, and replaces a symlink in the output directory without altering the file it points to. It refuses the site root, a parent of it, or a non-empty directory it does not own, and changes nothing there.
- **AC.6** With content errors, including a document that does not parse, `build` lists them all, exits 1 and leaves the output directory untouched.
- **AC.7** Built from the pinned clone, output after Phase 1 matches the baseline exactly, apart from fixes to preview lookup. After Phase 6, HTML, RSS and the list of files still match; only the contents of `styles.css` and `scripts.js`, and font file names, may differ.
- **AC.8** `markdown_to_plaintext` keeps footnote definitions in source order, and bare URLs become links.
- **AC.9** With the largest document open, the median time from closing the saved file to receiving `reload` is under 5ms over 50 edits, in the `serve` profile on real content. The Music note is excluded and its figure reported. The same figure for edits made while the rest of the site is still being checked is also reported.
- **AC.10** `serve` survives a broken document and each site error: the server keeps running, pages are still served, the error appears on pages already open, and fixing the file clears it there.
- **AC.11** Saving by writing in place, by write-then-rename and by vim's move-then-create each gives exactly one reload, and never a 404 in between. (An edit that introduces a character the fonts were not cut for may cause a second.) Reading files triggers nothing.
- **AC.12** `serve` picks up CSS, JS, image, `tags.toml`, `gardens.toml` and new or deleted document changes, and a new commit, without restarting. An image replaced by another of the same dimensions counts.
- **AC.14** Minified CSS keeps the site's `@scope`, `@container`, `@property`, `light-dark()`, `color-mix()` and `oklch()` rules, and pages look the same.
- **AC.15** `cargo clippy --all-targets --all-features --all -- -D warnings`, `cargo test --workspace` and `node assets/scripts/bluesky.test.cjs` pass, and CI builds the site in release mode.
- **AC.16** A link to a draft fails a build without drafts and passes one with them; a link to a note that becomes a redirect fails both.
- **AC.17** A clean checkout with its submodule builds the icons and every garden without network access and without `bake_assets`; without the submodule, the error says how to get it. Changing one garden's settings re-grows only that garden. The first output matches the committed files byte for byte.
- **AC.18** Outside `paxsite-engine` and `src/serve/`, the site's code contains no threads, spawned tasks, locks, channels or semaphores, and the workspace has no direct `rayon` dependency.
- **AC.23** A new Bluesky embed is fetched by `build` before rendering. In `serve` it shows a placeholder, then the post, and a failed fetch is reported and tried again on the next save.

**The engine**

- **AC.13** Slow results are reused when their inputs match, made again when any input changes, made once when requested several times at once, and pruned only inside `.cache/artifacts/`.
- **AC.19** Queries requested together run at the same time, up to the number of cores. Parsing and rendering every page except the Music note, optimised, is at least 8 times faster with all cores than with one worker, on a machine with 16 or more.
- **AC.20** `edit` returns without waiting for running queries or slow work. `get` returns a value computed entirely from one revision, at least as new as the newest when it was called.
- **AC.21** For random graphs, edits and timings, every result equals that of a naive evaluator that recomputes everything.
- **AC.22** A panicking query gives an error to whoever asked for it, leaves the engine usable, and runs again on the next request.

## Test Strategy

Engine tests use small made-up queries. Site tests run on an in-memory `TestSite`. Server tests start the real server in-process on port 0 over a temporary directory and connect a WebSocket client.

| AC | Test |
|---|---|
| 1 | `site::tests::body_edit_renders_only_that_page` |
| 2 | `site::tests::{note_rename_reaches_rail_tags_and_parent, post_title_edit_skips_notes, excerpt_edit_skips_other_notes_and_front_page, heading_rename_rechecks_inbound_links, date_change_does_not_reparse}` |
| 3 | `site::random::incremental_matches_clean`: seeded scripts of 960 random operations in all over a fixture site covering every page type and component, comparing everything in `Outputs` after each. `Make`s are compared by key, and both engines set `FontCut` from `WantedFonts` first |
| 4 | `tests/build_cli.rs::{builds_are_reproducible, a_build_writes_what_changed_and_deletes_the_rest}`, `output::tests::only_what_differs_is_written` |
| 5 | `tests/build_cli.rs::a_build_writes_what_changed_and_deletes_the_rest`, `output::tests::{symlink_is_replaced_not_followed, dangling_symlink_is_replaced, file_and_directory_swap, refuses_site_root_and_parents, refuses_unowned_directory}` |
| 6 | `tests/build_cli.rs::errors_exit_1_and_leave_output_untouched`, which runs the binary; one unit test per converted panic and per site error, asserting its diagnostic; `site::tests::unparsable_document_stays_in_outputs` |
| 7 | Manual: `diff -r` of the pinned clone's output against the baseline, recorded in the last commit message of each phase from 1 to 6. Lasting cover: golden HTML for the fixture site, `tests/golden.rs::{pages_and_feeds_match, file_list_matches}`, whose site has tag aliases, redirects, Bluesky media, shared avatars, large images, the icons and one garden |
| 8 | `md::tests::{footnote_definitions_keep_source_order, bare_urls_are_links, undefined_footnote_reference_stays_text}` |
| 9 | `serve::tests::reload_latency_on_real_content`, `#[ignore]`d. It waits until the server is idle before timing and for `SiteReport` before each edit, then repeats without that wait for the second figure. Run it alone with `cargo test --profile serve -- --ignored reload_latency_on_real_content`, in a temporary `git clone` so dates come from git, with the working tree's `assets/` and `.cache/` files copied over it (`artifacts/`, `hashes.json`, `fonts.json`) |
| 10 | `serve::tests::{broken_document_keeps_last_good_page, bad_frontmatter_keeps_last_good_page, missing_hero_text_keeps_last_good_page, broken_post_keeps_its_index_and_tag_pages, broken_css_keeps_last_good_sheet, broken_js_keeps_last_good_script, no_page_reloads_for_an_error_or_once_it_is_mended, open_pages_show_and_clear_site_errors, failing_page_does_not_reload_in_a_loop, panicking_page_leaves_others_reloading}` |
| 11 | Once idle: `serve::tests::{in_place_save, rename_save, vim_style_save, reads_do_not_reload, character_no_font_has_cuts_once}` |
| 12 | `serve::tests::{css_edit_reloads, js_edit_reloads, same_size_image_edit_reloads (also asserts the no-cache header), same_length_quick_saves_both_reload, edit_during_page_load_reloads, edit_while_a_page_is_being_served_reloads, tag_description_edit_reloads, garden_edit_reloads, unknown_plant_shows_in_overlay, added_and_deleted_documents, new_commit_updates_dates}` |
| 13 | `engine::tests::{saved_result_is_reused, each_input_changes_the_key, simultaneous_requests_make_once, failure_is_retried, prune_stays_in_its_directory}`; `artifacts::tests::changed_source_is_not_saved_under_the_old_key` |
| 14 | `styles::tests::{minified_sheet_keeps_modern_rules, content_strings_survive_minifying}`. Appearance: operator check of a post, a note, the front page and a tag page, in both themes |
| 15 | CI, with new steps in `ci.yml` for the Node test and for `cargo run --release -- build --out <temporary directory>`, which also checks that the icons and every `/margins/` URL in the sheet exist. Do not dispatch `deploy.yml` from a branch: it publishes the live site. The first real deploy after merging confirms that workflow |
| 16 | `site::tests::{link_to_draft_follows_drafts_setting, link_to_new_redirect_is_an_error}` |
| 17 | `gardens::tests::{grows_every_garden, one_change_keeps_the_other_keys, library_change_changes_every_key, unknown_plant_is_an_error, sheet_names_only_known_gardens, missing_submodule_says_how_to_fetch_it}`, `icon::tests::sizes_and_formats`. `grows_every_garden` is `#[ignore]`d for its cost and run in CI with `cargo test --release -- --ignored grows_every_garden`; other tests use a site with one garden. Matching the committed files is a one-off check in Phase 5 |
| 18 | Clippy, which CI already runs with warnings as errors: a root `clippy.toml` lists the thread, task, lock, channel and semaphore types and functions of `std`, `tokio` and `parking_lot` under `disallowed-types` and `disallowed-methods`. `src/serve/`, test modules, `paxsite-cli` and `music-export` opt out with `allow`; `paxsite-engine` has its own empty `clippy.toml`. Plus a CI step that fails if `rayon` is in any workspace `Cargo.toml` |
| 23 | `site::tests::{missing_embed_is_a_placeholder, build_fetches_missing_embeds}` and `serve::tests::{new_embed_appears_once_fetched, failed_fetch_is_reported_and_retried}`, with a fake fetcher; `bluesky::tests::client_builds_inside_engine_blocking`, which needs no network |
| 19 | `engine::tests::queries_requested_together_run_together`, where as many queries as workers wait for each other at a barrier, so running them one at a time would hang; `site::tests::render_scales_with_cores`, run on the operator's machine in Phase 7 and recorded, and deleted since. It used real content already in memory, fixed dates and a warmed highlighter, so git and start-up costs did not decide the ratio |
| 20 | `engine::tests::{edit_does_not_wait_for_a_blocked_query, edit_does_not_wait_for_slow_work, slow_work_survives_an_edit, superseded_get_answers_from_the_newest_revision, simultaneous_edits_are_both_kept, queued_superseded_queries_never_run, result_built_on_a_discarded_value_is_not_kept, blocking_limit_counts_cancelled_work, collect_after_an_edit_keeps_the_graph}`. The fourth is change-then-undo, with the first change's task held until the undo has finished |
| 21 | `engine::tests::{random_graphs_match_a_naive_evaluator, equal_result_stops_the_spread, changed_reads_are_followed, dropped_reads_are_not_requested, removed_input_is_noticed}`. The random test varies seed, worker count and delays inside queries, with edits landing while others run |
| 22 | `engine::tests::{panic_reaches_the_caller, panicked_query_runs_again, try_all_contains_a_panic, fixing_a_panic_is_noticed_even_if_the_value_is_unchanged}` |

Known gaps:

- `incremental_matches_clean`, `grows_every_garden` and most of `tests/build_cli.rs` run only when asked to. They were part of every CI run at first, and took much of its time. A deploy starts with an empty graph and an empty output directory, so what they check can't affect it.
- AC.9 and AC.19's second half are not enforced in CI, because shared runners would make them flaky. AC.1 and AC.2 run in CI and catch the likeliest regression, which is too much work per edit.
- The random engine test samples timings; it cannot prove there are no races. Run it for 10 minutes once at the end of Phase 3 and record the seed count.
- AC.14's appearance check is manual; the repository has no visual test setup.
- The non-Linux watcher path is untested, because CI and the operator's machine are both Linux.

## Review Strategy

- Before handoff: a `plan_reviewer` pass over this file, with findings fixed or rebutted.
- During implementation: after each phase's automated tests pass, dispatch a `general` subagent to review that phase's diff against this plan and CONTRIBUTING.md.
  - Phase 3 gets the closest review, before anything depends on it. Check each rule under "How it works" against the code, and look for lost wake-ups, values from two revisions meeting in one result, a cancelled task leaving its node marked as running, and memory growth over many revisions.
  - For Phase 4, ask for reads that bypass the graph (`std::fs`, the clock, the environment) inside queries, and `HashMap` iteration that reaches output.
  - For Phase 7, ask about lost reloads and anything that makes the change loop wait.
- Fix or explicitly rebut every finding, with fixes in new commits. After any critical finding, review again.

## Documentation Strategy

- **`paxsite-engine/README.md`**: what it guarantees (AC.13, AC.19-22), how checking and superseding work, and how to write a query. Keep it to about a page.
- **CONTRIBUTING.md**: rewrite "Running the Dev Server", "Build Flags" and the agent rules on builds and release mode. Update Styles, Fonts, Margin Gardens, Key Files, Directory Structure and the crate table; describe `assets/baked/` as the music export only. Replace the "Fetching runs even in `--fast` mode" note. Cover cloning with `--recurse-submodules` and updating Églantine. Add a "Build graph" section: how to add an input, a query or a `Make`; pages gather, then render; no direct disk reads or concurrency in site code.
- **README.md**: new commands and the submodule; remove the `--poll` advice and the `--fast` section.
- **`docs/incremental-build.md`**: this plan, kept current as above. At the end, mark it finished and add the final measurements. It explains why things were built this way; CONTRIBUTING.md describes how they work now, and links to it.
- Comment the symlink rule and the `FontCut` input where they live in the code.

## Risks, Blockers, and Required Decisions

No open blockers. The operator approved building the engine, the parser, the query granularity and the CSS/JS tooling.

- **Engine bugs mean stale results.** AC.3 and AC.21 test for exactly that. The exposure is limited: every deploy starts with an empty graph, so only a saved slow result could carry a mistake into one, and those are keyed by the content that made them.
- **The engine could grow.** It serves one program. Do not add macros, eviction, saving of light queries or configuration without asking.
- **Latency.** The slowest page takes 3-3.4ms to parse and render, leaving under 2ms for file events, checking the graph, task switches, `PageVersion` and the message. None of those has been measured. The Phase 4 checkpoint and Phase 7's early test exist to find out in time. If either misses, profile first (the footnote map is cloned for every reference, for one), then take figures and options to the operator before adding section-level caching.
- **Edits while the site is being checked.** Superseded tasks stop at their next `await`, so a render already in progress finishes, holding its core for up to about 3ms. With many cores one is normally free; AC.9's second figure shows whether that holds.
- **Music note.** Its page holds tens of thousands of tracks and may take longer than 5ms, and it could dominate a cold render. Report the number; do not add section caching without asking.
- **Growing the gardens may be slow.** File times from the last bake suggest about 88 seconds between the icons and the gardens, including the download, probably unoptimised. That would add to the first build on a machine, and to CI when its cache is empty, but never to an edit. Time it in release as soon as it works. If a cold release build takes over 30 seconds to grow them, stop and ask the operator whether to keep the generated SVGs committed.
- **QuickJS uses the platform's maths library,** so gardens grown in CI could differ from local ones in the last decimal places. That would not be visible, but do not compare them across machines.
- **The submodule depends on someone else's repository.** If it disappears, new clones and CI cannot build the gardens. A fork under the operator's account would remove the risk; that is their choice.
- **Lightning CSS is an alpha crate.** Pin it exactly.
- **Uncommitted documents** use their modification time, so each save changes their date and re-renders whatever shows it. This matches current behaviour.
- **Phase 4 is large** because every view changes how it gets data. Convert one page type per commit behind the golden pages.

## Results

What was measured and found as the work went on.

- Baseline: `0aacc2e`, cloned to a temporary directory and built with drafts in release mode. It has 704 files, 223 of them HTML. Two builds of it are identical.
- Parser swap: `markdown_to_plaintext` gives the same text under markdown-rs and comrak for all 160 documents. All 704 output files match the baseline.
- Phase 1: 703 of 704 output files match the baseline. `updates/when-you-add-an-updates-section/index.html` differs by design: it linked to a preview that exists only for an image of the same name in another post, and now links to its own image.
- Minified stylesheet: 83KB becomes 50KB, or 19.7KB and 11.1KB gzipped. Chromium accepts the same declarations in both sheets. Screenshots of nine pages at two widths in both themes match those of the old sheet. The `scroll-fade` animation in `components.css` had to be written as longhands, because Lightning CSS moves `animation-timeline` into the `animation` shorthand, which browsers reject.
- Minified script: 22.7KB becomes 13.9KB, or 7.9KB and 5.1KB gzipped. Five pages have the same DOM after either script has run.
- Phase 2: apart from the page noted under Phase 1, only `styles.css` and `scripts.js` differ from the baseline.
- Engine: the random test matched the naive evaluator for 57,706 seeds in a 10-minute release run, and for 57,864 more after the review fixes. The crate grew past the size at which the plan says to stop and ask; the operator chose to continue without cutting it. `Engine::get_with_revision` was added to the API, because `collect` needs the revision an answer is for.
- Engine review: no critical findings. A panic outside a query's own code repeated the query for ever, and a stale query with many readers was looked into once per reader; both are fixed, with six smaller ones. Four points were left as they are:
  - A query that panics runs again for each reader that starts after it ended. Remembering the panic for the revision would need a way for the next request to clear it through the whole graph, and a panic is a bug to fix rather than a state to be fast in.
  - `Output::eq` runs under the lock of its own node, where only requests for that same result can wait.
  - The check of a graph does not look at the revision's token. Now that a stale node is looked into once, it takes well under a millisecond.
  - A removed input keeps a small marker for as long as the engine lives.
- Edits in process, before any server: the median of 50 edits, from telling the site of a changed file to that page's finished HTML, in the `release` profile on 32 threads.
  - The largest document, `updates/the-big-claude-down`, takes 3.5ms. The target was under 4ms.
  - The next is a note at 1.3ms. Every other document takes under 0.8ms.
  - The Music note takes 94ms. As planned, that is reported and not worked on.
  - Checking the site and rendering every document from nothing takes 0.28s, git included.
- Phase 2 review: no critical findings. The site looks and works the same before and after. Broken scripts and media queries that built without an error are now errors. Two points were left as they are:
  - The shader's source is in the script twice, because oxc inlines a constant and also keeps every top-level name. That costs about 50 bytes gzipped.
  - A fallback that a later declaration in the same rule overrides is dropped. The sheet has none that matter, and CONTRIBUTING.md says to use `@supports`.
- Phase 4 review: two critical findings. A file could stay in the inputs after its directory was gone, and a post could list the notes of a folder with the same id. Both are fixed, with nine smaller ones. The second review found that a change in the middle of a rescan could still leave a file behind. Rescanning was then rewritten to read each path once and replace everything known about it. Its random test, which also changes files while they are being read, passed for 600,000 seeds.
- Cached images: with warm caches the site builds in 1.4s, where the same build took 8.8s before previews and OG images went through the engine. Their bytes, and those of the fonts and icons, are the same as before.
- Gardens: all 17 match the committed files byte for byte. Growing them from nothing takes 3.8s in a release build on 32 threads and 5.7s on four, so the generated files need not stay committed.
- Phase 6: from the pinned clone, all HTML and RSS, every image, font, icon and garden, and the list of files match the baseline. Only the contents of `styles.css` and `scripts.js`, the font file names and the one page noted under Phase 1 differ. With warm caches the whole site builds in 0.54s, where it took 8.8s before Phase 5.
- Incremental against clean: no output differed from a new engine's in 96,000 random changes over 1,600 seeds. The first run found that Lightning CSS reports whichever of several errors it comes to first; the first in reading order is now given.
- Phase 5 review: two critical findings, both only through odd entries in `gardens.toml`: a name could lead outside the output directory, and `nan` and `inf` shared a cache key. Both are fixed, with nine smaller ones. It also noted that a narrow, tall image gets a `_small` preview larger than itself. That is how it was before this work, so it is left alone.
- Phase 6 review: seventeen findings, two of them critical. The worst were files that a build deleted from the site without an error, because `static/` was missing or a source was behind a link that led nowhere. Those are errors now. The rest are fixed too, except for two points that were settled without a change to the code:
  - Files in `static/` with the names of editors' temporary files are not published. CONTRIBUTING.md lists the names. A warning for each would also show up while an editor is saving.
  - The pre-push hook does not run `paxsite check`, because a deploy stops at the same errors before it publishes anything.
- Second review of the Phase 6 fixes: one critical finding, of the same kind. A link whose path runs through a file still counted as gone. It is an error now, and so are a pipe or a socket among the sources and links that lead back to a directory they are in. Builds also check each file against its hash as they copy it, since it could change after the site was checked. Three points were left as they are:
  - An image that a document shows and that isn't there is not an error, only a broken image. That is how it was before this work.
  - On a file system that ignores case, a file renamed only in case is deleted by the next build and written by the one after.
  - A post that can't be fetched is reported twice: as the error, and as a warning that its page shows a placeholder.
- Phase 7 review: no critical findings. The reviewer wrote a script that edits, breaks, renames and deletes files at random, switches branches and restarts the server with 15 tabs open, and then compares each tab with a new one. It found a page that stayed open after it had been deleted during an error. Edits behind links, directories that were removed and put back, and eight smaller findings were fixed with that. Running the script again after the fixes found three more ways to leave a tab out of date: a restart while a page loads, a branch that is left again while its dates are being read, and a change to what is served in place of a page with an error. With those fixed, 704 rounds and 27,000 reloads gave one difference. The rest of it:
  - That difference was an image that a page loaded while it was being rewritten in place with the bytes it already had. Nothing has changed when the write is over, so no reload follows.
  - Allowing a file to be read again is not noticed until something else happens to the file. Watching permissions would report every save of some editors twice.
  - No test notices if the server stops calling `collect`. Only the memory it uses would show it, and the engine has a test of its own.
- At the end: all HTML and RSS, every image, font, icon and garden, and the list of files still match the baseline, with the exceptions noted under Phase 6. Screenshots of nine pages of each, at two widths and in both themes, are identical. Another 96,000 random changes over 1,600 seeds gave no difference between an incremental and a clean site.
- Reload latency, on 16 cores with 32 threads and little else running, over three rounds of 50 edits each: the largest document takes 3.8 to 4.4ms from save to reload in the median, against a target of 5ms, so AC.9 is met. An edit that comes while the site is still being checked takes 3.1 to 4.1ms. The Music note takes 98 to 107ms, and up to 108ms during the check; as planned, that is reported and not worked on. With every core busy with something else, the medians for the largest document were 5 to 16ms.
- Scaling: rendering every page but the Music note takes about 61ms with one worker. It was at most 6 times as fast with more. A trace of every task showed that the engine kept all cores busy until most pages were done, and that one core then worked for another 4ms on the music library, which the front page needs for the most listened albums. The front page asked for that last; it now asks for everything at once.
  - Since then it is about 8 times as fast with 16 workers, and 6.5 times with all 32, measured while the machine had some other work. The second half of AC.19 asks for 8 times with all cores. The operator accepted this as close enough.
  - What was left was reading the library: 8ms on one core, however many there are. Its file has since changed from JSON to a line of text for each track, which takes half as long to read, and working out the library's links takes half as long too. Rendering is now 8.7 to 9 times as fast with all 32 as with one, so the second half of AC.19 is met, and the front page waits no longer than it would without a library.
