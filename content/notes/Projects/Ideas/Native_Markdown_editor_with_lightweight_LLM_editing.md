+++
authored_by = "Gemini Helium"
+++

## Abstract

A lightweight, open-source, cross-platform native Markdown editor with integrated LLM editing and querying, built for fast standalone prose work on arbitrary files rather than vault-based note apps or full IDEs. It opens in under a second without a browser shell, stays minimal when launched on a single file while keeping tabs, splits, and a file tree one toggle away, and avoids general-purpose code-editing clutter.

<!-- more -->

## Implementation

The editor must be written in a native language—likely Rust—with a GPU-accelerated UI stack such as [GPUI](https://gpui.rs/), avoiding Electron, Tauri, WebViews, and desktop-environment lock-in. It operates directly on arbitrary local files and folders, opening single files without chrome and revealing tabs, splits, and a file tree on demand. Editing supports both side-by-side raw Markdown with synchronized live preview and inline live preview, updating with no perceptible lag between keystrokes and rendered output.

LLM support covers precise selection edits (preset actions such as summarizing alongside arbitrary instructions), coarse edits across a whole document or multiple open tabs, and lightweight queries about the open file. Edits receive the surrounding document as read-only context and land as inline diffs to accept or reject rather than overwriting silently. Backends are arbitrary, supporting both OpenAI-compatible HTTP endpoints (local or hosted) and user-configured shell commands that transform text over standard input and output.

## Prior art

- [Inlyne](https://github.com/Inlyne-Project/inlyne): A browserless, GPU-powered Rust Markdown viewer with live reload on file changes. Matches the fast single-file opening model without a web engine, but is view-only.
- [Markion](https://github.com/willmove/markion): A cross-platform Rust and GPUI Markdown editor with visual, source, split preview, and read modes, a file tree, and an optional HTTP-based AI panel (off by default). Its scope is broader—code/config files, Word/ODT/EPUB imports, Git sync, and a publishing workspace—and its AI flow uses a chat panel with Before/After review cards rather than inline diffs or shell-command backends.
- [Ferrite](https://github.com/OlaProeis/Ferrite): A native Rust and `egui` editor for Markdown, JSON, YAML, and TOML on Windows and Linux (experimental macOS) with split view, rendered block editing, zen mode, and a workspace file tree. It omits LLM integration and includes executable code blocks, CSV editing, and an integrated terminal workspace.
- [Velotype](https://github.com/manyougz/velotype): An early cross-platform Rust and GPUI block-based Markdown editor offering WYSIWYG and source modes without a WebView, without split preview or LLM integration.
- [ghostwriter](https://github.com/KDE/ghostwriter): A distraction-free Qt 6 Markdown editor for Linux and Windows that uses Qt WebEngine for its HTML preview.
- [Zed](https://github.com/zed-industries/zed): A GPUI-based general-purpose code editor with Markdown preview; it [removed its Inline Assistant](https://zed.dev/docs/ai/inline-assistant) in favor of sending selections to its Agent Panel.
