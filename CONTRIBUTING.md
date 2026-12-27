## Development Workflow

### Prerequisites

- **Rust**: Install via [rustup](https://rustup.rs/)
- **Git**: Required for automatic date retrieval from commit history
- **The submodule**: The margin gardens are grown by a library in `assets/source/eglantine/`. Clone with `--recurse-submodules`, or run `git submodule update --init` afterwards. The site can't be built without it
- **cargo-watch**, if the server should restart when its own code changes: `cargo install cargo-watch`

### Running the Dev Server

```sh
cargo serve
```

This is short for `cargo run --profile serve -- serve`. It serves the site, drafts included, at `http://localhost:8192`, and follows every source: an open page reloads within milliseconds of a document, style, script, image, garden or tag being saved, and after a commit. If something is wrong, open pages stay as they were and list the errors over the page. Fonts are cut again and new Bluesky posts are fetched in the background.

The server doesn't notice changes to the Rust code. To have it built again and restarted after each, with open pages reloading once it is back:

```sh
cargo watch -w src -w paxsite-engine/src -w paxsite-content/src -w paxsite-music/src -w Cargo.toml -x serve
```

**For agents:**
- **Always run** `cargo clippy` and `cargo fmt` after making changes to verify correctness.
- **The user may have a server running.** Give yours another `--port`, stop it when you are done, and build into a temporary directory with `--out` rather than into `public/`.
- **Building and running are fine.** Check a change in the output with `cargo run -- build --out <dir>` or in the served page, and not only by reading the code.
- **Use release mode only where it matters**: to measure something, or to build the whole site several times. Otherwise it takes longer to compile than it saves.

### System Dependencies

On Linux, the project links with `clang` and `lld`, which is faster (configured in `.cargo/config.toml`). Install with:
```sh
sudo apt-get install clang lld  # Debian/Ubuntu
```

Font subsetting builds HarfBuzz from source, so a C++ compiler is needed too. `.cargo/config.toml` builds it without exceptions and on pthreads, which keeps the binary off libstdc++ (NixOS doesn't put it on the library path).

### Commands

- `paxsite build [--out DIR] [--drafts]`: Builds the site and exits. This is the default. It builds into `public/` unless `--out` names another directory. It writes only the files that changed, and none if the site has errors. It deletes everything else in that directory, so it refuses one that holds the site or its sources, and any but `public/` that is not empty, unless a `.paxsite-output` file marks it as the builder's. It puts that file into every directory it builds into except `public/`.
- `paxsite check [--drafts]`: Reports what is wrong with the site without building anything: links and `#anchor`s that lead nowhere, documents, styles and scripts that can't be parsed, tags without a description, files that are missing or can't be read. It prints a line for each and exits non-zero if any is an error. Renaming a heading changes its anchor, which can break links in other documents. `build` fetches new Bluesky posts and then runs the same check. It can still fail after that, if it can't make a font, an image or a garden.
- `paxsite serve [--port 8192] [--public] [--no-drafts]`: Serves the site and reloads open pages when it changes (see above). It writes nothing to `public/`. `--public` accepts connections from other machines, and requests by any host name; without it, only `localhost` and addresses are answered.
- `-v` / `--verbose`: Shows the timing of each step, or while serving, what each change took.

```sh
cargo run -- check --drafts
```

### Styles

The stylesheet is plain CSS in `assets/styles/`. `site.css` imports the rest in order, and with them `syntax.css`, the syntax highlighter's theme, which is generated. `src/styles/mod.rs` bundles them, minifies the result with Lightning CSS and puts it into `/styles.css`, behind the fonts' generated `@font-face` rules. A new file must be imported in `site.css`. No browser targets are set, so newer syntax is served as it is. Lightning CSS still drops a declaration that a later one in the same rule overrides, such as `100vh` before `100svh`, so put a fallback for older browsers behind `@supports`.

### Page Grid

Posts, updates and notes lay out on one grid, `.page-grid` in `layout.css`, inside the frame the header and footer share: a side column, the measure and a margin column of the same width (`--side-width`, `--measure` and `--grid-gap` in `tokens.css`). A document goes in the measure and the margin unless placed, so every document's text starts in the same place and sidenotes have the margin; the side column holds a post's contents or the notes rail. Narrower than the whole grid, the margin column goes; narrower than 64rem, everything stacks. Container queries can't read tokens, so the widths that follow from them are written out in the queries, and a test in `src/styles/mod.rs` fails with the right number when one no longer does. The listings, the front page and the credits keep the narrow frame (`.frame-narrow`) and their own layouts.

### Fonts

The site's faces are cut at build time by `src/fonts/`, from the originals in `assets/source/fonts/` (each beside its licence): Source Serif 4 roman and italic, Fraunces, Figtree and Alegreya as variable TTFs from google/fonts, and Iosevka's static Regular from its 33.3.6 release.

Once every page is rendered, the build looks at the HTML of each (those that load `/styles.css`) and gives each face the characters of the elements it's used for: the wordmark (Alegreya) the site's name in `.site-brand`, the display face (Fraunces) `h1`–`h3`, the reading face (Source Serif) `.prose` (leaving out its `.embed`s) and the other reading text, the mono face (Iosevka) `code`, `pre`, `kbd` and `samp`, and the UI face (Figtree) everything. The elements are listed in `Role::selectors` in `src/fonts/text.rs`, and a test compares them with the rules in the sheet that name each face. This is by element, not by evaluating the CSS, so it errs towards spare glyphs. All faces but the wordmark also get printable ASCII, the sheet's `content:` strings, the characters in the script (anything it might insert), and the ellipsis and quotation marks the browser draws; every character also brings its other case.

Each variable font is then instanced with HarfBuzz to what the sheet uses: the weight axis narrowed to the weights it asks of that face, optical size narrowed to that face's sizes on the type scale, and Fraunces' `SOFT` and `WONK` pinned to their defaults. These are set per face in `FACES` in `src/fonts/mod.rs`, which also generates the `@font-face` rules (weight ranges matching the instances, `font-display: swap`). If the sheet starts using a new weight, size range or face, update `FACES`; its tests check the families, the `--font-weight-*` tokens and the ends of each size range against `tokens.css`.

Results are cached in `.cache/artifacts/font/` (gitignored), keyed by the original, the axes, the character set, the code that cuts (`axes.rs` and `subset.rs` in `src/fonts/`) and the versions of the libraries it uses, and served as `/fonts/<face>.<key>.woff2`. A build whose text hasn't changed reuses them; a change costs a few seconds. The server only cuts them again when the pages ask for a character that the last cut wasn't asked for, and keeps that cut in `.cache/fonts.json`.

### Margin Gardens

On windows wide enough to leave room beside the page's frame, each page has a plant either side of its frame, drawn by [Églantine](https://github.com/cadaeix/eglantine-marginalia). Each section has its own pair (`--garden-start` and `--garden-end`, set in `tokens.css` for the front page and in `sections.css` for the rest), and `margins.css` places them: like bookends, each hangs from the header's border with its stems against the frame and its leaves reaching into the margin, cropped at the window's edge when the margin is narrow. Every document shares one frame (see Page Grid), so their gardens stand in the same place. A post, update or note with nothing in its margin column (no sidenotes, city posters or music library) gets a wider end garden instead, its section's `--garden-end-reach` (sweet pea, jasmine and maidenhair fern, set in `sections.css`), grown in a wider column so it reaches across the empty column from the text's edge. A post or update without contents likewise gets a wider start garden, `--garden-start-reach` (vetch and cornflower), across its empty side column. The drawings are white ink on clear paper, drawn as backgrounds and inked in the section's accent by an SVG filter in the layout (`#garden-ink`), so they follow the section and the theme without a copy per colour, and paint nothing until they've loaded.

`src/gardens/` grows them during the build and keeps them in `.cache/artifacts/garden/`. Églantine is TypeScript, and a submodule in `assets/source/eglantine/`: its types are stripped with oxc and it runs in QuickJS, so no Node is needed. `assets/source/gardens.toml` lists the gardens: each has the name of its plant in Églantine's calendar, the calendar figure visiting or resting beside it if there is one, and the moment it is drawn at. A new garden also has to be named in the sheet. A plant, a figure or a garden that doesn't exist is an error.

To move to a newer Églantine, check it out in the submodule, look at the gardens with `cargo serve`, and commit the submodule. Every garden is grown again, and a plant can change its shape or its name. `cargo test --release -- --ignored grows_every_garden` checks that all of them still grow.

## Project Structure

This is a static site generator written in Rust that produces a personal blog/notes website.

### Content Types

The document types, defined in `paxsite-content/src/location.rs`:

1. **Blog** (`content/blog/`) - Long-form posts with TOML frontmatter
2. **Update** (`content/updates/`) - Shorter updates with TOML frontmatter
3. **Note** (`content/notes/`) - Wiki-style notes, hierarchical folders, optional TOML frontmatter
4. **Page** (`content/about.md`, `content/credits.md`) - The introduction on the front page, and the credits, with TOML frontmatter

### Document Metadata

**Blog/Update posts** use TOML frontmatter between `+++` delimiters:
```toml
+++
title = "Hello, again!"
short = "A new beginning."
datetime = 2025-02-02T00:00:00Z

[taxonomies]
tags=["personal", "meta"]
+++
```

Every tag used by a blog post, update, or note must be described in `content/tags.toml` (one line of inline Markdown, which opens the tag's page); a tag without a description fails the build, and a description nothing uses is a warning when drafts are included. Tag pages group their documents into Posts, Updates, and Notes, omitting empty groups. Posts and updates sort by publication date; notes sort by last modification, newest first. Tagged notes use the same summary layout as posts and updates, with the folder path between the date and tags. Their summary text is the first sentence of the opening paragraph, or the whole paragraph if it has no full stop. The shared extractor is `paxsite_content::md::note_excerpt`, which returns plain text from a parsed Markdown description.

Tag renames use an `[aliases]` table at the end of `content/tags.toml`. Each entry maps an old name to a canonical tag with a description:

```toml
[aliases]
jc3vrs = "jc3vr"
```

The old `/tags/jc3vrs/` page redirects to `/tags/jc3vr/`. Aliases do not appear in tag indexes. Document tags resolve to their canonical names before rendering and indexing, including older frontmatter that still uses an alias. Duplicate names collapse to one tag per document. Alias chains resolve directly to the final target. Cycles, missing targets, and names that have both an alias and a description fail validation. Tag names use lowercase ASCII letters, digits, and hyphens; `index` is reserved for the tag index page.

Document headings and listing summaries use `src/views/components/document_meta.rs` for slash-separated metadata. Their shared styles are in `assets/styles/metadata.css`. Full headings include the word count, and the type of a post or an update (a note has its breadcrumb instead); summaries include a note's parent folders. Optional author credits appear as a separate segment. Draft labels and tags follow the other metadata.

**Notes** derive their title and dates from the filename and Git:
- `title` = filename (without `.md` extension)
- `datetime` = first Git commit date; `last_modified` = last Git commit date (an uncommitted file uses its modification time, and it is an error if Git can't say). Notes display `last_modified`, or for the note that shows the music library, the date of its export if that is later.
- The folders become the breadcrumb above the title: `content/notes/Hardware/Laptop.md` is "Laptop", under "Notes / Hardware"

Notes may start with optional TOML frontmatter. The supported top-level fields are `taxonomies`, `authored_by` and `status`; titles and dates remain derived. `authored_by = "Claude Opus 5.5"` displays as "by Claude Opus 5.5" in the metadata row, outside the body and excerpt. `status = { kind = "paused", year = 2019 }` is the state of a project: `active`, `done`, `paused` or `abandoned`. The year is optional, and an active one has none. Existing notes without frontmatter need no changes.

```toml
+++
[taxonomies]
tags = ["blackbird"]
+++
```

### Creating Content

**New blog post:**
```
content/blog/<slug>/index.md
```
Create a folder with your post slug, then add `index.md` with TOML frontmatter. Images and other assets go in the same folder and can be referenced with relative paths.

**New update:**
```
content/updates/<slug>/index.md
```
Same structure as blog posts, but for shorter updates.

**New note:**
```
content/notes/<Category>/<Subcategory>/<Title>.md
```
Frontmatter is optional. `<!-- more -->` divides the description from the rest, and a note without it is an error.

A folder's `index.md` automatically ends with a compact index when it has immediate child pages. Each entry has a smaller, note-coloured title link and the shared note excerpt, without a metadata row. Subfolders with index pages appear first, then notes, each alphabetically by title. Leaf folders appear as notes. Redirects and folders without index pages are omitted. No Markdown component marker is needed; an ordinary note or a folder without eligible child pages gets no appended index.

### Key Files

| File | Purpose |
|------|---------|
| `paxsite-content/src/location.rs` | Where documents are: `Location::of` gives a document's type, name and URL from the path of its file, and `note_path` leads back. Nothing else derives one from the other |
| `paxsite-content/src/document.rs` | What a document's file says. `Source::parse` gives a document, or the note that a note redirects to |
| `paxsite-content/src/frontmatter.rs` | Where frontmatter ends, and editing it without touching the rest of the file |
| `paxsite-content/src/bluesky/` | Bluesky posts: the API (`api.rs`), fetching (`fetch.rs`), the archives (`archive.rs`) and addresses (`url.rs`) |
| `src/site/` | The site as a graph of queries, each run again only when something it read has changed. Each subject has a module, such as `tags.rs` or `embeds.rs`, with its queries, its files in the output and what can be wrong with it. `inputs.rs` is what the graph reads from disk, `pages.rs` which pages there are and what each shows, `published.rs` all the files together, and `report.rs` everything that is wrong |
| `src/serve/` | The development server: watches the sources, renders what is open first, and tells browsers to reload or what is wrong |
| `src/markdown/` | Markdown to HTML: the conversion, what it refers to outside itself (`resolved.rs`), and the components that only Markdown has. The views use it, and it knows nothing of them |
| `src/views/document.rs` | The one document renderer for posts, updates and notes (heading, meta row, contents, body) |
| `src/views/listings.rs` | Page heads, index rows, summaries and dated rows, shared by the indexes, tag pages and front page |
| `src/route.rs` | Every page and fixed file: its URL, its place in the output, and its preview image |
| `src/section.rs` | The sections (blog, updates, notes, tags, credits): their names, the lines under them, their URLs and which colours they have |
| `src/views/page.rs` | The frame around every page: its metadata, header and footer |
| `src/views/stream.rs` | The index and the post pages of the blog and the updates |
| `src/views/feed.rs` | Their RSS feeds |
| `src/views/notes.rs` | Note pages and the notes rail (the tree, which opens and closes with checkboxes, so it works without script; on wide pages another checkbox hides the rail and centres the note, and script remembers that choice between pages) |
| `src/components/` | Components that both the views and Markdown are drawn with: links, headings, dates |
| `src/views/components/` | Components of the views alone: metadata, tags, the index of a folder of notes |
| `src/og_image/` | OpenGraph image generation (1200x630 PNG): a contour field seeded by the image's URL, in its section's colours, or the document's hero image softened into the background where it has one, with the site's faces instanced from `assets/source/fonts/`. `src/site/cards.rs` decides what each page's image says |
| `src/fonts/` | Font subsetting: characters from the built pages, HarfBuzz instancing, WOFF2, cache, `@font-face` rules |
| `src/main.rs` | Commands |
| `src/build.rs` | `build` and `check` |
| `src/session/` | What `build`, `check` and `serve` share: opening the site with what earlier runs found out, choosing the fonts that its stylesheet names, and saving what the next run can use |
| `src/layout.rs` | Where the sources, the cache and the output are in the site's directory |
| `src/output/` | Which directories the builder may write to and delete from (`mod.rs`), and writing only what differs (`sync.rs`) |
| `src/cache.rs` | The files that keep what is remembered between runs, such as the hashes of files |

### View Rendering

- Uses `paxhtml` crate with `html!` macro and `bumpalo` arena allocation
  - `bump` in code examples refers to a `bumpalo::Bump` arena allocator that `paxhtml` uses for efficient memory management
  - Views receive a `ViewContext` which contains a reference to the bump allocator
- `page::page()` wraps what a page shows in the header, the footer and the metadata, which follow from its `PageInfo` and so from its `Route`. `page::narrow()` is the same for a page in one narrow column
- `document::render()` gives a post, an update or a note, and its contents apart from it. `stream::post()` and `notes::note()` arrange them on their pages
- `ViewContext::document()` renders all of a document's Markdown, and `ViewContext::line()` a title or a description
- `Option<paxhtml::Element>` resolves to `Element::Empty` when `None`, so use monadic operators instead of if-else:
  ```rust
  // Prefer this:
  {some_option
      .filter(|x| condition)
      .map(|x| html! { in bump; <span>{x}</span> })}

  // Over this:
  {if let Some(x) = some_option {
      if condition {
          html! { in bump; <span>{x}</span> }
      } else {
          paxhtml::Element::Empty
      }
  } else {
      paxhtml::Element::Empty
  }}
  ```

- Prefer the `html!` macro for all view/component code. The `Builder` API should only be used in `src/markdown/` where programmatic element construction is necessary, and in `src/components/heading.rs`, whose tag depends on the level; everywhere else, use `html!` for readability and consistency.

### Build Graph

`src/site/` describes the site as a graph of queries, which `paxsite-engine` runs. `build`, `check` and `serve` ask the same graph for different things, and after an edit only what it affects runs again. [The engine's README](paxsite-engine/README.md) says how it works and how to write a query, and [docs/architecture.md](docs/architecture.md) describes how the whole site fits together.

- **Pages gather, then render.** The query for a page (`src/site/pages.rs`) first asks for all that the page shows: its document, the summaries that it lists, the images, links, embeds and code in it. All of it goes into one value from `src/views/data.rs`, a `Gathered`, which says what Markdown it has. What that refers to is looked up, and the view is called with the value. A view is an ordinary function that reads nothing and waits for nothing. A page should ask for summaries rather than whole documents, or it runs again after every edit to any of them.
- **No query reads the disk by itself**, nor the clock or the environment. `inputs.rs` is the only description of what is on disk: `Dir` has the names in a directory and `Stamp` the state of a file. `Text`, `FileHash` and `ImageSize` in `files.rs` read contents through `cx.io()`, and depend on the `Stamp`.
- **No threads, tasks, locks or channels** in the site's own code. Ask for things together with `cx.all` or `join!`, and the engine runs them at once. Clippy enforces this outside `paxsite-engine`, `src/serve/` and tests (see `clippy.toml`).

To add something:

- **A query**: a struct that is the question, with an `impl Query`. Its `LEVEL` lists the queries it reads, and the shared functions that read for it, such as `RESOLVE_LEVEL` for `resolve`. One that reads only inputs has none. What it finds wrong goes into its output as a `Diagnostic`.
- **A file in the output**: add it to the `Part` of its subject, such as `TagPages` in `tags.rs`. `published.rs` puts the parts together into `Outputs`, which `build` writes and `serve` answers from. A new part has to be added there, or if it has pages, to `AllPages` in `pages.rs`. A file has a `Rank`, which decides which of two at one path is published. Two of the same rank are an error. If the file is text, it is a kind of `TextOutput`, whose query gives the text and what is wrong with it. `build`, `serve` and the report of errors treat all of them alike.
- **An error**: if rendering finds it, report it through the `ViewContext`. If it comes up in deciding which files there are, add it to the `Part` as a `problem`. While there is one, files can be missing because of it, so the server goes on serving those that it had. One that no file shows, like a broken link, is a query that `SiteReport` (`report.rs`) asks for. An error fails a build, and the server shows it on open pages.
- **An input**: only for what comes from outside. It is set in `inputs.rs` while scanning, and the watcher has to see it change.
- **A directory of sources**: an entry in `ROOTS` (`src/layout.rs`). It is then scanned and watched, and nothing is ever built into it.
- **Slow work**, from a tenth of a second on: an `impl Make`, like `src/icon.rs`. Its result is kept in `.cache/artifacts/` by the hash of its value and its `version()`. That comes from `artifacts::version`, which takes the source of the code that makes it, so keep that in files of its own, and the names of the crates that decide what comes out, whose versions it reads from `Cargo.lock`. The files it reads go into the value as `Source`s, which `sources()` lists: one that isn't there is then an error before anything is made, and their hashes are remembered for the next run.

Two kinds of test guard the output. `tests/golden.rs` builds the small site in `tests/fixture/` and compares it with `tests/golden/`; run it with `PAXSITE_BLESS=1` after a change that is meant to alter pages, and look at the difference. `src/site/random.rs` changes that site at random and checks that every output is what a new graph gives. It is slow and doesn't run by itself, so after a change to a query or the engine, run it with `cargo test --release -- --ignored incremental_matches_clean`. A mistake that it would find shows as something stale in `cargo serve` or in a second build, but never on the live site, which is always built from nothing. If you add a kind of page or component, add it to the fixture, so that both cover it.

### `paxhtml` `html!` Macro Syntax

The `html!` macro uses JSX-like syntax with some Rust-specific extensions:

- **Arena allocator**: All `html!` invocations require `in bump;` to specify the arena:
  ```rust
  paxhtml::html! { in bump; <div>"hello"</div> }
  ```
- **Hyphenated attributes**: Write them in camelCase; `ariaLabel={label}` renders as `aria-label`.
- **Attribute values**: Expressions use `{expr}`, which calls `.to_string()` on the value. String literals and booleans work directly:
  ```rust
  <a href={url} class="my-class" disabled>...</a>
  ```
- **Attribute spread**: Use `{expr}` in attribute position (outside a `name={value}` pair) to spread an iterable of `paxhtml::Attribute`:
  ```rust
  let extra_attrs = some_condition.then(|| [
      paxhtml::Attribute::new(bump, "target", "_blank"),
      paxhtml::Attribute::new(bump, "rel", "noopener noreferrer"),
  ]);
  html! { in bump; <a href={url} {extra_attrs.into_iter().flatten()}>...</a> }
  ```
- **Child interpolation**: `{expr}` for single elements/text, `#{iter}` for iterating over collections:
  ```rust
  <ul>#{items.iter().map(|item| html! { in bump; <li>{item}</li> })}</ul>
  ```
- **Components**: PascalCase tags are treated as function calls. The function receives `(bump, Props)` where props are populated from attributes using `DefaultIn` for defaults:
  ```rust
  <Link external underline target={url}>"click me"</Link>
  // Expands to: Link(bump, LinkProps { external: true, underline: true, target: url, ..DefaultIn::default_in(bump) })
  ```
- **Fragments**: Use `<>...</>` for fragment syntax, or `Builder::new(bump).fragment(iter)` programmatically

### Code Organization

Within each module, organize code as follows:
1. **Public API first** - all `pub` structs, enums, and functions at the top
2. **Private implementation below** - constants, helper functions, and internal types
3. **Order by use** - private items should appear in the order they're called/used by the public API (topological order)

### Directory Structure

| Directory | Purpose |
|-----------|---------|
| `public/` | Build output (gitignored). A build writes the files that changed and deletes those that are not part of the site |
| `static/` | Static files copied as-is to output (CNAME, etc.). Here as everywhere, names that editors give their temporary files are ignored: `4913`, `.#…`, `#…#`, and those ending in `~`, `.swp`, `.swo`, `.swx` or `.tmp` |
| `assets/styles/`, `assets/scripts/` | The stylesheet and the script, each bundled and minified into one file. Every `.js` file is part of the script, in a file for each feature |
| `assets/source/` | What the build makes other files from: `icon.png`, `fonts/` (the faces' originals and licences), `gardens.toml` and `eglantine/` (the margin gardens) |
| `.cache/` | What is kept between builds (gitignored, and safe to delete): slow results such as subset fonts in `artifacts/`, and the hashes of files in `hashes.json` |
| `assets/baked/` | The music library and its cover art (generated by `music-export`) |
| `content/` | Markdown content (blog/, updates/, notes/) |
| `static/88x31/` | 88x31 button images for the frontpage (must be saved locally, no hotlinking) |

### Custom Components in Markdown

Custom components are written as PascalCase HTML tags in markdown. `paxsite-content/src/md/component.rs` reads them into the syntax tree, as a `Component`:

**Void (self-closing) components:**
- `<MusicLibrary />` — Interactive music library display
- `<PrMeta date="2025-11-06" add=128 sub=1 />` — Date and diff stats of a pull request, in brackets
- `<PrMeta start="2025-11-08" end="2025-11-12" add=3130 sub=876 closed />` — The same with a range of dates. `closed` is for one that was not merged
- `<PrTimeline />` — Renders a Gantt-style timeline of every PR mentioned in the document: a link to one on GitHub with a `<PrMeta>` after it
- `<MonthDayDate date="2025-11-06" noyear />` — Formatted date
- `<MonthDayDateRange start="2025-11-06" end="2025-12-14" noyear />` — Date range
- `<BlueskyPost post="https://bsky.app/profile/handle/post/rkey" />` — Archived Bluesky post embed (data fetched into `_bluesky/<rkey>/post.json` beside the Markdown source on first build)

**Paired (block) components:**
- `<CityPoster image="path">...content...</CityPoster>` — Two-column layout with image and text

Their HTML is in `src/markdown/components/`, and that of the dates in `src/components/date.rs`. `markdown::render` takes the Markdown, its `Origin` (the file it is from and where it is shown, which decide what its URLs become) and a `Mode`. `Mode::Blocks` renders a document in `<section>`s that follow the outline: each heading and what follows it, up to the next heading at its level or above, is a section. The caller puts the result in a `.prose` element (a document's `.document-body`, the front page's introduction, the credits). The block components (`<PrTimeline />`, `<BlueskyPost />`, `<MusicLibrary />`, `<CityPoster>`) render where they're written, with an `.embed` class on their root; the prose rules are written in `@scope (.prose) to (.embed)`, so they never reach into a component, and `.embed` puts the chrome's text styles back. In a title, a description or a footnote (`Mode::Inline`) they are errors. Footnotes are rendered in place, beside their markers (`.fn`, `.fn-mark`, `.fn-note`).

### Bluesky Post Embeds

`<BlueskyPost>` tags trigger automatic fetching and caching of post data from the Bluesky API:
- Each post has an archive folder at `_bluesky/<rkey>/` beside the Markdown source. It contains `post.json`, `image-<index>.<ext>` attachments and an optional `poster.<ext>`. The cache records these asset paths relative to the source directory. Image assets retain this directory structure in the output; JSON stays source-only. Note discovery ignores `_bluesky` folders.
- Author avatars live once per author under `content/_bluesky/avatars/<handle>-<content-hash>.<ext>` and are recorded as site-root-relative paths (`/_bluesky/avatars/...`). Identical bytes share one file, so an author's avatar is never duplicated across posts or content directories. The build publishes each referenced avatar once, in `_bluesky/avatars/`; avatars are not copied into individual post output directories. Old content-addressed avatars are retained because posts archived against them still reference them; an unreferenced file can be deleted by hand.
- Image attachments retain their alt text and dimensions. Image and video attachments inside a quote-with-media wrapper use the same rendering; nested quoted posts are not expanded.
- Video files are not backed up. The page streams Bluesky's remote HLS playlist when playback starts, using native HLS where supported and the vendored hls.js light player otherwise. The non-native player shows a centred play overlay on the poster, then standard video controls during playback. The linked post timestamp remains available when playback fails or JavaScript is disabled.
- The footer shows the post's ISO 8601 UTC datetime, linked to the original post, followed by engagement counts and `archived <datetime>` from the cache's `fetched_at`. Displayed datetimes use seconds without fractional digits; cached timestamps remain unchanged.
- An archive is written in one step, once all of its media is there, and is never refreshed. Each source directory retains its own archive and local image filenames, including when the same post appears in several directories; avatars are shared.
- Image downloads have time and size limits. One that fails, the avatar's included, leaves the post without an archive, to be fetched again. Posts are fetched before anything is rendered, so a new one is part of the same build. A post that can't be fetched, or an archive that has lost some of its media, fails the build.
- `paxsite-content/src/bluesky/archive.rs` owns the archive's format, and says whether one can be used. Fetching is in `fetch.rs` beside it; rendering in `src/markdown/components/bluesky_post.rs`; player setup in `assets/scripts/bluesky.js`. The pinned player version and licence are in `static/vendor/`. Run the player event tests with `node assets/scripts/bluesky.test.cjs`; these use a simulated document and do not start a browser.
- `paxsite-content/src/bluesky/url.rs` reads and makes every address on Bluesky (`PostUrl`, `profile_url()`, `hashtag_url()`).

### Workspace Crates

| Crate | Purpose |
|-------|---------|
| `paxsite` (root) | Main SSG: markdown rendering, views, build orchestration |
| `paxsite-content` | Content layer: document types, frontmatter and Markdown parsing, standard.site records, and the Bluesky API and archives |
| `paxsite-engine` | The incremental query graph that the site is built on (see its [README](paxsite-engine/README.md)). It knows nothing about the site |
| `paxsite-cli` | CLI tool for creating content and publishing to standard.site (the `atproto` module: OAuth localhost public client + record writes) |
| `paxsite-testing` | What the tests of several crates need: temporary directories, Git repositories in them, and copies of the site in `tests/fixture/`. Only for tests |
| `paxsite-music` | Music library types shared by the SSG and `music-export`, plus the front page's `most_listened` |
| `music-export` | Exports the music library to `assets/baked/music.txt` (run manually; see below) |

## Music Library

`assets/baked/music.txt` is the music library behind `<MusicLibrary />` and the front page's most-listened albums. It's committed, and regenerated by hand with:

```sh
cargo run -p music-export
```

(pass a path to write somewhere else). It reads the server URL and credentials from Blackbird's config (`~/.config/blackbird/config.toml`, the `[server]` section), fetches the library over the Subsonic API, and counts each album's scrobbles in the 30 days before the export through Navidrome's native API, which needs Navidrome 0.64 or later. It also saves the covers of the albums the front page shows to `assets/baked/static/music-covers/` (also committed), and removes covers that have dropped off. 

The format is defined in `paxsite-music/src/text.rs`: a line for each album, with a line for each of its tracks below it, and tabs between the fields. `git diff` then shows a change to a track with its title, and names the album above it. Exports up to December 2026 were JSON, in `assets/baked/music.json`. The file was converted without a new export, so the first export after that shows only what changed in the library.

## standard.site Publishing

The site can mirror its blog/update posts to a PDS as [standard.site](https://standard.site/)
records, making them discoverable on the AT Protocol network while the content stays here.

### How it works

- **Config**: site identity (author/name/description/base URL) and the AT Protocol DID live in
  `paxsite_content::CONFIG` — the single source of truth, for the views as well.
  No on-disk config file is involved.
- **Publication**: a singleton `site.standard.publication` record at a fixed rkey, so its AT-URI is
  fully derived from the DID — nothing is persisted. The rkey is a TID
  (`standard_site::PUBLICATION_RKEY`) because the lexicon declares `"key": "tid"`: a PDS validates
  record keys against the published schema on write, and rejects anything else with
  `Invalid record key for site.standard.publication: Invalid TID string format`. The key is
  hardcoded rather than minted at publish time so the AT-URI stays derivable; it is a TID from the
  moment the record was created, and a TID is only an identifier.
- **Records**: each published post gets a `site.standard.document` record on the PDS. What is in
  it is described once, by `standard_site::Record`, from which both the record and its fingerprint
  are made. The document's AT-URI and that fingerprint are written back into the post's
  frontmatter under `[standard_site]`. Its `path` and the SSG's output route share one canonical derivation
  (`Location::route_path`), and `textContent` uses the shared `markdown_to_plaintext` — so neither
  can drift from the site. The fingerprint also covers the publication's AT-URI, so moving the
  publication repoints every document through a normal backfill instead of leaving stale `site`
  references behind. It is only kept in the frontmatter, so a change to how `Record::hash` makes it
  needs no post to be published again: check that the records on the PDS match the posts, and write
  the new fingerprints into the frontmatter in the same commit.
- **Build output**: the SSG emits `/.well-known/site.standard.publication` (the derived AT-URI)
  and, for any post with a `[standard_site]` URI, a `<link rel="site.standard.document" href="at://…">`
  tag in its `<head>`. Posts without a record emit no link, so unpublished content is never advertised.

### Auth model

Publishing uses a **localhost public OAuth client** (no private key, no hosted client metadata),
scoped to `repo:site.standard.publication repo:site.standard.document` and the `atproto` that every
client has to ask for — a compromised machine can touch nothing else on the account. The rotating session is cached locally in
`.standard-site-session.json` (gitignored); the repo carries no secrets, so you can pull and
publish from any machine, logging in via the browser when the cached session has expired
(public-client sessions last ~2 weeks).

### Publishing

Run `cargo run -p paxsite-cli`, which also creates and edits posts and notes:

- **Publish a draft** — flips the draft to published *and* upserts its standard.site record.
- **Publish one post to standard.site** — writes the record of a chosen post, even if it is up to date.
- **Backfill standard.site records** — publishes every non-draft blog/update post that has no
  record yet or whose content has changed since it was last published.
- **Update standard.site publication** — pushes the name/description/URL from `CONFIG` and shows the
  before/after.
- **Delete outdated standard.site publications** — deletes this site's publication records that sit
  at a rkey other than the current one, so changing `PUBLICATION_RKEY` can't leave a second
  publication describing the same site.

The first publish opens a browser for OAuth login and creates the publication record. Changing
`PUBLICATION_RKEY` requires a backfill (the fingerprint covers the publication AT-URI, so every
record repoints) followed by a rebuild, so the emitted well-known file matches. Run the cleanup
action afterwards to remove the record at the old rkey.

### Pre-push hook

A pre-push check runs `paxsite-cli check-standard-site`, which blocks a push if any non-draft
blog/update post is missing or has a stale record. It leaves out `paxsite check`, which would
compile the whole site builder on a push: a deploy builds the site before publishing it, and stops
at the same errors. Git won't auto-run committed hooks, so each clone enables it once.

**Git 2.54+** (config-based hooks — the definition lives in `.githooks/hooks.gitconfig`):

```sh
git config --local include.path ../.githooks/hooks.gitconfig
```

**Git < 2.54** (script + `core.hooksPath`, using `.githooks/pre-push`):

```sh
git config --local core.hooksPath .githooks
```

Setting `include.path` is harmless on older Git (the `[hook]` section is ignored) and activates
automatically on upgrade. When you move to 2.54+, unset `core.hooksPath` so the check doesn't run
twice: `git config --local --unset core.hooksPath`.

## CI Requirements

- **Clippy warnings are errors**: CI runs `cargo clippy --all-targets --all-features --all -- -D warnings`
- **All workspace tests must pass**: CI runs `cargo test --workspace`, and the Bluesky player's with `node assets/scripts/bluesky.test.cjs`
- **The site must build**: CI builds it without drafts, in release mode
- Some tests only run when asked to: `incremental_matches_clean` (see Build Graph), `grows_every_garden` (see Margin Gardens), most of `tests/build_cli.rs`, and the measurement in `src/serve/tests/latency.rs`
- Always run `cargo clippy` and `cargo fmt` before committing
