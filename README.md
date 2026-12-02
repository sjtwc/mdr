# mdr

A fast, native Markdown reader for Kitty-compatible terminals.

> **Status: early scaffold.** The project structure and development pipeline are
> in place; the viewer itself is not implemented yet.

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

Not published yet. Once the first alpha is out:

```bash
cargo install mdr-cli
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

Requirements: Rust stable, `just`, `lefthook`, `cargo-nextest`, `cargo-deny`, and
`cargo-insta`.

```bash
lefthook install
just check
just run -- --help
```

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for the full workflow and
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design.

## License

MIT. See [LICENSE](LICENSE).
