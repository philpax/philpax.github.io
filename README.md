# paxsite

The source of [philpax.me](https://philpax.me), and the static site generator that builds it. The generator uses `paxhtml`, an HTML templating library.

Clone the repository with `--recurse-submodules`, or run `git submodule update --init`. The gardens in the page margins come from a submodule.

    cargo serve

serves the site at <http://localhost:8192>, and reloads open pages after each change to the content, the styles or the scripts.

    cargo run --release

builds the site into `public/`. If the site has errors, the command prints them and writes nothing.

[CONTRIBUTING.md](CONTRIBUTING.md) describes the setup, the commands, the content and the publishing of posts. [docs/architecture.md](docs/architecture.md) describes how the site is built.
