# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1](https://github.com/sjtwc/mdr/compare/v0.1.0...v0.1.1) - 2026-12-10

### Added

- add layered settings and config commands ([#52](https://github.com/sjtwc/mdr/pull/52))
- improve table styling and nested block borders ([#49](https://github.com/sjtwc/mdr/pull/49))
- add a native select and copy mode ([#48](https://github.com/sjtwc/mdr/pull/48))
- add a plain source view toggle ([#47](https://github.com/sjtwc/mdr/pull/47))
- add a right-hand contents sidebar ([#46](https://github.com/sjtwc/mdr/pull/46))
- reload files on change with anchored scroll ([#44](https://github.com/sjtwc/mdr/pull/44))

### Added

- Layered configuration: defaults, user TOML, project `.mdr.toml`, environment,
  then CLI. Project files are discovered upward from the document.
- `mdr config path`, `mdr config show`, `mdr config validate`, and
  `mdr config init` commands.
- `[ui]` sidebar mode/width/threshold and `[reader]` watch timing settings.
- `cache_dir` and `MDR_CACHE_DIR` for the image/Mermaid cache root.
- `--sidebar`, `--sidebar-width`, and `--no-project-config` flags.
- Validation clamps numeric ranges and warns about unknown config keys.
- A right-hand contents sidebar appears on terminals at least 100 columns wide.
  `Ctrl-l`/`Ctrl-h` switch focus, `j`/`k` and `Enter` navigate headings, and
  `t` toggles the pane while narrow terminals keep the modal TOC.
- Sidebar mouse support: the wheel scrolls the outline and clicking an entry
  jumps to that heading.
- `s` toggles a plain, soft-wrapped source view with its own scroll position and
  raw-Markdown search. Source mode hides the sidebar and link navigation, and
  reloads/resizes preserve its visible anchor.
- `v` enters select mode, releasing mouse capture so terminal drag-select and copy
  work on rendered or source text. `Esc` or `v` restores mouse capture.
- File and local-image changes reload in place with a 400 ms poll and 250 ms
  debounce, preserving the visible scroll anchor.
- `r` forces a reload; `--no-watch` and `watch = false` disable automatic watching.
- Reloads delete Kitty placements and reset the image registry so reused image IDs
  cannot leave stale graphics on screen.
- Read errors or deleted files keep the previous document visible with a status
  message, and recreated files reload normally.

### Changed

- Table cells preserve bold, italic, inline-code, and link styling while wrapping;
  alignment now operates on styled spans.
- Quotes and callouts keep their left border on interior blank lines, including
  nested quotes and callouts.

## [0.1.0](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.10...v0.1.0) - 2026-12-05

### Changed

- First stable release. No functional changes since `0.1.0-alpha.10`; install
  instructions now track the latest stable release.

## [0.1.0-alpha.10](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.9...v0.1.0-alpha.10) - 2026-12-05

### Other

- parallelize code highlighting and harden coverage ([#40](https://github.com/sjtwc/mdr/pull/40))
- point install instructions at 0.1.0-alpha.9 ([#38](https://github.com/sjtwc/mdr/pull/38))

### Added

- `just bench` / `cargo bench --bench render` measures parse, layout, and paint for
  a generated ~200 KB document.
- PTY coverage for resize anchoring, SIGINT/SIGTERM terminal restoration, and
  scrolling without image retransmission.
- CLI coverage for missing paths, invalid configuration, broken pipes, and empty
  input, plus a corrupt-image test.

### Changed

- Fenced code blocks highlight in parallel on multi-core machines, and syntect
  syntax/theme data loads once per process. A code-heavy 200 KB document now paints
  in well under the 80 ms cold-start budget instead of spending most of it in
  syntax highlighting.
- Resize anchoring picks the anchor match closest to the previous scroll position,
  so duplicate lines above the viewport cannot pull the reader backwards.

## [0.1.0-alpha.9](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.8...v0.1.0-alpha.9) - 2026-12-05

### Added

- add background Mermaid rendering ([#37](https://github.com/sjtwc/mdr/pull/37))
- add scroll-only read mode ([#35](https://github.com/sjtwc/mdr/pull/35))

### Other

- point install instructions at 0.1.0-alpha.8 ([#33](https://github.com/sjtwc/mdr/pull/33))

### Added

- Mermaid fenced blocks render in a background worker with a compact placeholder
  and anchored reflow.
- `mmdc` auto-detection, `--mermaid=on` npx fallback, `--mermaid=off` code-block
  fallback, and `MDR_MERMAID_CMD` override.
- Mermaid PNG cache under `$XDG_CACHE_HOME/mdr/mermaid`, keyed by source and theme.
- Render failures restore the source code block with a muted error note.

### Changed

- Read mode is now scroll-only: `j`/`k` and the other navigation keys move the
  viewport instead of a hidden focus line. `H`/`M`/`L` jump to the document
  top/middle/bottom, and `zt`/`zz`/`zb` were removed until a future View/Select
  mode introduces a cursor.
- Search, TOC, heading, and link jumps now store scroll positions. `gx` opens the
  selected link or the first link on the top visible line.

## [0.1.0-alpha.8](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.7...v0.1.0-alpha.8) - 2026-12-04

### Other

- *(deps)* bump signal-hook from 0.3.18 to 0.4.6 ([#21](https://github.com/sjtwc/mdr/pull/21))
- *(deps)* bump sha2 from 0.10.9 to 0.11.0 ([#20](https://github.com/sjtwc/mdr/pull/20))
- point install instructions at 0.1.0-alpha.7 ([#30](https://github.com/sjtwc/mdr/pull/30))

## [0.1.0-alpha.7](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.6...v0.1.0-alpha.7) - 2026-12-04

### Fixed

- correct backward focus, Ghostty headings, and adaptive images ([#28](https://github.com/sjtwc/mdr/pull/28))

### Other

- point install instructions at 0.1.0-alpha.6 ([#26](https://github.com/sjtwc/mdr/pull/26))

### Changed

- Automatic OSC 66 heading scaling is now Kitty-only; Ghostty headings use the
  styled bold/color fallback because Ghostty parses but does not render OSC 66.
- Image sizing keeps small images at natural size and scales large images to fit
  the article width plus a viewport-relative height cap.
- The focus line is now internal: the document cursor background and gutter
  marker were removed.

### Fixed

- `k` and other backward motions now skip blank separator lines correctly instead
  of snapping back to the current line.

## [0.1.0-alpha.6](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.5...v0.1.0-alpha.6) - 2026-12-03

### Added

- render SVG images and reserve provisional boxes ([#24](https://github.com/sjtwc/mdr/pull/24))

### Other

- point install instructions at 0.1.0-alpha.5 ([#22](https://github.com/sjtwc/mdr/pull/22))

## [0.1.0-alpha.5](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.4...v0.1.0-alpha.5) - 2026-12-02

### Added

- add Nvim-style navigation, search, TOC, and links ([#17](https://github.com/sjtwc/mdr/pull/17))

### Other

- point install instructions at 0.1.0-alpha.4 ([#15](https://github.com/sjtwc/mdr/pull/15))

### Added

- SVG support for local and remote images via `resvg`, with external resources
  disabled and rasterization capped by the configured pixel limit.
- Pending remote images reserve a compact provisional box instead of a single-line
  placeholder, reducing layout shift when the image arrives.
- Standalone image paragraphs, including linked badge images such as README
  badges, are normalized to block images so they render as graphics.
- Focus-line navigation with Nvim-style motions: `j`/`k`, `Ctrl-d`/`Ctrl-u`,
  `Ctrl-f`/`Ctrl-b`, `Ctrl-e`/`Ctrl-y`, `gg`/`G`, `H`/`M`/`L`, `zt`/`zz`/`zb`,
  `{`/`}`, and `]h`/`[h`.
- Multi-key command handling with a pending-key timeout and status hint (`gg`,
  `g?`, `gx`, `zt`, `zz`, `zb`, `]h`, `[h`, `]l`, `[l`).
- Incremental `/` and `?` search with smartcase, character-level match
  highlighting, `n`/`N`, wrap-around, and a prompt with match counts.
- TOC overlay (`t`), heading motions, link cycling (`Tab`/`Shift-Tab`), link
  opening (`Enter`/`o`/`gx`), and mouse click-to-focus/link.
- Jump history with `Ctrl-o`/`Ctrl-i`.
- Focus-line background highlighting and a gutter marker.

### Changed

- Help moved from `?` to `F1` and `g?`; `?` now searches backward.
- `Esc` clears search/selection or closes overlays instead of quitting.
- `Ctrl-d`/`Ctrl-u` and `Ctrl-f`/`Ctrl-b` replace the old `d`/`u` and `b` scroll
  aliases for Nvim fidelity.

### Fixed

- TUI redraws avoid the full-screen clear so Kitty graphics survive redraw and
  resize.

## [0.1.0-alpha.4](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.3...v0.1.0-alpha.4) - 2026-12-02

### Added

- add background remote images with cache and security limits ([#14](https://github.com/sjtwc/mdr/pull/14))
- use terminal cell metrics for image boxes ([#13](https://github.com/sjtwc/mdr/pull/13))
- add Kitty graphics, local images, and help overlay ([#11](https://github.com/sjtwc/mdr/pull/11))

### Added

- Local PNG/JPEG/WebP/GIF images rendered through the Kitty graphics protocol on
  Kitty and Ghostty, with captions as the fallback.
- Pure Kitty encoder for chunked PNG transmission, placement, cropping, and
  deletion, plus a session registry that removes offscreen placements.
- Image resolution relative to the document, decode and prescale, aspect-preserving
  cell boxes capped at 30 rows, and centered captions.
- Terminal cell pixel metrics from crossterm when available, with an 8×17 fallback.
- Remote HTTPS images fetched in a three-worker background pool, with a loading
  placeholder and anchored reflow when each image arrives.
- Disk cache under `$XDG_CACHE_HOME/mdr/remote` keyed by SHA-256 of the URL, with
  size-based pruning.
- Remote security defaults: HTTPS-only, `--allow-http` opt-in, content-type
  allowlist, timeout, redirect limit, response-size and pixel caps, and
  loopback/private-network blocking (`MDR_ALLOW_PRIVATE_NETWORK=1` to override).
- Help overlay (`?`), half-page scrolling (`d`/`u`), and a text-only images warning
  in the status bar.

### Changed

- Image layout now reserves graphics rows in the TUI; stream mode keeps captions.
- Resize reflow preserves the first visible line as a scroll anchor.
- TUI redraws clear text line-by-line instead of using `ESC[2J`, so Kitty images
  survive redraw and resize.
- Remote image bytes are validated by magic, tolerating mislabeled content types
  such as an `image/jpeg` response containing PNG data.

## [0.1.0-alpha.3](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.2...v0.1.0-alpha.3) - 2026-12-02

### Added

- add M1 document renderer and layout engine ([#8](https://github.com/sjtwc/mdr/pull/8))

### Added

- Document IR (`doc`) and layout engine (`layout`) separating parsing from
  terminal presentation.
- GFM tables with width allocation, cell wrapping, and alignment; task lists;
  callouts; footnotes; description lists; strikethrough; and autolinks.
- Book-like typography: 100-column cap centered on the terminal, H1 at 3x and
  H2/H3 at 2x through OSC 66, with styled fallbacks for H4–H6.
- Dark and light theme palettes with automatic detection, `--theme`, and
  `NO_COLOR` support.
- Syntax-highlighted code boxes via syntect, plus boxed tables and rules.
- OSC 8 clickable links and 24-bit color in styled output.
- `--text-sizing` and `MDR_TEXT_SIZING`; automatic OSC 66 on Kitty/Ghostty and
  automatic opt-out under tmux.
- Insta snapshot coverage for plain, styled, text-sized, and narrow layouts.

### Changed

- Stream and TUI rendering now share the document IR, layout engine, and painter.
- Plain output keeps heading markers and link targets; styled output uses escape
  sequences instead.

## [0.1.0-alpha.2](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.1...v0.1.0-alpha.2) - 2026-12-02

### Added

- M0 presentation contract: TUI by default on a TTY, stream mode for `--print`
  and pipes, and `/dev/tty` key input when stdin is piped.
- Scrollable TUI skeleton with `j`/`k`, arrows, page keys, `g`/`G`, mouse wheel,
  resize handling, and `q`/Esc/Ctrl-C exit.
- Plain and ANSI/OSC 8 styled stream rendering with control-character
  sanitization.
- TOML config loading and CLI overrides for width, theme, images, remote assets,
  Mermaid, watch, color, and config path.
- Terminal guard, panic hook, and SIGTERM/SIGHUP/SIGINT cleanup.
- Unit, CLI, and PTY tests, including piped-stdin TUI coverage.

### Other

- Add M0 TUI and stream skeleton ([#6](https://github.com/sjtwc/mdr/pull/6)).
- Document the live release pipeline ([#3](https://github.com/sjtwc/mdr/pull/3)).

## [0.1.0-alpha.1] - 2026-12-02

### Added

- Initial project scaffold: Cargo workspace metadata, lint configuration, local
  quality loop, and developer documentation.
- CI on Ubuntu, macOS arm64, and macOS Intel: formatting, clippy, nextest,
  doctests, rustdoc, cargo-deny, and dependency review.
- Weekly cargo-deny audit workflow.
- cargo-dist release pipeline with macOS/Linux artifacts, checksums, and
  build-provenance attestations.
- release-plz versioning, changelog, and crates.io publishing.

[Unreleased]: https://github.com/sjtwc/mdr/commits/main
[0.1.0-alpha.1]: https://github.com/sjtwc/mdr/releases/tag/v0.1.0-alpha.1
