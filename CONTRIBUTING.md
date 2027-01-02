# Contributing

[docs/architecture.md](docs/architecture.md) describes how the site is built and what each crate does. Its table of [common changes](docs/architecture.md#common-changes) lists the files to edit for each kind of change. Keep it in step with the code: a commit that changes something it describes also changes the description.

## Setup

- Rust, from [rustup](https://rustup.rs/).
- The submodule `assets/source/eglantine/`, which draws the gardens in the page margins. Clone with `--recurse-submodules`, or run `git submodule update --init`. The site cannot be built without it.
- On Linux, `clang` and `lld`, which `.cargo/config.toml` selects as the linker.
- A C++ compiler, for HarfBuzz.
- The full Git history. The dates of notes come from it.

## Commands

| Command | Effect |
|---|---|
| `cargo serve` | Serves the site with drafts at `http://localhost:8192`, and shows the graph of queries at `/__graph`. It does not follow changes to the Rust code. |
| `cargo watch -w src -w crates -w Cargo.toml -x serve` | The same, with a rebuild and a restart after each change to the Rust code. Requires `cargo-watch`. |
| `cargo run --release -- build` | Builds the site into `public/`. `--out` selects another directory, and `--drafts` includes drafts. |
| `cargo run -p paxsite-cli` | Creates, edits and publishes posts and notes, and updates the music library. |
| `cargo run -p music-export` | Exports the music library and commits it. |

`build` deletes every file in the output directory that is not part of the site. It refuses a directory that it did not create, unless the directory is empty.

A server of the user is usually running from the same checkout. For edits to content, write the files and let the user view them in that server rather than running `build` or starting another server; check only the Markdown formatting, frontmatter and links.

## Checks

CI runs these commands. On a branch, it also builds the site without drafts:

```sh
cargo clippy --all-targets --all-features --all -- -D warnings
cargo test --workspace
node assets/scripts/bluesky.test.cjs
```

Run `cargo fmt` before each commit.

`tests/golden.rs` compares a build of the small site in `tests/fixture/` with `tests/golden/`. After an intended change to the output, run `PAXSITE_BLESS=1 cargo test --test golden` and review the difference. Add each new kind of page or component to the fixture.

Some tests are slow and run only on request:

| Test | When to run it |
|---|---|
| `cargo test --release -- --ignored incremental_matches_clean` | After a change to a query or to the engine. It finds results that are not updated after an edit. Such an error appears in `serve`, but not on the live site, which is always built from nothing. |
| `cargo test --release -- --ignored grows_every_garden` | After an update of Églantine |
| `cargo test --release --test build_cli -- --include-ignored` | After a change to `src/build/` |

## Code

- In a module, public items come first. Private items follow under a `// --- Private implementation details ---` comment, in the order in which the public items use them.
- A value with several parts is a struct with named fields, not a tuple.
- Each fact has one definition. Pass a value on from where it is produced instead of parsing or scanning for it later.
- Views use the `html!` macro of paxhtml. The `Builder` API is only for elements whose tag is not known in advance.
- In `html!`, a hyphenated attribute is written in camel case (`ariaLabel`). `#{...}` inserts each element of an iterator, and `{...}` in the place of an attribute inserts several attributes. An `Option<Element>` that is `None` inserts nothing, so use `.map(...)` instead of `if`.

### Queries

- A query reads files, the clock and settings only through its `Cx`. The engine does not notice other reads, and the result of the query then becomes stale.
- Request independent results together, with `cx.all` or `join!`. A loop that awaits each result in turn runs one query at a time.
- Return only what the readers need. A page that lists documents requests their summaries, because a query that reads a whole document runs again after every edit to it.
- The result must be the same for the same input. For example, do not return items in the order of a `HashMap`.
- Work that takes a tenth of a second or more is a `Make`. Shorter work that blocks goes in `cx.blocking`.
- Only the engine and `src/serve/` use threads, tasks, locks and channels. `clippy.toml` enforces this.

### Styles

- A new stylesheet in `assets/styles/` needs an import in `site.css`. The stylesheets of the sections are imported automatically.
- Lightning CSS removes a declaration that a later one in the same rule overrides, such as `100vh` before `100svh`. Put the newer value in an `@supports` block.
- Container queries cannot read custom properties. The widths in them are written out, and a test compares them with the tokens.
- A rule that sets a font cannot use a selector for a state, such as `:hover`. The build determines from these rules which characters each font needs.
- The weights and optical sizes that each font keeps are in `FACES` in `crates/fonts/src/lib.rs`. A new weight or size in the stylesheet needs a change there.

## Content

| Kind | Path | Title and date |
|---|---|---|
| Post or update | `content/blog/<slug>/index.md`, `content/updates/<slug>/index.md` | From the frontmatter |
| Note | `content/notes/<Folder>/<Title>.md`, or `index.md` for the page of a folder | From the file name and the Git history |

- Images and other files go beside the document, and the document refers to them with relative paths.
- Frontmatter is TOML between two lines of `+++`. It is optional for notes. An unknown field is an error.
- `<!-- more -->` separates the introduction of a document from the rest. A note without it is an error.
- `hero.jpg` beside a document is the image at the top of its page. `hero.txt` has the description of the image.
- Each tag needs a description in `content/tags.toml`. To rename a tag, add the old name under `[aliases]`. The old page then redirects to the new one, and documents can keep the old name.
- `content/redirects.toml` lists other URLs that redirect.
- The components for Markdown, such as `<CityPoster>`, are in `src/views/components/`. `mod.rs` lists them, and the fields of each struct are the attributes. A block component in a title, a description or a footnote is an error.
- Images in `static/88x31/` are local copies. Do not link to the images of other sites.

### Bluesky posts

`<BlueskyPost post="..." />` shows an archived post. `build` and `serve` fetch missing archives into `content/_bluesky/posts/<author>/<rkey>/`. Commit new archives with the documents that use them. Documents that use the same post URL share an archive. To fetch a post again, delete its archive directory. Author pictures are shared under `content/_bluesky/avatars/`.

The site publishes the images, posters and avatars used by embedded posts under `/_bluesky/`. It does not publish the archive JSON. Videos stream from Bluesky. Add `posteronly` to the tag to show the video poster without playback.

### Music library

`assets/baked/music.txt` is an export from Navidrome 0.64 or later. "Update music library" in `paxsite-cli` runs `cargo run -p music-export`, which replaces it, updates the album covers in `assets/baked/static/music-covers/`, and commits both. An export to another path, given as an argument, is not committed. The program reads the address of the server and the credentials from the configuration of Blackbird, `~/.config/blackbird/config.toml`.

### Gardens

`assets/source/gardens.toml` describes the gardens, and the stylesheets name them in the `--garden-*` properties: `tokens.css` for pages outside the sections, and `sections/<name>.css` for each section. To update Églantine, check out the newer version in the submodule, look at the gardens with `cargo serve`, and commit the submodule. A new version can change or rename a plant.

## Publishing to standard.site

Each published post and update has a [standard.site](https://standard.site/) record on a PDS. `paxsite-cli` writes the records, and stores the AT-URI and a hash of the record in the frontmatter of the post.

- "Publish a draft" publishes the post and writes its record. "Backfill standard.site records" writes every record that is missing or out of date.
- The first use opens a browser to log in with OAuth. The session is in `.standard-site-session.json`, which Git ignores, and lasts for about two weeks. The permission is limited to the two types of standard.site records.
- After a change to `CONFIG`, use "Update standard.site publication".
- `PUBLICATION_RKEY` is the key of the publication record, and must be a TID. After a change to it, run the backfill, deploy the site, and then use "Delete outdated standard.site publications".
- A change to the computation of the hash does not require new records. Check that the records on the PDS match the posts, and write the new hashes to the frontmatter in the same commit.

A Git hook runs `paxsite-cli check-standard-site` before each push, and stops the push if a record is missing or out of date. Each clone has to enable it. With Git 2.54 or later:

```sh
git config --local include.path ../.githooks/hooks.gitconfig
```

With an older Git:

```sh
git config --local core.hooksPath .githooks
```

## Deployment

A push to `main` builds and deploys the site. A build with errors stops the deployment. If the Rust code is the same as in an earlier run of the last 90 days, the build uses the program and the fonts, images and gardens of that run (`.github/actions/build-site/`).
