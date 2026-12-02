# mdr

[![CI](https://github.com/sjtwc/mdr/actions/workflows/ci.yml/badge.svg)](https://github.com/sjtwc/mdr/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/mdr-cli.svg)](https://crates.io/crates/mdr-cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A fast, native Markdown reader for Kitty-compatible terminals.

> **Status: early alpha.** The project structure, CI, and release pipeline are in
> place; the viewer itself is not implemented yet.

`mdr` is planned as a single Rust binary that renders Markdown as real, selectable
text with clickable links, syntax-highlighted code, boxed tables, and inline images
through the [Kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).

## Planned features

- Full-screen, scrollable reader with vim-style keys and mouse wheel.
- Native text: selectable, searchable, and reflowable on resize.
- OSC 8 hyperlinks and OSC 66 large headings with graceful fallback.
- Inline PNG/JPEG/WebP/SVG images, with captions and safe remote fetching.
- GFM tables, task lists, callouts, footnotes, and syntax highlighting.
- Search, table of contents, and keyboard/mouse link opening.
- File watch/reload with anchored scroll position.
- Stream mode for pipes: `mdr --print README.md`, or `mdr README.md > out.txt`.
- Kitty and Ghostty first; tmux falls back to styled text.

## Install

The first alpha is published:

```bash
cargo install mdr-cli --version 0.1.0-alpha.1
```

Or use the release installer:

```bash
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/sjtwc/mdr/releases/download/v0.1.0-alpha.1/mdr-cli-installer.sh | sh
```

The crate is `mdr-cli`; the installed binary is `mdr`.

## Usage

```bash
mdr README.md                 # full-screen reader
cat README.md | mdr           # reader, document from stdin
mdr --print README.md         # rich text to stdout
mdr README.md > out.txt       # plain text, no escape leakage
```

## Development

Requirements: Rust stable, `just`, `lefthook`, `cargo-nextest`, `cargo-deny`,
`cargo-insta`, and optionally `actionlint` for workflow validation.

```bash
lefthook install
just check
just run -- --help
```

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for the full workflow and
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design.

## License

MIT. See [LICENSE](LICENSE).
