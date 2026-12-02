# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-alpha.2](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.1...v0.1.0-alpha.2) - 2026-12-02

### Added

- add M0 TUI and stream skeleton ([#6](https://github.com/sjtwc/mdr/pull/6))

### Other

- document the live release pipeline ([#3](https://github.com/sjtwc/mdr/pull/3))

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
