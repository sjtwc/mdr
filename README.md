# mdr

[![CI](https://github.com/sjtwc/mdr/actions/workflows/ci.yml/badge.svg)](https://github.com/sjtwc/mdr/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/mdr-cli.svg)](https://crates.io/crates/mdr-cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A fast, native Markdown reader for Kitty-compatible terminals.

> **Status: 0.1.0.** The CLI, document IR, layout, themes, syntax highlighting,
> scroll-only reader mode, search, TOC, link handling, local/remote graphics, SVG,
> Mermaid diagrams, and live reload are in place. Code layout highlights in parallel
> and a `just bench` harness tracks the startup budget.

`mdr` is planned as a single Rust binary that renders Markdown as real, selectable
text with clickable links, syntax-highlighted code, boxed tables, and inline images
through the [Kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).

## Current behavior

- `mdr file.md` opens a scroll-only read mode with Nvim-style motions, search,
  TOC, and scrollable help.
- `cat file.md | mdr` reads the document from stdin and keys from `/dev/tty`.
- `mdr --print file.md` writes styled text on a TTY and plain text when piped.
- `mdr file.md > out.txt` writes plain text with no escape leakage.
- Book-like layout: a 100-column cap, centered on wider terminals, with OSC 66
  heading scaling on Kitty and a styled bold/color fallback on Ghostty.
- GFM callouts, task lists, strikethrough, autolinks, footnotes, description lists,
  boxed tables with styled/wrapped cells, nested callouts/quotes, and
  syntax-highlighted code fences.
- Kitty and Ghostty render graphics directly; tmux falls back to styled text
  without graphics.
- OSC 8 clickable links, dark/light themes with `--theme`, and `NO_COLOR` support.
- Local and remote PNG, JPEG, WebP, GIF, and SVG images render through Kitty
  graphics on Kitty and Ghostty; small images keep their natural size and large
  images scale to fit the article width and viewport height.
- Remote HTTPS images load in the background with a provisional image box, are
  cached under `~/.cache/mdr/remote`, and fall back to captions on failure.
- Incremental `/` and `?` search with smartcase, match highlighting, `n`/`N`,
  table of contents (`t`), link cycling, and jump history.
- Mermaid fenced blocks render in the background through `mmdc` when available,
  fall back to `npx @mermaid-js/mermaid-cli` with `--mermaid=on`, use a disk cache,
  and fall back to the source code block on failure.
- File and local-image changes reload in place, preserving the visible anchor;
  `r` forces a reload and `--no-watch` disables automatic watching.
- A right-hand contents sidebar appears on terminals at least 100 columns wide,
  with `Ctrl-l`/`Ctrl-h` focus switching and heading jumps. Narrow terminals keep
  the modal TOC.
- `s` toggles a plain, soft-wrapped source view with its own scroll position and
  search over the raw Markdown.
- `v` enters select mode: mouse capture is released so terminal drag-select and
  copy work on rendered or source text; `Esc` returns.

## Planned features

- Post-1.0: tmux passthrough plus WezTerm and iTerm2 support.

## Install

Install the latest stable release:

```bash
cargo install mdr-cli
```

Or use the release installer:

```bash
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/sjtwc/mdr/releases/latest/download/mdr-cli-installer.sh | sh
```

The crate is `mdr-cli`; the installed binary is `mdr`. Prereleases are only
installed when requested explicitly, for example
`cargo install mdr-cli --version 0.1.0-alpha.10`.

## Usage

```bash
mdr README.md                 # full-screen reader
cat README.md | mdr           # reader, document from stdin
mdr --print README.md         # styled on a TTY, plain when piped
mdr README.md > out.txt       # plain text, no escape leakage
mdr --print --force-ansi README.md | less -R
mdr --theme light README.md   # explicit light or dark palette
mdr --text-sizing off README.md  # disable OSC 66 heading scaling
mdr --no-images README.md     # captions only, no graphics
mdr --offline README.md       # never fetch remote images
mdr --allow-http README.md    # permit plain-HTTP image URLs
mdr --mermaid=on README.md    # allow npx for Mermaid if mmdc is absent
mdr --no-watch README.md      # disable live reload
```

Mermaid uses `mmdc` automatically when installed. `--mermaid=on` opts into
`npx -y @mermaid-js/mermaid-cli`; `--mermaid=off` keeps diagrams as code blocks.
`MDR_MERMAID_CMD` overrides the renderer command.

Remote images are HTTPS-only by default, capped by timeout, response size, and
pixel count, limited to image content types, and fetched through a three-worker
background pool. Loopback and private-network URLs are rejected unless
`MDR_ALLOW_PRIVATE_NETWORK=1` is set.

OSC 66 heading scaling is enabled automatically on Kitty only; Ghostty 1.4
parses but does not render OSC 66, so headings use the styled fallback there.
It is disabled under tmux and can be forced with `--text-sizing on` or
`MDR_TEXT_SIZING=1`.

## Configuration

`mdr` layers settings in this order:

1. built-in defaults
2. user config (`$XDG_CONFIG_HOME/mdr/config.toml`, `--config`, or `MDR_CONFIG`)
3. project `.mdr.toml` discovered upward from the document
4. environment variables
5. CLI flags

```bash
mdr config init       # write a commented user config
mdr config path       # print the user config path
mdr config show       # print the effective configuration
mdr config validate   # parse, clamp, and report warnings
```

Use `mdr config show --file doc.md` to include that document's project config,
and `--no-project-config` to ignore project files.

```toml
cache_dir = ""              # default XDG cache; MDR_CACHE_DIR overrides

[render]
width = 100                 # 20..=240
theme = "auto"              # auto | light | dark
text_sizing = "auto"        # auto | on | off

[ui]
sidebar = "auto"            # auto | on | off
sidebar_width = 28          # 16..=48
sidebar_min_columns = 100   # 60..=240

[reader]
watch = true
watch_debounce_ms = 250     # 50..=5000
watch_poll_ms = 400         # 50..=5000

[images]
enabled = true
remote = true
allow_http = false
timeout_seconds = 10        # 1..=300
max_bytes = 10485760
max_pixels = 67108864
cache_mb = 256              # 0..=4096
max_image_height = 30       # 1..=200

[mermaid]
mode = "auto"               # auto | on | off
cmd = ""
```

The legacy top-level `watch` is still accepted when `[reader].watch` is absent.
Environment variables include `MDR_CONFIG`, `MDR_CACHE_DIR`, `MDR_TEXT_SIZING`,
`MDR_MERMAID_CMD`, `MDR_GRAPHICS`, `MDR_ALLOW_PRIVATE_NETWORK`, and `NO_COLOR`.

## Keys

| Key | Action |
| --- | --- |
| `j` / `k`, arrows | Scroll down / up one line |
| `Ctrl-d` / `Ctrl-u` | Scroll half page down / up |
| `Ctrl-f` / `Ctrl-b` | Scroll page down / up |
| `Ctrl-e` / `Ctrl-y` | Scroll one line (aliases) |
| `gg` / `G` | Document top / bottom |
| `H` / `M` / `L` | Document top / middle / bottom |
| `{` / `}` | Previous / next paragraph |
| `]h` / `[h` | Next / previous heading |
| `/` / `?` | Search forward / backward |
| `n` / `N` | Next / previous match |
| `Esc` | Clear search, selection, or close an overlay |
| `t` | Table of contents |
| `Tab` / `Shift-Tab` | Cycle links |
| `Enter` / `o` / `gx` | Open selected link, or first link on the top visible line |
| `]l` / `[l` | Next / previous link |
| `Ctrl-o` / `Ctrl-i` | Jump back / forward |
| `Ctrl-l` / `Ctrl-h` | Focus the sidebar / document |
| `s` | Toggle source / rendered view |
| `v` | Select / copy mode |
| `r` | Reload the file |
| `F1` / `g?` | Help |
| `q` / `Ctrl-C` | Quit |

Mouse wheel scrolls the document, or the sidebar when the pointer is over it;
clicking a link opens it and clicking a heading in the sidebar jumps there. Read
mode is scroll-only and has no cursor or focus-line highlight; the sidebar has its
own selection only while focused. In select mode the terminal handles drag-select
and copy; keyboard scrolling still works.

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
