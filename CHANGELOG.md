# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-alpha.2](https://github.com/sjtwc/mdr/compare/v0.1.0-alpha.1...v0.1.0-alpha.2) - 2026-12-02

### Other

- document the live release pipeline ([#3](https://github.com/sjtwc/mdr/pull/3))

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
