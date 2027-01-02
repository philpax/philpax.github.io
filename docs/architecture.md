# Architecture

`paxsite` builds philpax.me from the files in this repository. It runs the site as a graph of queries. A query is a function that computes one result from files and from the results of other queries. After an edit, the engine runs only the queries that the edit affects. `paxsite build` writes the site to a directory. `paxsite serve` serves the site to a browser and updates it while the files change.

## Principles

- Each fact has one definition, and everything that follows from the fact is derived from that definition. A section, a component, a kind of section and a query are each defined in one place. Every list, menu, URL, style and check that involves one of them is computed from its definition.
- The code that produces a value passes the value on. No code parses, scans or compares a result to recover information that was available when the result was made.
- A change to one thing requires an edit to one file, or to one file and one line that names it. [Common changes](#common-changes) lists the edits for each change.
- The same input gives the same output. A build depends only on the checked-out commit. It does not depend on the clock, on the cache, or on the program that built the site before.

## Crates

The root crate is in `src/`. It presents the content and runs the commands. All other crates are in `crates/`.

| Crate | Contents | Depends on |
|---|---|---|
| `engine`, `engine-macros` | Running queries, reading files, and storing the results of slow work on disk. These crates contain nothing specific to the site. | |
| `content` | The sections, the documents and their text, tags, links, summaries, and the configuration of the site | `engine`, `music` |
| `atproto` | Bluesky posts and their archives, standard.site records, and the client that writes the records | `engine`, `content` |
| `fonts` | Finding the characters that each font needs, and cutting the fonts | `engine` |
| `images` | Share images, previews of large images, and icons | `engine`, `fonts` |
| `syntax` | Syntax highlighting | `engine` |
| `bundle` | Stylesheets and scripts | `engine` |
| `music`, `music-export` | The format of the music library, and its export from a private server | |
| `cli` | `paxsite-cli`, which creates, edits and publishes posts, and runs `music-export` | `content`, `atproto` |
| `testing` | Temporary directories and other test helpers | |

A share image is the image that other sites show for a link to a page (`og:image`).

`src/` contains the following:

- `main.rs`, the command line
- `build/`, the build, which writes the site to a directory
- `serve/`, the development server
- `site/`, the set of published files, and their URLs and output paths
- `views/`, the appearance of pages
- `gardens/`, the drawings in the page margins
- `util.rs`, small helper functions

## The graph

### Queries

A query is an async function with the `#[query]` attribute and a doc comment.

```rust
/// The posts of a section, newest first.
#[query]
async fn posts(cx: &Cx, section: SectionId) -> Vec<DocumentFile> {
    let files = cx.get(dated_folders(section)).await;
    ...
}
```

The macro generates a type that holds the arguments, and a function that constructs it. `posts(section)` is therefore a value. `cx.get(posts(section)).await` returns the result of the query. `cx.all(...)` requests the results of several queries, which run in parallel.

A node is one query with one set of arguments, such as `posts` for the blog. The engine stores the result of each node and the reads that the node made.

The macro takes the name, the arguments and the description of a query from the function and its doc comment. The group of a query is the module that contains it. A query does not declare what it reads. The engine records each read when it occurs.

If a query runs again and its result is equal to the previous one, the engine does not run the queries that read it.

A cycle is an error. The engine detects a cycle when a query starts to wait for another query that already waits for it, directly or through others. The error names each query in the cycle.

### Files

Queries read files through the queries in `paxsite_engine::files`. These return the text of a file, its hash, its modification time, or the entries of a directory. A query that needs another part of a file, such as the size of an image from its header, opens the file with `cx.open(...)`. The engine records the path of each read, including paths where no file exists. When a path changes, the engine runs the queries that read that path.

The engine does not scan the repository in advance. It stores the hash of each file between runs, because the site has hundreds of megabytes of media. It stores the hash with the size, the timestamps and the inode number of the file, and uses it only while those are unchanged.

A symbolic link in a directory of sources is an error.

### Makes

A make is work that takes a tenth of a second or more and produces a file, such as a font or a share image. It is a value of a type that implements `Make`. The value contains everything that the work depends on, including the hash of each file that the work reads. A query requests the file with `cx.make(...)`. The engine stores the file in `.cache/` and does not repeat the work for an equal value.

The cache has one directory for each build of `paxsite`, named by a hash of the running executable. A change to any Rust code therefore repeats all makes, which takes about five seconds. The engine keeps the directories of the three most recently used executables. The workflows keep the compiled program and its directory of the cache for later runs. A push that changes only the content is therefore built without compiling, and makes only what is new. If a make fails, the query that requested it runs again after the next change.

A published file with a hash in its name, such as a font, takes the hash from its own contents.

### Reports

A query calls `cx.report(...)` when it finds an error. The query then continues, or returns a result that represents the failure. The engine stores the report with the node. `engine.reports(query)` returns the reports of a query and of all queries that it depends on, without duplicates. `build` and `serve` obtain every error of the site through this call. No query exists to collect errors.

Each report has a type. An error is one type. A missing Bluesky post is another type, which `build` and `serve` use to find the posts to fetch.

### Subscriptions

`engine.subscribe(query)` returns each new result of a query. It returns nothing for an edit that leaves the result equal. The server holds one subscription for each open page.

### Events

The engine emits an event for each query that runs. The event contains the duration and whether the result changed. The engine can also list all nodes and their reads. The [graph page](#graph-page) uses both.

## Content

### Sections

A section is a top-level part of the site, such as the blog. `crates/content/src/sections.rs` contains a table with one row for each section.

```rust
Section {
    name: "blog",
    title: "Writing",
    lede: Some("slightly more thought-out pieces"),
    noun: Some("Post"),
    kind: Kind::Posts,
    description: None,
    feed: Some("The blog of Philpax, ..."),
    in_nav: true,
    on_front_page: Some(FrontPage { title: "Recent writing", count: 3, style: ListStyle::Summaries }),
}
```

The lede is the line under the title. The noun is the name of one document in the section. The description is what search engines show for the page of the section, and defaults to the description of the site.

The name of a section is also the name of its directory in `content/` and of its stylesheet. It is the first part of the section's URLs, and the value of `data-section` in the HTML. The routes, the navigation, the front page, the feeds, the share images and the menus of `paxsite-cli` are computed from the table. Other code names a section only where it links to that section in particular, such as the link to the credits in the footer.

The table is part of `CONFIG`. `CONFIG` is a `LazyLock` that also contains the name, the author, the description, the language and the base URL of the site.

### Kinds

The kind of a section determines how its documents are found and how its pages look. The kinds are `Posts`, `Notes`, `Tags` and `Page`.

| Kind | Documents | Pages |
|---|---|---|
| `Posts` | One folder for each post, ordered by date with the newest first | A list by year, and a page for each post |
| `Notes` | A tree of files. The file name gives the title, unless the frontmatter has one. | A page for each note, with the tree beside it |
| `Tags` | None. Other documents name the tags, and `content/tags.toml` describes them. | A list of tags, and a page for each tag with its documents |
| `Page` | One file | One page |

Each kind has one file in `crates/content/src/kinds/`. This file finds and orders the documents, and defines the frontmatter fields that are specific to the kind. Each kind has another file in `src/views/`, which defines its pages. One `match` in each of the two crates connects the kind to its file.

All documents accept the fields `title`, `short`, `datetime`, `draft`, `authored_by`, `taxonomies` and `standard_site`. A field that is not in this list and is not defined by the kind is an error.

### The content tree

The text of a document is a tree of nodes, separate from the nodes of the query graph. The node types include paragraphs, headings, links, images, code, footnotes and components. `tree.rs` defines the tree. `markdown.rs` converts Markdown to the tree with comrak. The tree is separate from comrak's own tree because query results must be owned, comparable and shareable between threads, and comrak's tree is not. Other formats can be converted to the same tree.

A component is a node with a name, attributes and children. The `content` crate accepts any component name. The root crate defines the components that exist. The date of a note that shows the music library depends on the export of the library, so `MusicLibrary` is the one component that `content` knows by name.

### Redirects

Redirects have three sources.

- A note that contains only `#REDIRECT=` and a path redirects to the note at that path.
- `content/redirects.toml` lists URLs that redirect and have no document, such as `/about/`.
- If the title of a document gives a different URL from its file name, that URL redirects to the document. This redirect is omitted if another file is published at the URL.

### Bluesky posts and standard.site

Documents that embed the same Bluesky URL share an archive in `content/_bluesky/posts/`. The archive path contains the author from the URL and the record key, which is only unique within an account. If a component finds no archive, it reports the URL and the referring document. `build` and `serve` fetch each missing URL once per attempt and report failures to every referring document. The engine then reads the new files like any other input. An existing archive is never replaced. The requests to Bluesky and the types of its answers come from `jacquard`, a library for the AT Protocol.

The output map includes each image, video poster and avatar referenced by the active document catalogue once, under `/_bluesky/`. It does not publish archive JSON. Page URLs for these files are root-relative; feed URLs are absolute.

The `atproto` crate defines the standard.site record of a post. A hash in the frontmatter of the post shows whether the published record is out of date. The record and the hash are computed from the same value. With the feature `publish`, the crate also contains the client that logs in to the account and writes the records. Only `paxsite-cli` enables this feature, so the site is built without the OAuth client.

## Presentation

### Published files

`src/site/` contains one map of all published files. The key is the output path. The value is the source of the file: a page, a feed, the sitemap, the stylesheet, the script, a copy of a file, or a make. `build` writes the files in the map and deletes all other files in the output directory. `serve` responds to requests from the same map.

A `Route` identifies a page. The URL, the output path, the URL of the share image and the section of the page are computed from the route. URLs, output paths and source paths have separate types. Each conversion between two of these types is one function.

Two different files with the same output path are an error. The error names both sources. Two identical files with the same output path are allowed.

The sitemap is computed from the same map. It lists every page, including the pages in `static/`, but no drafts, no redirects and not the page for unknown paths. `robots.txt` allows every crawler to visit every file, and names the sitemap.

### Pages

The query for a page requests all data that the page shows, and then calls the view of the page. A view is a synchronous function that performs no reads. Views are synchronous because paxhtml allocates elements in an arena, and an async query cannot hold the arena while it waits. The type of the data that a view takes is defined in the same file as the view.

Views accept text only as a prepared tree. `prepare` converts a content tree to a prepared tree. In a prepared tree, each link has its URL, each image has its preview, each piece of code has its highlighting, and each component has the data that it loaded. A view cannot show an unprepared tree, because the types do not allow it. `prepare` reports each mistake in a component, a footnote or the HTML. The query `checked_links` reports each link that leads to no page or to no heading, for all documents.

The query for a page also returns the files that a browser loads for the page. It takes them from the elements of the page before it writes the HTML. The version of a page is a hash of its HTML and of those files.

### Components

A component for use in Markdown is one file in `src/views/components/` and one entry in the list in `src/views/components/mod.rs`. The component is a struct with two functions.

- The fields of the struct are the attributes of the tag. Deserialising the struct produces the error for a missing, unknown or invalid attribute.
- `load` is async and can run queries. If it fails, the error is one of the document.
- `render` is synchronous. It draws the component with `html!` from the data that `load` returned.

A component for use in views is a paxhtml component: a function and its props. Some components are used both in Markdown and in views. The file of such a component also defines a function and props with the same name, and `render` calls the function. The function and the props are added when a view first needs the component. The query for the page loads the data for the props.

```rust
html! { in bump;
    <CityPoster picture={page.picture.clone()}>"Lisbon, "<em>"at last"</em></CityPoster>
}
```

### Styles, scripts and fonts

`assets/styles/sections/` contains one stylesheet for each section. It defines the hue and the chroma of the section's colour, its icon, and its margin gardens. `:scope` in the stylesheet stands for the pages of the section (`data-section`) and for links that lead to the section (`data-to`). `sections.css` computes the other colours of every section from the hue and the chroma. Share images use the same colours. A page outside the sections, such as the front page, has the colours of the first section. A section without a stylesheet is an error. A stylesheet without a section is also an error.

The `fonts` crate reads from the bundled stylesheet which elements use each font. A rule that sets a font can therefore only have a selector that does not depend on the state of an element, such as `:hover`. `build` cuts each font to the characters that the pages show in that font. `serve` uses fonts with all characters, and with the same weights and optical sizes. The stylesheet of `serve` therefore does not depend on the pages. A character that `build` omits by mistake is not noticeable in `serve`.

### Gardens

The gardens in the page margins are presentation, so their code is in the root crate. `assets/source/gardens.toml` describes them. A make draws each garden with Églantine, which is a Git submodule.

## Commands

### `paxsite build`

`build` writes the site to `public/`, or to the directory that `--out` specifies. It writes only files that differ from the existing ones. If the site has an error, `build` prints all errors and writes nothing.

### `paxsite serve`

`serve` serves the current state of the site, including drafts. The watcher sends the paths that changed to the engine. It sends the path of a file after the program that wrote the file has closed it. The server reloads an open page when the version of the page changes. If a page cannot be rendered, the server sends the last version without errors, and shows the errors over it.

After each change, `serve` prints one line with the changed file, the number of nodes that ran, the duration, and the number of pages that were reloaded. With `-v`, it also prints each node that ran, its duration, and whether its result changed.

### Graph page

`serve` shows the whole graph at `/__graph`. The page is available only in `serve`. `build` does not write it.

- Each group of queries is a card. The card lists the queries of the group and shows one dot for each node. The colour of the group name identifies the crate. A card is placed to the right of the cards that it reads, in the least filled of the columns that allow this.
- The page highlights the nodes that ran after the last change, until the next change. One colour marks nodes with a changed result. Another colour marks nodes with an equal result, where the change stopped. Lines connect the highlighted queries. A line is omitted if other lines already imply it. The page updates without a reload.
- A click on a node highlights the nodes that it depends on and the nodes that depend on it, in two colours. A click on the background shows the last change again.
- The search field finds a page, a file or a query. Pointing at a dot shows the name of the node.
- The mouse wheel zooms at the pointer. Dragging moves the graph. A double click shows the whole graph.

The engine supplies the nodes, their names and their reads. A new query or crate therefore appears without an edit to the page. The page is one HTML file in `src/serve/`. It uses the stylesheet of the site for its colours and fonts, and does not use a JavaScript library.

## Tests

- `tests/fixture/` contains a small site. `tests/golden/` contains the expected output of a build of that site. `PAXSITE_BLESS=1 cargo test` replaces the expected output with the current output.
- The test `incremental_matches_clean` makes random changes to the fixture and compares each result with the result of a new graph. It is slow and does not run by default. The command is `cargo test --release -- --ignored incremental_matches_clean`.
- `src/site/tests/` checks which nodes run after an edit and which nodes do not.
- `src/serve/tests/` checks the responses of the server and the conditions for a reload.

## Common changes

| Change | Edits |
|---|---|
| Add a section of an existing kind | A row in `sections.rs`, a file in `assets/styles/sections/`, and a directory in `content/` |
| Add a kind | A file in `crates/content/src/kinds/`, a file in `src/views/`, and a variant of `Kind`. The compiler then reports the `match` in each crate that needs an arm. |
| Add a component for Markdown | A file in `src/views/components/`, and an entry in the list |
| Add a query | The function |
| Add a font | A row in the table of fonts |
| Add a make | A type that implements `Make` |
| Add a redirect | A line in `content/redirects.toml` |
