# mdr

[![CI](https://github.com/sjtwc/mdr/actions/workflows/ci.yml/badge.svg)](https://github.com/sjtwc/mdr/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/mdr-cli.svg)](https://crates.io/crates/mdr-cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A fast, native Markdown reader for Kitty-compatible terminals.

> **Status: M0 skeleton.** The CLI, stream renderer, full-screen reader, config,
> and release pipeline are in place. Rich typography, images, search, and TOC are
> upcoming.

`mdr` is planned as a single Rust binary that renders Markdown as real, selectable
text with clickable links, syntax-highlighted code, boxed tables, and inline images
through the [Kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).

## Current behavior

- `mdr file.md` opens a scrollable reader with `j`/`k`, arrows, page keys, and `q`.
- `cat file.md | mdr` reads the document from stdin and keys from `/dev/tty`.
- `mdr --print file.md` writes styled text on a TTY and plain text when piped.
- `mdr file.md > out.txt` writes plain text with no escape leakage.
- Images render as captions until the graphics milestone.

## Planned features

- Richer typography with OSC 66 headings and a theme system.
- Inline PNG/JPEG/WebP/SVG images through Kitty graphics.
- GFM callouts, better table layout, and syntax highlighting.
- Search, table of contents, and keyboard/mouse link opening.
- File watch/reload with anchored scroll position.
- Kitty and Ghostty first; tmux falls back to styled text.

## Install

The first alpha is published:

```bash
cargo install mdr-cli --version 0.1.0-alpha.2
```

Or use the release installer:

```bash
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/sjtwc/mdr/releases/download/v0.1.0-alpha.2/mdr-cli-installer.sh | sh
```

The crate is `mdr-cli`; the installed binary is `mdr`.

## Usage

```bash
mdr README.md                 # full-screen reader
cat README.md | mdr           # reader, document from stdin
mdr --print README.md         # styled on a TTY, plain when piped
mdr README.md > out.txt       # plain text, no escape leakage
mdr --print --force-ansi README.md | less -R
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
