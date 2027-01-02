+++
title = "projects too cheap to meter"
short = "A year of projects in XR, games, AI, Linux, and personal software."
datetime = 2026-05-19T00:00:00Z
draft = true

[taxonomies]
tags=["ai", "ananke", "balatro", "beatsubsonic", "blackbird", "cardinal", "discodiffusionstudio", "genresinspace", "hardware", "jc2mp", "jc3vr", "lunette", "makima", "nixos", "paxboard", "paxcord", "paxhtml", "pyxis", "rucomfyui", "tsurezure", "unjustcause2", "veldera", "vouchgraph", "website", "zuihitsu"]
+++

Writing [the big claude down](../the-big-claude-down/index.md) took four months to cover a two-month period. To avoid that, I will be rather terse in this update, in which I cover the work I've done from January through December 2026. Perhaps I can be less laconic in future updates.

<!-- more -->

# Web and publishing

## vouchgraph

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mhqnvpzbts2z" />

[vouchgraph](../../notes/Projects/Websites/vouchgraph.md) (last updated April 15, 2026) is an interactive graph of the relationships recorded by atvouch.

- [atvouch](https://atvouch.dev) is an experiment by [luna](https://l4.pm) to create a basic web of trust on atproto for developers
- I helped with some of the initial design, but thought it would be interesting to put together a graph visualisation of the resulting web
- used cosmograph v1 for this, as it was the only library that I could find that would handle the task reasonably well; the other alternatives were deficient, especially in layouting - cosmograph v2 doesn't work on all browsers
- I also wired up live updates as atproto makes that easy; unfortunately, cosmograph v1 - and indeed, all (?) web graph visualisation libraries - do not handle online node additions and removal
- resorted to a bodge where the graph is rebuilt at the user's request when changes occur

- Selecting an account shows its Bluesky profile and incoming and outgoing vouches; nodes, edges and labels gained connectivity-based colouring.
- Added search, handle anchoring, mobile support, graph fitting, hover previews and highlighting.
- Added Bluesky OAuth and flows for finding accounts and vouching or unvouching.
- A user’s own vouch actions trigger a rebuild; the view can fit and follow the affected accounts. Other incoming changes still accumulate for a rerender.
- Added avatars, profile caching, navigation history and selected handles in page titles.

## maptoposter

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mf6jvgmdh22k" />

[maptoposter](https://github.com/philpax/maptoposter) (last updated May 13, 2026) is a fork of a map-printing tool used to make postcards of visited cities.

- The postcard note describes the project and its use: [every city that I’ve visited as a postcard](../../notes/Personal/Every_city_that_I've_visited_as_a_postcard/index.md).
- The fork builds on Olaren’s transit-oriented fork, which already included rail, bicycle paths and transit themes.
- Added custom font selection, including font files, and configurable print sizes and DPI.
- Fixed ocean fetching and rendering; added configurable output filenames and opening the result in the default viewer.
- Added a Nix shell and moved Python dependencies to uv.

## paxhtml

[paxhtml](../../notes/Projects/Personal_software/paxhtml.md) (last updated May 19, 2026) is a Rust library for generating HTML with a declarative, JSX-like macro.

- Added typed attribute values for strings, integers, floats and booleans across parsing, macros and rendering.
- Fixed macro-generated code to use bumpalo through paxhtml.
- Changed slugification to collapse consecutive spaces and dashes; accented characters are removed rather than transliterated.
- Added separate opening-tag parsing so a parsed tag can be combined with separately supplied children.

## genresin.space

[genresin.space](../../notes/Projects/Websites/genresin.space.md) (last updated December 5, 2026) is an interactive graph of music genres and their relationships on English Wikipedia.

<!-- image -->

- Replaced Cosmograph v1 with a custom graph renderer using precalculated positions; the initial change recorded remaining interaction and layout bugs.
- Added camera inertia and zoom, curved edges, degree-weighted colours and mobile pinch-zoom fixes.
- Added pathfinding URL state, label actions, cursor-proximity highlighting and selected-node highlighting.
- Replaced quadratic Dijkstra pathfinding with BFS, switched to on-demand rendering and replaced React graph components with an imperative GraphView.
- Disabled and then removed light mode. A glassmorphic redesign was followed by a star-atlas design; the static celestial backdrop was later removed.
- Added redirect-derived aliases and redirect-aware inbound-link counts. Search became a two-slot route planner with alias-aware results, a path timeline and disconnected-path indication.
- Added no-JavaScript and WebGL-initialisation fallbacks; search and the sidebar remain usable if WebGL initialization fails.
- Switched the default graph layout to a LinLog/ForceAtlas2 energy model for more distinct clusters.
- Refreshed Wikipedia data monthly and corrected templates and individual edges; made label selection deterministic for a viewport and selected node.

- [Fixed route retargeting](https://github.com/genresinspace/genresinspace.github.io/commit/1c6692a6b982d021532ab19a9691477ada50e811): on a route from A to B, selecting B and then choosing “to C” changes the route to A–C. A selected middle node still anchors the route. The last Wikipedia snapshot of the year was the December 1 dump, following the November 1 refresh.

## paxsite

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3n5mepdlduk2t" />

[paxsite](../../notes/Projects/Personal_software/paxsite.md) (last updated December 28, 2026) is the Rust static site generator that builds this website.

- Added standard.site publication and document records, OAuth publishing, backfill and a pre-push stale-record check; the website remains the content source.
- Added link and anchor validation as a content-phase pass, with a check mode that did not write a site build. The standalone command was later removed; the validation remains.
- Iterated on the design: a June lava-lamp and frosted-panel design was replaced by a September redesign.
- Built a collapsible notes tree usable without JavaScript, with scripted filtering; restored a follow-system theme setting.
- Moved the music exporter from [blackbird](#blackbird) into the website and added export timestamps and recent per-album scrobble counts. Added album covers linking to the music library on the front page.
- Extended generated previews to non-document pages and used document hero images as preview backgrounds.
- Added note tags, grouped summaries, automatic folder indexes, tag aliases and redirects, author credits and project-status metadata.
- Updated Arborium and added regex fences; added local caching for Bluesky images and video posters while video streams on demand.
- Added standalone pages as a document type.
- Added margin gardens on wide windows: a plant either side of the page, drawn by [Églantine](https://github.com/cadaeix/eglantine-marginalia) and inked in the section's colour. Each section has its own plants, with wider ones where a page leaves a column empty. The build generates and caches the drawings by running Églantine's TypeScript in QuickJS, so it needs no Node.

- The [December incremental engine](https://github.com/philpax/philpax.github.io/commit/a0e571e74d38a84caec784bf436a14d7feb7e5b7) records dependencies as async queries run. Unchanged results stop downstream recomputation. Pages, feeds, styles and generated assets share the graph.
- `cargo serve` reloads the browser only when the served HTML or resources change. If an edit fails, it keeps the last good page and overlays diagnostics. The development-only `/__graph` shows which queries ran, which changed, and what they depended on. Rust changes still require a restart. The demo shows the feedback loop; it is not a general rebuild benchmark.
- Content-only deploys still build and validate the site. On a cache hit they skip recompiling the executable and reuse its cached fonts, images and gardens. Added a sitemap, `robots.txt` and search descriptions.
- The Bluesky archive now captures all images in galleries, including quoted media, and renders larger galleries as linked tiles. Existing archives do not refresh automatically. Posters remain local and videos stream on demand.
- The music export moved from JSON to tab-separated `assets/baked/music.txt`. The CLI’s “Update music library” runs the standalone exporter. A default export commits the library and covers; an export to a custom path does not commit.

# Personal software

## paxboard

[paxboard](../../notes/Projects/Personal_software/paxboard.md) (last updated April 21, 2026) is a personal dashboard for services and machine status.

- Added a canvas background with twinkling stars and occasional shooting stars.
- Replaced large-model-proxy status with [ananke](#ananke) integration, showing service tiles and device resource usage.

## paxcord

[paxcord](../../notes/Projects/Personal_software/paxcord.md) (last updated July 20, 2026) is a personal Discord bot written in Rust and scripted in Lua.

- Added autocomplete, translation, attachments, paintover, image description and OCR.
- Integrated [ananke](#ananke) model metadata and added startup retries when model discovery races service startup.
- Replaced naive Discord message splitting with Markdown-aware chunking that preserves formatting and handles long lists and quotes.
- Added streamed ComfyUI sampler progress and live previews to paint commands, with throttled updates and the final image replacing the preview.
- Added a clear error when a model recovered from an old message footer no longer exists.

## tsurezure

[tsurezure](../../notes/Projects/Personal_software/tsurezure.md) (last updated October 18, 2026) is an event-sourced personal knowledge base that combines a wiki, diary and lifelog.

- Started with a design record and built an Obsidian importer, event log and fold; imports are events supporting correction and supersession.
- Added the tszr CLI to inspect SQLite logs and materialised state. It stops at the readable prefix when it encounters an event from a newer build.
- Built a loopback-only daemon with a read API and viewer; the log is captured at startup and later appends require a restart.
- Built a SvelteKit viewer that can run standalone against a selected log through WebAssembly, with pages, notes, tasks, period views, queries and record-time history.
- Added persistent projection and snapshot startup, handling for unreadable future events and convergence tests across device arrival schedules.
- Peer-to-peer sync and editing are design ambitions; verify their implementation before describing them as shipped.

- The model distinguishes mutable page blocks from timestamped notes, and recorded time from the user-controlled time an event occurred.
- The Rust workspace separates domain and event handling, log persistence, relational projection, read DTOs, the application and browser WebAssembly.
- The projector derives rebuildable SQLite state from the CBOR event log; native and browser-memory variants share a schema and typed read boundary.
- Snapshots are retained at a documented 10,000-row cadence; late arrivals and erasures can require replay or invalidation.
- The viewer is read-only, whether served by the daemon or running standalone in the browser. A separate CLI policy command is an append path, not browser editing.
- Import reruns and corrections are represented as events; the import design distinguishes recoverable history from details that cannot be inferred precisely from snapshots.
- The design also discusses iroh sync, pairing, encryption, blob replication, rich-text CRDT editing and mobile integration; these were not established as shipped.

## blackbird

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mdje2osw3224" />

[blackbird](../../notes/Projects/Personal_software/blackbird.md) (last updated December 27, 2026) is a terminal music player for Subsonic-compatible servers such as Navidrome.

- A Ratatui terminal UI was added alongside the egui client in January. The egui client was removed in August, leaving the terminal UI as the main client.
- The terminal UI initially rendered cover art using half blocks. It later gained Kitty, iTerm2 and Sixel graphics protocol support, retaining half blocks as a fallback. The image cache was reworked to address blanking and image downgrades while scrolling or changing tracks.
- Playback gained a precomputed queue and queue display. Shuffle switched to Fisher-Yates, with new seeds on wraparound, entering shuffle and deliberate track selection. An optional queue sidebar followed.
- ReplayGain normalization was added, with a live toggle and preamp control. A custom playback source replaced `rodio::Player` to address fragile queue reconciliation and rapid skipping.
- The last track can be restored paused on startup, and tracks can be navigated by group.
- Library browsing gained configurable album spacing and a most-played sort based on average track play count. Search became insensitive to punctuation and diacritics, gained Unicode lookalike folding, and gained the ability to reveal a result in the library.
- Inline lyrics were added, followed by a resizable lyrics sidebar with auto-follow and click-to-seek. The sidebar became configurable and gained similar-song support. It uses the sonic-similarity endpoint when the server advertises that extension, falling back to track-based `getSimilarSongs` otherwise.
- The terminal UI gained config auto-reload, a settings UI, mouse navigation, scrollbar dragging and inertial library scrolling.
- Startup now displays a cached library while refreshing from the server. The cached library can be browsed when the server is unreachable, but playback still requires the server. This work also improved loading and sorting and switched alphabetical ordering to ICU collation. The commit reports approximately 260 ms cached loading and 2 ms sort changes for an 18,500-track library in a dev build.
- Other additions include a configurable terminal background, play count in the now-playing bar and the current track in the terminal title.
- The standalone library JSON export moved from blackbird to [paxsite](#paxsite).

- November removed the tray icon without removing media-key support. The [December workspace refactor](https://github.com/philpax/blackbird/pull/76) gave the queue and playback session separate rules and made the terminal views share layout, inputs and focus handling.
- FLAC, MP3 and WAV can start before download completion; Ogg, MP4 and transcoded streams still wait for the full file, as do seeks. Cached startup can skip a full library refresh when the server’s scan has not changed. Play counts refresh while the player is open without rebuilding the active queue. Metadata requests gained gzip support, and the heart got a larger click target.
- On December 27 the [in-project media controls crate](https://github.com/philpax/blackbird/pull/78) replaced `souvlaki`, using MPRIS on Linux and SMTC on Windows. The client now publishes individual and album artist, cover art, play count and star state, and replaces the whole metadata record so stale track details do not linger. Linux exposes extra cover colours and album-star metadata, and the build no longer needs the system D-Bus library.

# Games and tooling

## veldera

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mofzbyffck2c" posteronly />

[veldera](../../notes/Projects/Games_and_modding/veldera.md) (last updated June 20, 2026) is an experimental Bevy game engine that uses Google Earth’s 3D terrain as its world.

- Ported Rocktree fetching and decoding to Rust and streamed Google Earth data into Bevy, with LOD, culling, a floating origin, geocoding and a web build.
- Added first-person exploration, terrain-aware teleportation, projectiles and an experimental hovercraft, with headless simulation and telemetry-based tuning.
- Expanded the sky into an Earth-aware weather system with atmospheric lighting, volumetric clouds, terrain shadows and climate simulation.
- Improved physics streaming and experimented with a physical first-person body, locomotion, charged launches and ragdolls; split the code into engine, extras and game crates.
- Replaced the hovercraft with raycast cars and investigated terrain collision using LOD changes, off-thread builds, OpenStreetMap road ribbons and alternative terrain extraction.
- Paused the project because inconsistent photogrammetry colliders remained unsuitable for reliable driving.

## beat-subsonic

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mrfohef65c25" />

[beat-subsonic](../../notes/Projects/Games_and_modding/beat-subsonic.md) (last updated September 6, 2026) is a browser tool that matches tracks in an OpenSubsonic library to Beat Saber maps.

- Built a browser-side BeatSaver catalogue with a compressed-dump decoder, SQLite WASM import in a worker and a searchable table with OneClick links.
- Connected OpenSubsonic authentication and library fetching, cached tracks locally and grouped duplicate tracks with their matching maps.
- Developed music-specific fuzzy matching for artists, titles, swapped fields, collaborators and remixes; added indexing, caching and worker sharding.
- Added OPFS persistence, background dump refresh, routed tabs, pagination and rating filters.
- Added installed-map detection from a user-selected BSManager CustomLevels folder and session-only Sent markers. Sent means handed to the protocol handler, not confirmed installed.
- Browser CORS, mixed-content and secure-context rules constrain use.

## pyxis

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mptynvey2s2i" />

[pyxis](../../notes/Projects/Games_and_modding/pyxis.md) (last updated September 28, 2026) is a language for describing an existing program’s in-memory types and generating Rust and C++ bindings or structured JSON.

- Expanded parser error tests to cover malformed declarations and separators, and fixed parsing of module-level functions without preceding attributes.
- Added a C++ backend generating types, vtables, calling-convention shims, address bindings, generics and extern bindings. It generates CMake files and dependency ordering, with tests that compile generated C++.
  - Described base types use composition rather than C++ inheritance to preserve layout, at the cost of automatic pointer upcasts.
  - Non-template member definitions moved into `.cpp` files; the backend was made an optional feature.
- Added generic impl blocks, method type parameters and multiple impl blocks.
- Added Rust-style `#[cfg(...)]` for items, impls and functions, as well as backend-specific imports and ABI-mapped `c_char`.
- JSON output gained structured backend splice slots and schema versioning, retaining cfg-gated items and predicates rather than filtering them out.
- Rust generation gained optional public address constants, folder-to-module mapping, generated module-tree wiring, mounting options and an opt-out from glob re-exports.
- Added Rust path bindings for extern types and removed the generated Rust code's bitflags dependency.
- Redesigned the documentation viewer, adding Markdown documentation, source-field views, navigation, version grouping and structured attributes.
- Added source locations and documentation comments to compiler and JSON output. Rustdoc-style links became available in JSON, generated Rust and the viewer.
- Rebuilt semantic analysis around a shared Salsa-backed query pipeline for batch compilation and the language server.
  - Resolution was restructured around per-item queries; an initially recursive approach was changed to avoid Salsa cycles.
  - A separate name index replaced a monolithic declaration dependency that caused edits to re-resolve every item. Per-file source maps and a copy-on-write registry supported incremental analysis.
  - Tests check actual query recomputation, including a case where editing one file only reruns resolution for the affected item. Generated items, generics and error propagation also needed to work through the new pipeline.
- Added `pyxis-lsp`, with workspace discovery, `pyxis.toml` support and multi-project workspaces.
  - Added diagnostics, structure-aware hover and go-to-definition, including size and alignment information.
  - Added references, highlights and rename for symbols, fields, methods and documentation links.
  - Added auto-import actions and completion, semantic tokens, folding, implementation navigation and type hierarchy through `#[base]` fields.
- Added tree-sitter highlighting and a Zed development extension with LSP support and language injection for backend splices. An initial VS Code extension was removed because it was untested.
- Moved the tree-sitter grammar to a separate repository. Zed compatibility required an ABI-14 parser; tooling was added to sync the grammar and pin the Zed extension to a commit.
- Added `#[pinned]` for non-relocatable types: Rust output uses `PhantomPinned` and suppresses Copy/Clone; C++ deletes copy and move operations.
- Added nested item declarations, named constants, nested extern values and explicit `pub use` re-exports.
- Added diagnostics for by-value dependency cycles, zero-sized concrete fields and non-ascending vftable indices.
- Replaced `backend { ... }` wrappers with standalone cfg-gated splice statements, requiring changes across the parser, IR, backends, formatter, LSP and viewer.
- Added a language reference and backend documentation, plus `pyxis check` for validation without code generation.
- Expanded constants with C-string literals, aliases, and struct and array initializers; struct initializers check field coverage and type compatibility.
- Moved resolved documentation-link destinations into semantic analysis for JSON, Rust, C++/Doxygen and LSP consumers; added `Self::` and module-qualified links.
- Added standalone and inline unions. Inline unions desugar to generated sibling items; Rust emits real unions with `ManuallyDrop` members and C++ emits native unions.
- Added function-pointer types with optional argument names and per-pointer calling conventions. C++ declarator handling was also revised for pointer and array const placement.
- Fixed relative multi-segment type-path resolution and reordered nested C++ declarations so parent fields can refer to them.
- Replaced the license text with MIT and added viewer unit tests to CI.
- Introduced disk and in-memory output writers, allowing generation and module-mounting tests to inspect output without staging files on disk.
- Fixed C++ member names that collide with their enclosing type by escaping them with a trailing underscore where needed.

## balatro-rs

[balatro-rs](../../notes/Projects/Games_and_modding/balatro-rs.md) (last updated October 5, 2026) is a headless Rust port of Balatro designed for reinforcement learning.

<!-- image -->

- Built a strongly typed, headless Rust port for reinforcement learning, including poker evaluation, scoring, a LuaJIT-compatible RNG and a Lua oracle.
- Expanded randomized parity testing and built an action-observation protocol, terminal client and rule-based agent. One test configuration reported 3,000 of 3,000 seeds passing.
- Investigated parity failures involving event ordering, RNG consumption and card sorting; one case required modelling UI Node allocations because their IDs affected ordering even in the headless port.
- Ran a 100,000-seed oracle sweep, finding real divergences and a JSON floating-point precision false positive. The closeout reported no known open parity gaps, not proof of complete parity.
- Built a playable WASM interface and a wall of autonomous games, moving the showcase to a standalone native-and-WASM macroquad application.
- Improved agent determinism and showcase performance with compact observations, worker scheduling and a new WebGL renderer.
- The project note says the implementation is intended to remain unreleased; the showcase is distinct from releasing the game code.

## Unjust Cause 2

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3n22qewjbdk2n" />

[Unjust Cause 2](../../notes/Projects/Games_and_modding/Unjust_Cause_2.md) (last updated December 31, 2026) is a project to reconstruct Just Cause 2’s C++ source by matching the compiled bytes of the original game.

- Reconstructs Just Cause 2's C++ source one function at a time: a record counts only once it compiles with Visual C++ 2005 to the original bytes, and then rebuilds with every other record into a byte-identical hybrid executable. The hybrid still takes unrecovered regions from the original executable.
- Built `decomp`, a target-independent harness that turns a Ghidra analysis into a task queue and gives each function an evidence packet of disassembly, decompilation, callee declarations and compiler-idiom notes.
- Compiled, linked and compared each candidate in a sandbox with a pinned toolchain, returning mismatches as diffs over phases of attempts with a distilled history, and added stop, resume and interrupted-run handling.
- Ran several local models against the queue across the GPUs, ordered by estimated value against difficulty and session cost, with an adapter that rewrites a matched source for its identical family.
- Harvested types and signatures from accepted sources, proved them with probe compiles and wrote the backed facts into a type registry, seeded with 1,438 RTTI skeleton classes.
- Added compiler profiles for x87 and SSE differences, pattern notes for recurring idioms, and repairs for function extents that Ghidra truncated or split.
- Ran representatives of large families through a strong model, then windows of strong-model time valued against the throughput they displace.
- Ran a supervised feedback loop with a coordinating frontier model that clusters failed sessions, proves a fix against a session's closest attempt and turns each into a pattern note, harness fix, profile or analysis repair.
- By 2026-11-01 about 5,400 of 41,370 functions were recovered, mostly by local models and the family adapter. The byte share trails well behind: 13% of functions was 1.27% of the bytecode after the first day.

- By November 11, the run had covered 50% of analysed functions and 11.3% of analysed code bytes. The [November 17 dashboard](https://bsky.app/profile/philpax.me/post/3n2ixweqod22p) showed 24,407 of 41,370 functions and 2.20 MB of 8.16 MB. Work slowed as the reconciliation pipeline became a bottleneck.
- The actor-based Rust harness replaced the TypeScript runner in December. Scheduling, acceptance, builds and type reconciliation moved into the supervising host; the browser viewer stayed in TypeScript. The December 4 and 12 runs rehearsed the cutover on copies. By December 24 the live run had recorded a passing hybrid build and new model matches.
- The host could retry work, accept byte matches, commit records after a passing rebuild and feed verified results into the type registry without per-match approval. Deployments, recurring failure analysis and exceptional recovery still needed supervision. Late December added a sandboxed session worker that produced verified matches; conflict mediation and most revision work had not moved over to it yet.
- The December 12 audit counted 26,217 of 41,370 analysed functions (63.4%) and 35.2% of analysed code bytes. The last sealed December 31 snapshot contained 32,014 tracked C++ source files. That is a file count, not a function count or a byte-coverage figure: a file may hold several functions and some records have no C++ file. No verified year-end function or byte percentage was found.

# AI and agents

## rucomfyui

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mpoxsw2vq22h" />

[rucomfyui](../../notes/Projects/AI/rucomfyui.md) (last updated July 2, 2026) is a Rust client for building and running typed ComfyUI workflows.

- Updated object-info parsing and generated typed nodes for newer ComfyUI versions.
- Added execution events through HTTP polling and optional WebSocket streaming; WebSockets can provide previews, unlike polling.
- Displayed execution state and previews on the node graph.
- Added external-crate node generation with a configurable base crate path, tested alongside built-in typed nodes.
- Added Lua event callbacks and made WebSockets the default.
- Released versions 1.0.0, 1.1.0 and 1.1.1; the July announcement says the library reached crates.io.

## Disco Diffusion Studio

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mqhm6euqqs2x" />

[Disco Diffusion Studio](../../notes/Projects/AI/Disco_Diffusion_Studio.md) (last updated July 12, 2026) is a modernization of Disco Diffusion with an editor for shaping images as they generate.

- Modernised the 2022 Disco Diffusion notebook with Claude, retaining still-image generation while removing animation, video, turbo and VR modes.
- Converted the notebook into a typed Python library and CLI with a uv environment and vendored research dependencies; model weights remain runtime downloads.
- Added a stepwise API that encodes prompts once and changes their weighted mix between diffusion steps.
- Built an interactive studio with live guidance and prompt-weight changes, latent painting, regional rerolls and checkpoint preview, revert and branching.
- Added regional tile prompting, persistence, worker integration and grid editing.
- The project reports a warm 1280x768, 250-step sampling loop improving from roughly 124 to 59 seconds on an RTX 5090, excluding first-run compilation; this is not an independently verified benchmark.
- cadaeix contributed Windows Triton support, studio input fixes and advanced controls.

- Latent painting noises strokes and injects them into the latent during generation. Checkpoint history supports preview, revert and continuation from an earlier state.
- Studio controls include guidance schedules, Perlin and eta settings, model selection and recipe presets.
- For regional prompts, overview cutouts use global prompts; inner cutouts select a tile by crop centre and fall back to global prompts when the tile has no override.
- Added CLI tile configuration and a Studio grid for selecting tiles, overriding and resetting prompts, and adjusting strength live.
- The Studio feature and studio-sauce work were merged into main. The current interactive-studio branch has later refactoring commits that remain branch-only.

## zuihitsu

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mqbqartvxc2l" />

[zuihitsu](../../notes/Projects/AI/zuihitsu.md) (last updated October 23, 2026) is a framework for persistent conversational agents with event logs and long-term memory.

- Built an append-only event log and rebuildable memory graph and search index, with Lua turns and generation and embedding endpoints.
- Added transactional Lua execution, provenance-aware reads, session compaction, semantic search and scheduled wake-ups.
- Added real-model scenario evaluation and a web console that materialises conversations, events and state in WebAssembly.
- Worked on attribution and conflicts, recurring events, Discord identity and memory references.
- Added content-addressed attachments, Discord relay, console composition and model-input budgeting.
- Developed a more ambitious knowledge-representation and provenance design; this is research and specification, not a shipped successor.

- Memory entries carry teller, context and visibility information through reads and search; identity resolution and cross-platform identity work address attribution.
- Added a scenario-based evaluation harness and a console using the server materializer compiled to WebAssembly as a read replica.
- Added a Discord connector, attachment support and a read-only boot mode for inspection.
- The proposed successor starts from a new genesis rather than migrating existing agents. Its design distinguishes propositions, assertions, attestations, perceptions and artefacts.
- The successor design also proposes model-call context manifests and accounting for influence and restrictions. These are specification concepts, not claims about the running system.
- The research coverage register distinguishes structural answers from evidence of correct extraction, policy or model behaviour. Identity resolution, belief settlement and retrieval remain open questions.

## ananke

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3n5bwtnbccs2r" />

[ananke](../../notes/Projects/AI/ananke.md) (last updated December 25, 2026) is a daemon that starts AI services on demand and places models across GPUs based on available memory.

- Built configuration inheritance, append merging and validation, followed by reload reconciliation for newly configured services.
- Added process supervision, health checks, log capture and orphan recovery.
- Implemented on-demand startup, idle timeouts and OpenAI-compatible model, chat, completion and embedding routes.
- Added streaming proxying and WebSocket upgrades.
- Added lifecycle, configuration and log APIs, event streams, `anankectl` and an embedded dashboard.
- Added CLI chat, model selection, a combined status view and file references in chat.
- Added GGUF reading and shard aggregation, memory estimation and placement, observed-peak tracking, rolling correction and OOM retry.
- Added service eviction and dynamic-service ballooning, then refined accounting using observed VRAM, descendant processes and cgroups.
- Added MTP/NextN and separate draft-model estimation, plus multi-GPU tensor and row splitting.
- Added support for more model architectures and runtime variants, including ik_llama.cpp-specific quantisation and flags.
- Reworked host-memory accounting and separated device footprint from VRAM in placement reports.
- Built a measurement and calibration pipeline, later ported from Python to Rust, with estimator validation and leave-one-model-out cross-validation. The cross-validation commit records limitations, so its results should not be presented as a general accuracy guarantee.
- Added CPU expert offload. Luna contributed the initial MoE expert-offload work; Ava Chaney contributed proportional tensor-split weights for heterogeneous GPUs.
- Added persisted request and device metrics, retention, per-service breakdowns, JSON and Prometheus endpoints.
- Added auto-restart policies and watchdogs for time-to-first-token stalls, generation stalls and speculative-decoding collapse.
- Persisted restart history and exposed it through the API, CLI, charts and Prometheus.
- Rebuilt the frontend with service views, logs, events, streaming chat, charts and configuration editing; later added persistent chat sessions, internationalisation and mobile layout work.
- Extracted estimator and placement crates, then split daemon subsystems into workspace crates.
- Added optional Docker and Podman workloads, including supervision, recovery and combined logs.
- Added llama.cpp-native endpoint passthrough, contributed by Ava Chaney and followed by proxy hardening.
- Added a per-service stop grace period, contributed by Lumi.
- Hardened SQLite defaults and migrations, including locking and migration-digest checks.
- [PR #63](https://github.com/philpax/ananke/pull/63) merged November 8. It restyled the UI, consolidated live updates on a read-only `/api/live` WebSocket, changed the API lifecycle spelling to `on_demand`, and removed oneshot services.
- The merged restyle reused [Lumi’s visual design](https://github.com/philpax/ananke/pull/60) in the existing React app. The PR listed visual polish and further real-device and stress testing as remaining.

- Fixed [per-device placement and eviction feasibility](https://github.com/philpax/ananke/pull/69), excluded [driver-reserved VRAM](https://github.com/philpax/ananke/commit/9faba3730298453d54125482f323ace21856cd80), stabilized [fit decisions](https://github.com/philpax/ananke/pull/73), and added [NixOS integration and generated configuration options](https://github.com/philpax/ananke/pull/72).
- Lumi’s [manual memory reservations](https://github.com/philpax/ananke/pull/66), [persistent operator disables](https://github.com/philpax/ananke/pull/67), and [startup, eviction and reload fixes](https://github.com/philpax/ananke/pull/68) merged December 24.
- A December pass through the backlog produced a batch of PRs. At year end they were still open and awaiting testing and iteration:
  - Model serving: [service groups](https://github.com/philpax/ananke/pull/76), [usage in streamed responses](https://github.com/philpax/ananke/pull/77), [unlisted services](https://github.com/philpax/ananke/pull/78), [declared context limits](https://github.com/philpax/ananke/pull/79), and [model aliases](https://github.com/philpax/ananke/pull/80).
  - Placement: [match the order in which llama.cpp fills GPUs](https://github.com/philpax/ananke/pull/82), [account for the output layer](https://github.com/philpax/ananke/pull/83), and [pass context checkpoint settings](https://github.com/philpax/ananke/pull/85).
  - Operations: [reservation UI fixes](https://github.com/philpax/ananke/pull/88), [copied data directory identity](https://github.com/philpax/ananke/pull/89), [loaded-state accounting](https://github.com/philpax/ananke/pull/90), [startup failure recovery](https://github.com/philpax/ananke/pull/91) and [UI diagnostics](https://github.com/philpax/ananke/pull/92), [lifecycle timers](https://github.com/philpax/ananke/pull/93), and [stable private ports across reloads](https://github.com/philpax/ananke/pull/110).
  - Documentation: [site](https://github.com/philpax/ananke/pull/75) and [draft split into tutorials, guides, reference and explanation](https://github.com/philpax/ananke/pull/86).

## makima

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mucpxodjok2m" />

[makima](../../notes/Projects/AI/makima.md) (last updated December 31, 2026) is an AI coding agent with a Rust core and a workflow that can be customized through Lua plugins.

- Co-developed a hard fork of maki with lun-4, moving functionality into Lua plugins and changing the architecture and UI. Maki already had Lua plugins, plan mode and subagents.
- Built a shared agent actor and per-session manager for turn outcomes, queues and execution limits; Lua task tools expose delegation and a plan-reviewer specialization.
- Added output truncation and offloading, and implementation-model selection.
- [Authorized Lua agents and exact-turn orchestration](https://github.com/lun-4/makima/pull/160) merged October 28 and shipped in [0.5.0](https://github.com/lun-4/makima/releases/tag/v0.5.0).
- Experimental ukai shipped in 0.8.0 with a daemon and terminal and web clients; the Android app built from source. XR and a common widget protocol across frontends remained targets.

- The fork continued to integrate upstream maki releases, including a selective 0.5.5 sync that makima’s 0.5.0 release called the last planned sync. A shared Git history does not mean all upstream-only commits are missing features.
- The agent system evolved from asynchronous subagents to a shared actor and agent graph, with session-level turn management and execution limits.
- Luna and Philpax both contributed to the agent API, which added Lua agent handles, turn tickets, subscriptions, exact-turn orchestration and invocation-scoped authorization.
- The same merge covered concurrent input and cancellation across the TUI, SDK and ACP, as well as plugin commands across frontends and subagents.
- Planning work includes plan submission and implementation-model selection; output handling gained offloading for oversized tool results and protection around writing them back.
- Merged fixes for the status bar's provider display, navigation across wrapped prompt rows and bash file operations.

- [The vision document](https://github.com/lun-4/makima/blob/93fa811eb571f64c61ac7d4d8564774eb9c835ce/VISION.md) sets the target: a small Rust kernel for durability, scheduling and authority; replaceable Luau plugins for policy and interaction; and a shared view of the same session across frontends. The bundled plugins should make it useful by default without putting their policy in the kernel. Strict typing across makima, Cordis-based plugin composition and reversible history forks were still targets.
- Luna led persistent agent graphs in [0.6.0](https://github.com/lun-4/makima/releases/tag/v0.6.0) (December 3): an append-only session log restores agents and resumes their work. [0.7.0](https://github.com/lun-4/makima/releases/tag/v0.7.0) (December 21) moved sessions and machine state to SQLite and let VMs use the host’s storage service.
- Providers moved into Lua in 0.5.0. In 0.7.0 Luna moved [compaction](https://github.com/lun-4/makima/pull/369) into Lua strategies; Philpax moved [bars and toasts](https://github.com/lun-4/makima/pull/442) into plugins and replaced the [Claude Code Node bridge](https://github.com/lun-4/makima/pull/389) with a direct connection. The runtime already used Luau.
- Luna led [ukai](https://github.com/lun-4/makima/pull/515), with Philpax reviewing; [0.8.0](https://github.com/lun-4/makima/releases/tag/v0.8.0) shipped the experimental integration on December 30. Emma contributed terminal probe fixes, Lumi early rebranding, uwx prompt changes, and itamarcps the `/history` and `/resend` commands.

# Linux and devices

## niriad

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mpk4fwgm3c2z" />

[niriad](https://github.com/philpax/niriad) (last updated July 7, 2026) is a fork of Niri that adds Sway-style splits, tabs and stacks to a scrollable window layout.

- A vibefork of niri towards sway-style window tiling. It builds on 0WD0's vertical-layout branch, which made the scroll axis configurable.
- Replaced the flat column layout with a recursive tree, allowing horizontal and vertical splits and tabbed or stacked containers within niri's scrollable strip.
- Added split and layout commands, directional focus and movement, resizing, tree simplification, tab bars and stacked title rows. Existing layout operations needed to handle nested subtrees rather than assuming every column child was a window.
- Developed drag-and-drop interactions with swaps, a translucent ghost, drop indicators, tab-header targets and cross-workspace and cross-output movement.
- New windows normally open in a new section; a pending split puts the next window into the focused section. The pending state has no visual or IPC indication.
- The resulting model is not identical to sway: it lacks parent/child container selection, and directional moves swap with siblings rather than reparenting windows. IPC exposes window paths but not the container layout or pending split state.
- Added layout fuzzing covering split layouts, scaling and mode changes, maximization and drop operations; follow-up fixes addressed focus, nested resizing, tab visibility and fullscreen restoration.
- Made good progress, but resolving the UX problems became frustrating. A shift towards a primarily zellij-based workflow also reduced the need for window tiling.

## nixos-note8

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3n5ramrmmlc2p" />

[nixos-note8](../../notes/Projects/Systems_and_languages/nixos-note8.md) (last updated December 30, 2026) is a port of NixOS to the Samsung Galaxy Note 8.

- Philpax got an upstream postmarketOS port running on the Galaxy Note 8 (SM-N950F), then asked Claude Opus 5.6 to port NixOS and bring over the existing configuration. Claude implemented and tested the port; Philpax rebooted the phone when it hung.
- NixOS booted from microSD and then [ran from internal storage](https://github.com/philpax/nixos-configuration/commit/af2412cc987161ab960556562ad5d38fec65362d). Umbriel and Noctalia got a touch bar for launching and switching apps, window controls, a virtual keyboard and touchpad, and S Pen support. The [hardware status](https://github.com/philpax/nixos-note8/blob/a512fc46369c43ae55e2566ea11ae3930c8363d5/README.md) records working Wi-Fi, speaker output, suspend and GPU-accelerated Waydroid.
- By December 30 [Bluetooth could discover and connect to devices](https://github.com/philpax/nixos-note8/commit/a512fc46369c43ae55e2566ea11ae3930c8363d5), including discovery after suspend. [Hardware decoding](https://github.com/philpax/nixos-note8/commit/3046f7764de79b112d4f80634b45bb0956386c82) worked in Firefox and mpv. mpv could play 10-bit HEVC with dithered 8-bit output; native HDR output remained open.
- The hardware support was on `nixos-note8` main. The separate [device configuration](https://github.com/philpax/nixos-configuration/pull/35) was open at the cutoff despite running on the phone. The handheld UI still needed work, and modem service, cameras, sensors, GPS, NFC, fingerprint, USB host mode and disk encryption were unsupported.

## nixos-configuration

[nixos-configuration](https://github.com/philpax/nixos-configuration) (last updated December 31, 2026) is a shared collection of system configurations and deployment tools for NixOS and SteamOS devices.

- In January the server [switched to Navidrome](https://github.com/philpax/nixos-configuration/commit/bc466efe58749daf02a8d15d4c66503564dc71ab). In February the [workstation came online under NixOS](https://github.com/philpax/nixos-configuration/commit/65c85d723cfd8b3ca3f0fb2ea7a579247f8fc72d) with a development desktop layer shared with the laptop.
- In May the desktop adopted a [Niri fork with vertical layouts](https://github.com/philpax/nixos-configuration/commit/15e26e72a89d523d9ad89d2d1734c3b4102b01c8) and [replaced Waybar with Quickshell](https://github.com/philpax/nixos-configuration/commit/30bc3085aaaa5d7bb4e2cca638c460b03e4a4424). June brought NixOS 26.05 and [layer-aware Python dotfile sync](https://github.com/philpax/nixos-configuration/commit/9c246019f72cfb77d60efbf36a84a887e8883feb). In August machine and layer directories [gained their own configuration and dotfiles](https://github.com/philpax/nixos-configuration/commit/af6722f07300f2f8416b64ee39274c6d695e2c85).
- In September the [Zephyrus G14 joined](https://github.com/philpax/nixos-configuration/commit/19780fa0379f3e53e0a5ad767f541ebb01374045). Follow-up work fixed its speakers, OLED brightness, and battery-mode GPU power.
- In October the ARM64 Steam Frame went from a home-only Nix environment to [multi-user Nix and system-manager on SteamOS](https://github.com/philpax/nixos-configuration/commit/0056d75390d9178ba0bfe5fd2a7464cb7e0c2c8b). A [nested Niri desktop](https://github.com/philpax/nixos-configuration/commit/6bda8576cdc73a59aad20d47cf182de3037f3761) followed in November alongside KDE.
- The Frame kernel lacked `hid-magicmouse`, so the Lightning Magic Trackpad 2 got a [pairing tool and userspace driver](https://github.com/philpax/magic-trackpad-2-linux-userspace/blob/569e07285798d8f4f3f906dc89fef29faf09c11f/README.md#L3-L9). The driver creates a multitouch device through `uinput`; it ran as a user service. November added [optional three-finger Back/Forward emulation](https://github.com/philpax/magic-trackpad-2-linux-userspace/commit/569e07285798d8f4f3f906dc89fef29faf09c11f) because the SteamVR input path does not pass native gestures through.
- November added [SSH deployment](https://github.com/philpax/nixos-configuration/commit/af0ae17df4016548b0b0015ba5fa8bb746c8b8bc) to pull, sync and rebuild remotely. December centralized the NixOS 26.11 release setting, [unified shared layers and CI checks across hosts](https://github.com/philpax/nixos-configuration/pull/31), and [consolidated upstream pins](https://github.com/philpax/nixos-configuration/pull/34). On December 24 the [x86_64 Steam Deck joined](https://github.com/philpax/nixos-configuration/commit/190b85d0b817c8675507b60af9ceb46b9eb35fd8), reusing the Frame’s SteamOS layer and SteamOS’s existing `/nix` mount. Both devices stayed on SteamOS.
- On December 27 [Umbriel and Noctalia replaced Niri and Quickshell](https://github.com/philpax/nixos-configuration/pull/28). The new bar includes a Blackbird-style now-playing display; a workspace plugin saves names and order. The ThinkPad, G14 and workstation had hardware checks. Frame’s nested desktop was checked in an X11 window on the ThinkPad, not in the headset. KDE stayed the default on Frame, and the Deck received applications only. The [Galaxy Note 8](#nixos-note8) also ran the shared desktop on device; its machine configuration was still a separate PR at the cutoff.

# XR and graphics

## cardinal-rs

[cardinal-rs](../../notes/Projects/Graphics_and_XR/cardinal-rs.md) (last updated June 9, 2026) is a Rust library for embedding the Cardinal modular synthesizer in other applications.

<!-- image -->

- Cardinal is a fork of VCV Rack that is designed to be used as a plugin in a DAW, and includes a great many modules as a result
- I've been a passive participant in the [Stardust XR](https://stardustxr.org/) ecosystem for years, but never an active participant
- after getting my workstation on Linux with a working PCVR setup, I decided now was the time to rectify that
- so I decided it'd be a fun project to get Cardinal working in Stardust - that is, having the modules floating in 3D space, with wires connecting them
- to do this, I first needed to convert Cardinal into a library that I could use
- this involved quite a few steps:
  - getting Cardinal and all of its included modules building in Rust, which was extraordinarily tedious
  - implementing a wgpu renderer for nanovg, the library that Cardinal uses for vector rendering
    - I initially attempted to keep the original EGL-based renderer and traffic it across into wgpu, but that did not work out, and it ended up being easier to wire up wgpu instead
  - replacing the audio backend with cpal, the standard solution for audio in Rust, and creating a Host Audio module for that cpal output
  - a _lot_ of iteration to get it to actually produce sound
  - building a test UI in egui that reimplements the core UI functionality to verify the library works
- once I had a working 2D UI, the task was then to get it into Stardust
- this took a fair bit of work in itself; to get the modules rendering in real-time, I had to use dmabuf to allow sending the textures off to Stardust to render, which required a kernel upgrade and a minor fix to Stardust
- at the time of writing, I have the modules rendering with some degree of interaction, but there's still some work left to make it all come together
- but it's not far off, and I'm excited to post a video once it's done

- The Stardust client fell short of the fidelity goal, so the project was parked.
- A [lunette](#lunette) plugin for a recorded VR performance remains a proposal.

## jc3vr

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mzotcc6hxd26" posteronly />

[jc3vr](../../notes/Projects/Games_and_modding/jc3vr.md) (last updated December 26, 2026) is a VR conversion of Just Cause 3 with stereo rendering and motion controls.

- The earlier VR post ended with a first-person camera and debugging tools, with stereo, OpenXR, UI and motion controls still ahead.
- Experimented with rendering the scene twice, eye offsets and per-eye projection; fixed render-list rotation so geometry appeared in the second eye.
- Captured the game HUD for a floating per-eye panel, with world-space following and projection compensation. A more ambitious depth-layer split was parked and defaulted off.
- Added OpenXR session and frame handling, tracked poses, eye rendering and compositor submission; corrected eye poses and canted-headset orientation.
- Added a floating debug panel and static foveated rendering.
- Reworked stereo rendering into a single geometry walk instead of drawing the entire scene twice.
- Renamed jc3vrs to jc3vr. Main remains explicitly unfinished and asks people not to repackage early builds.
- The following work started on the controllers branch and [merged on November 25](https://github.com/ferrobrew/jc3vr/pull/68). Motion controls joined the seated gamepad mode on main, and single-pass stereo became the default with stereo-aware TAA and FSR 2.2.
- Added OpenXR controller grip and aim poses, haptics, Index and Touch bindings, input-edge handling and control schemes.
- Added wrist IK and late-render correction for tracked hands and weapons; hand-based rays drive weapon and grapple aiming.
- Handled lost or stale controller input, requiring neutral input before affected hands resume, and added arbitration between gameplay, UI and the then-current replay system.
- Adapted native menus and the map for controller pointers; added VR body calibration, controls, comfort and display settings.
- Made the debug panel an in-world tool with controller pointing, play-space positioning and input ownership.
- Added roomscale floor height, crouch, movement and seat transitions, followed by head-following body movement and procedural torso, pelvis and leg posing.
- Worked on planted feet, gait and arm solving, with handover to game animation for ledges, scripts and hit reactions; added poses for crouching, kneeling, sitting, swimming, wingsuit and parachute.
- Connected a temporal body estimator and terrain observations. Body estimation later ran in headset sessions, though that does not verify every terrain-aware pose.
- Experimented with selectively combining authored camera motion with tracked head movement for takeoff, landing, recovery, pickups and hanging; [later removed that subsystem](https://github.com/ferrobrew/jc3vr/commit/20a068462200a0555dffff8094f8cd877bc4d28d).
- Added physical hand capsules, contact haptics and character interaction; joint-based object grabbing was initially disabled over lifecycle concerns and later enabled by default.
- Developed hand climbing, flinging and mantling, later adding moving-body and vehicle grips. The December headset session exercised climbing; the follow-up checklist still covered later changes.
- Added a shared nearest-target resolver for physical interactions, including continuous acquisition while grip is held.
- Added vehicle interactions including steering wheels, handlebars, flight controls, parachute handles, doors, mounted guns and stunt holds.
- Developed holsters, foregrips, physical reloads, magazine wells, slides, bolts and pumps; later work connected magazine detachment and preserved chambered rounds.
- Rebuilt two-handed inventory around item identity and exclusive hand, socket or world locations, with the game slots projected from the loadout table.
- Added spatial weapon interactions including taking guns, drawing and holstering, handing weapons between hands and supporting long guns.
- Added hand-driven grapple reeling, yanking and swing pumping, and remote snatching of weapons and carryable objects.
- Replaced an earlier grenade representation with native physical grenade actors: the in-game pin state determines whether they are live. Dropping one with its pin in is inert, and live catches retain their fuse.
- Built tracking recording, headsetless replay, scenario assertions and synthetic tracking. The in-game replay and scenario assertions were [later removed](https://github.com/ferrobrew/jc3vr/commit/bf8f7821b16ac818a0c90894c4dfc6670ec19759); recording and offline analysis remained. Neither replay nor analysis establishes headset comfort or native physics behaviour.
- The [December 18 headset session](https://github.com/ferrobrew/jc3vr/blob/57f883bf4f6ec3c1d5cb560cd26d4564da950ca4/docs/sessions/2026-12-18_03-26/README.md#L13-L35) recorded 24 minutes across on-foot play, flight and vehicles. It held 75 Hz for most frames and confirmed climbing and improvements to the landing and get-up camera. It also exposed stereo artifacts, body clipping and regressions, and ended in the known WaveWorks crash. The final December commits postdate that test build.

- Ran GPU EgoPoser body estimation in a [November 14 headset session](https://github.com/ferrobrew/jc3vr/blob/57f883bf4f6ec3c1d5cb560cd26d4564da950ca4/docs/sessions/2026-11-14_02-05/README.md#L1-L13). The [December demo](https://bsky.app/profile/philpax.me/post/3n527nd6yxc2p) showed the body pose and IK work backed by a custom D3D11 inference engine.
- December added [synchronized stereo video, audio and tracking capture for Rerun](https://github.com/ferrobrew/jc3vr/blob/57f883bf4f6ec3c1d5cb560cd26d4564da950ca4/docs/mod/capture.md) and [scripted headsetless rehearsals](https://github.com/ferrobrew/jc3vr/commit/38591d22ac5df3e5300180bc985ab7a5a54bc61f). Later changes refined gesture flight and directional gait and added live scope and cockpit views, grab outlines, and stereo fixes for lights and water. The [follow-up headset checklist](https://github.com/ferrobrew/jc3vr/blob/57f883bf4f6ec3c1d5cb560cd26d4564da950ca4/docs/sessions/2026-12-18_03-26/next-session.md) remained open. The companion [pyxis-defs update](https://github.com/ferrobrew/pyxis-defs/commit/4fbd39bc5142ee5787ec4d93bbf95fa5cd246a48) describes engine types and shader selection for the water work.

## lunette

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mxsdqpvsr227" posteronly />

[lunette](../../notes/Projects/Graphics_and_XR/lunette.md) (last updated December 31, 2026) is a scriptable XR workspace for viewing and interacting with desktop apps and monitors in a headset.

- Booted LÖVR from Rust and ported WayVR’s Smithay compositor, with DMA-BUF/Vulkan imports, a shared-memory fallback and an OpenXR overlay.
- Built an initial workspace with window and monitor panels, two-handed laser interaction, a virtual keyboard and saved layouts.
- Added portal-based monitor capture, host input injection, per-hand Wayland seats and clipboard bridging.
- Made the workspace reloadable and scriptable without disturbing clients, added a control socket and lunctl, and switched to statically checked Luau.
- Reorganised desktop behaviour into configurable plugins and services; restored Wayland protocols and added popup, subsurface and drag handling.
- Built an audio-reactive aurora using PipeWire capture, shared audio analysis and VR controls.
- Built a spatial UI toolkit with layout, text, React-like authoring, controls and a widget gallery; added curved panels, themes, accessibility and saved arrangements.
- Worked on Steam Frame performance with an in-headset performance panel, tiered Luau compilation and reduced frame allocations.

- Connected the compositor to the frame loop with bounded communication and skipped layer blits for undamaged surfaces.
- Worked on retaining the compositor and its Wayland clients across Lua reloads and hard restarts, including GPU quiescence and buffer re-import.
- Reconciled the compositor against a WayVR baseline and restored protocols, popup and subsurface rendering and drag-and-drop behaviour.
- Added safe mode and an integrated Luau checker; checking does not run plugin initializers.
- The plugin runtime tracks dependencies, capabilities, services and owned effects, with rollback and cleanup quarantine. Plugins share a Lua state and native API, so this is not a security boundary.
- Added schema-derived configuration, a runtime manager, saved settings and a recovery plugin.
- Added workspace tags, arc layout, placement rules and saved arrangements; panels gained two-handed resizing and pushing, and the wrist menu gained grouping and tear-off placement. In December, explicit workspace membership replaced workspace tags as the way to group panels into workspaces.
- The spatial UI toolkit gained text fields, dialogs, notifications, images and Markdown, plus curved panels, near-touch interaction and plugin-owned 3D volumes.
- Added accessibility semantics, options and contrast checks, along with persistent theme, panel and menu settings.
- Explored OpenXR overlays, OpenVR lifecycle support, Steam Frame bindings and desktop-simulator fallbacks. These changes are not independent hardware validation.
- Added offscreen graphics and logic-headless tests; these do not establish headset presentation, controller behaviour or comfort.

- Split the wrist menu into a gauntlet and a list, so the shortcuts stay reachable while the list is open; shrank and repositioned the button, wrapped it around the wrist and faded it as it turns away from the head.
- Added a placement-memory plugin that saves a keyed surface's pose on drop and restores it across reloads and restarts; the keyboard and wrist menu use it, and the keyboard also keeps its size and whether it was shown by hand.
- Made panel curves signed and axis-selectable, with images subdivided to follow the surface, and let a two-handed grab zoom a UI host panel about its centre.
- Gave menu actions icons and added a Hide panels action that hides every non-essential panel, including ones opened while it holds, plus an optional shortcut row. Hide panels was initially a default shortcut, but was no longer one by year end.
- Extended Hide panels to the toolkit's panels and the keyboard, which is suppressed in place rather than moved, and saved the wrist menu's open and torn-off state.
- Hid idle laser beams over another application's scene unless they hover, grab or press.

- November added [Vulkan multiview for OpenVR](https://github.com/philpax/lunette/pull/94), [shared lighting and stereo curtains for the aurora](https://github.com/philpax/lunette/pull/95), and [persistent panel curvature and locks](https://github.com/philpax/lunette/pull/96). The aurora timings were measured offscreen. A December [LÖVR and Luau update](https://github.com/philpax/lunette/commit/41c9afd20d5b8739b4a0b8a9bf69008cfedd59c9) brought eye-tracked foveation support and Luau 0.750.
- Luna’s [Windows host port](https://github.com/philpax/lunette/pull/97) added window and monitor sharing, input, and WASAPI audio. A Quest 3 session in SteamVR alongside VRChat exercised window sharing, controllers, and the virtual keyboard. The keyboard was later [rebuilt on the spatial toolkit](https://github.com/philpax/lunette/commit/3cae509e57b302e99961b57511c47b082cf55562). A December [licence split](https://github.com/philpax/lunette/pull/108) confined WayVR-derived GPL code to two Linux crates.
- [Panel manipulation and host input](https://github.com/philpax/lunette/pull/103) added precise transforms, separate scaling and resizing, undo/redo, and a searchable launcher. A Bigscreen Beyond session under Monado exercised controllers and captured mouse and keyboard input, including monitor mirrors, Wayland apps, and X11 apps.
- The [December workspace snapshot](https://github.com/philpax/lunette/commit/f5b30c9ac1d6db964750ca6c4c6a63098eb796c1) has explicit workspace membership, group transforms, pinned panels, a sliding 3D cube switcher, and placement restoration for returning windows. The [cube trial](https://github.com/philpax/lunette/commit/c7ae9fcb3e72728b7c1c1ecd01850cf60a495bc0) exercised the Linux mouse-and-keyboard path in a headset. Controller and hand-tracking coverage for the workspace switcher was simulated, and the final fixes awaited another headset run.

# Other work

## rentseeker

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3mkksdpi7ik2d" />

[rentseeker](https://bsky.app/profile/philpax.me/post/3mkjslkaxts2e) (last updated May 1, 2026) is an apartment-search tool that ranks Stockholm listings and shows them on a map with travel times.

- Built a tool for finding a Stockholm apartment. It ranked listings using features extracted from their descriptions. The [initial demo](https://bsky.app/profile/philpax.me/post/3mkjslkaxts2e) was followed by [a map and scoring metrics](https://bsky.app/profile/philpax.me/post/3mkjvgnhnoc2m), then the travel-time view.
- In May moved personal search preferences into configuration, including filters, scoring weights and transit settings.

## JC2-MP

[The JC2-MP Linux launcher](https://github.com/philpax/jc2mp-linux-hack) (last updated October 28, 2026) is a tool for running Just Cause 2: Multiplayer under Proton.

- Made a [standalone Linux launcher](https://github.com/philpax/jc2mp-linux-hack) to get Just Cause 2: Multiplayer past startup failures under Proton. The project verified the main menu, Settings and online play on Steam build 1867542 with Proton Experimental 11.0.
- Revised the launcher and added regression tests in a follow-up. This was compatibility work for the multiplayer mod, separate from [Unjust Cause 2](#unjust-cause-2).

## VRChat transcoding

[VRChat transcoding](https://github.com/meoiswa/vrchat-transcode-utilities) (last updated November 16, 2026) is a collection of tools for preparing videos to play in VRChat.

- Replaced a flag-driven script with an [interactive transcoding wizard](https://github.com/meoiswa/vrchat-transcode-utilities/commit/d5d3043cd9c47ce5fc0c5d22659c5e066bbdfec5). It probes the input, offers audio-track selection and subtitle burn-in, and encodes a short preview that can be adjusted before committing to the full VRChat-ready MP4.
- Added [HDR-to-SDR tone mapping and resize controls](https://github.com/meoiswa/vrchat-transcode-utilities/commit/3ebddfbd542be226f7738e5ddb11a479aad167f3), then addressed [non-square-pixel sources](https://github.com/meoiswa/vrchat-transcode-utilities/commit/3ee62fffe227bca9528274b26a0a718e339d462e). November fixed square-pixel output after resizing and adjusted encoder buffering.

## contributing-templates

[contributing-templates](https://github.com/philpax/contributing-templates) (last updated November 16, 2026) is a collection of reusable contribution guidelines for people and coding agents.

- Started a [set of reusable contribution guidelines](https://github.com/philpax/contributing-templates) for people and coding agents. General and Rust guidance gained TypeScript, React and Tailwind variants in July, followed by a pass to remove duplication.
- In November the web templates [switched from ESLint and Prettier to oxlint and oxfmt](https://github.com/philpax/contributing-templates/pull/1). The Rust template added a preference for typed serialization when the JSON shape is known.
