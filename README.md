# paxsite

A custom SSG backed by `paxhtml`, a HTML templating library.

    cargo serve

serves the site at <http://localhost:8192> and reloads open pages as its content, styles or scripts change.

    cargo run --release

builds it into `public/`, writing only what changed, and `cargo run -- check` looks for errors without building anything. See CONTRIBUTING.md for the other options, and for how it all works.

The gardens in the margins come from a submodule, so clone with `--recurse-submodules`, or run `git submodule update --init`.

## Fonts

The faces are cut at build time from the variable originals in `assets/source/fonts/`: each is subset to the characters the pages set in it and instanced to the weights and optical sizes the stylesheet uses, then served as WOFF2. The results are cached in `.cache/artifacts/font/`, so a build that doesn't change the text reuses them. Building HarfBuzz for this needs a C++ compiler. See CONTRIBUTING.md for details.

## Music library

`assets/baked/music.json` is exported from Navidrome (0.64 or later) with `cargo run -p music-export`, using the server and credentials in Blackbird's config (`~/.config/blackbird/config.toml`). See CONTRIBUTING.md for details.
