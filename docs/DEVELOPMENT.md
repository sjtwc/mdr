# Development

## Prerequisites

- Rust stable from `rust-toolchain.toml`
- `just`
- `lefthook`
- `cargo-nextest`
- `cargo-deny`
- `cargo-insta`
- `actionlint` (optional, for workflow validation)

macOS:

```bash
brew install just lefthook cargo-nextest cargo-deny cargo-insta actionlint
```

Install the Git hooks once per clone:

```bash
lefthook install
```

## Common commands

```bash
just                 # list recipes
just check           # fmt check + clippy + nextest + doctests + cargo-deny
just fmt             # format
just lint            # clippy with -D warnings
just test            # nextest + doctests
just deny            # cargo-deny
just lint-actions    # actionlint for GitHub workflows
just run -- --help   # run the binary
just build           # release binary at target/release/mdr
just bench           # parse/layout/paint timings for a ~200 KB document
just doctor          # verify required tools are installed
```

`just check` is the same gate CI runs. Do not open a pull request with a failing
`just check`.

## Structure

See [ARCHITECTURE.md](ARCHITECTURE.md). Current modules:

- `src/cli.rs`, `src/config.rs`, `src/options.rs` — flags, TOML config, enums.
- `src/source.rs` — file/stdin input and mode selection.
- `src/doc/` — document IR and comrak AST normalization.
- `src/layout/` — wrapping, headings, lists, quotes, callouts, tables, code
  boxes, and parallel syntect highlighting.
- `src/render/` — ANSI, OSC 8, OSC 66, and plain/styled stream painting.
- `src/theme.rs` — dark/light palettes and automatic detection.
- `src/kitty/` — pure graphics encoder, environment probing, session registry.
- `src/image/` — local/remote image resolution, decode, SVG rasterization,
  Mermaid rendering, prescale, disk cache, and background fetching.
- `src/ui.rs` — focus line, Nvim keymap, search, TOC, contents sidebar, source
  view, select mode, links, reload, graphics placement, cleanup.
- `src/watch.rs` — poll-based file fingerprints and reload debounce.
- `src/term.rs` — raw mode, alternate screen, panic/signal cleanup.

## Testing

- Unit tests live next to the code.
- Snapshot tests use `insta` in `tests/snapshots.rs`; review with
  `cargo insta review`. Snapshots cover plain, styled, text-sized, and narrow
  layouts.
- PTY tests use `portable-pty` and live in `tests/pty.rs`; they cover scrolling,
  resize anchoring, signals, live reload, sidebar focus/jumps, source mode,
  select-mode mouse capture, graphics, search, and Mermaid.
- Real Kitty rendering is a manual check; CI has no terminal emulator.

Before touching the renderer or Kitty transport, read the invariants in
[ARCHITECTURE.md](ARCHITECTURE.md). In particular:

1. Do not put the document pane behind a cell-buffer TUI renderer.
2. Keep protocol encoding pure and unit-tested.
3. Restore terminal state on every exit path.
4. Do not use `panic = "abort"`.

## Benchmarks

`just bench` builds the optimized bench profile and runs
`benches/render.rs`. It generates a ~200 KB Markdown document and reports parse,
layout, and paint time for styled and plain output. Caches are warmed first, so
the numbers reflect steady-state layout rather than process startup.

For the v1 target, measure first paint through a PTY against the release binary:

```bash
just build
# run target/release/mdr on a ~200 KB document in a PTY and time until the
# alternate screen contains the first heading
```

The current synthetic worst case (766 code blocks) paints in roughly 50 ms on an
Apple-silicon laptop after the parallel-highlighting change; keep it under the
80 ms budget. `tests/pty.rs` also asserts that scrolling never retransmits an
image and that resize keeps the visible anchor.

## Logging

`mdr` must never write logs to stdout or stderr while the TUI is active. When
`MDR_LOG` is set, log to a file under the cache directory. Normal runs are silent
except for user-facing output.

## Configuration

Development uses the same config as release:

```text
~/.config/mdr/config.toml
~/.cache/mdr/
```

Layering is defaults → user config → project `.mdr.toml` → environment → CLI.
Use `MDR_CONFIG` or `--config` to point at a temporary config while testing, and
`--no-project-config` when a nearby `.mdr.toml` would interfere.

```bash
cargo run -- config init --config /tmp/mdr.toml
cargo run -- config show --config /tmp/mdr.toml
cargo run -- config validate --config /tmp/mdr.toml
```

Tests cover merge precedence, legacy `watch`, project discovery, clamping, and
unknown-key warnings. Unknown keys warn but do not prevent reading.

## Repository settings

`main` is protected with a strict CI gate:

- Pull requests are required; direct pushes and force pushes are disabled.
- Branches must be up to date with `main`.
- Required checks: Format, Clippy, Test (ubuntu-latest), Test (macos-26),
  Cargo deny, Docs, Dependency review, and Release plan.
- Linear history and squash merges only; branches are deleted after merge.
- Conversations must be resolved before merging.
- Administrators are subject to the same rules.

Secrets:

- `CARGO_REGISTRY_TOKEN` — crates.io publishing.
- `RELEASE_PLZ_TOKEN` — optional fine-grained PAT for release PRs; see the release
  process above.

macOS arm64 runners can occasionally fail to acquire capacity. Re-run the job rather
than weakening the required-check set.

## Release process

Release automation is live:

1. Conventional commits land on `main`.
2. `release-plz` opens a version/changelog PR.
3. Merging `release-plz release` publishes `mdr-cli` to crates.io and creates the
   `v{version}` tag.
4. The release workflow dispatches `dist`.
5. `dist` builds four targets, attaches tarballs, checksums, the shell installer,
   and build-provenance attestations to the GitHub Release.

Release PRs are batched on purpose. Do not merge them after every feature, docs,
test, or dependency change; merge when a milestone or a meaningful user-visible
batch is ready. Smaller commits ride along with the next batch.

Install docs use `cargo install mdr-cli` and the
`/releases/latest/download/mdr-cli-installer.sh` URL so a release does not need a
separate README bump PR. Keep prerelease versions out of the README unless they
are the only available release.

Use `release-plz set-version <version>` when the computed version is not the one
you want, including graduating a prerelease line to a stable release. Review the
resulting changelog before merging.

Configuration lives in `release-plz.toml` and `dist-workspace.toml`. The generated
release workflow is `.github/workflows/release.yml`; do not hand-edit it unless you
also update `dist-workspace.toml` and regenerate.

Manual recovery / retry:

```bash
gh workflow run release-plz-release.yml --ref main
```

`release-plz` only creates a tag and publishes the crate; `dist` owns the GitHub
Release. The release workflow is dispatched explicitly because tags pushed with
`GITHUB_TOKEN` do not trigger other workflows.

First-time prerequisites:

- `CARGO_REGISTRY_TOKEN` must be set as a repository secret.
- The crates.io account email must be verified, or `cargo publish` fails with a
  400 "verified email address is required" error.
- `RELEASE_PLZ_TOKEN` is recommended: a fine-grained personal access token with
  repository access to `sjtwc/mdr`, `Contents: Read and write`, and
  `Pull requests: Read and write`. Without it, release-plz falls back to
  `GITHUB_TOKEN`; the release PR is authored by `github-actions[bot]`, and its
  workflow runs require manual approval in the Actions UI.
- The repository setting "Allow GitHub Actions to create and approve pull requests"
  must be enabled when using the `GITHUB_TOKEN` fallback.

Test release mechanics with a pre-release version before relying on them. The
`v0.1.0-alpha.1` release exercised the full path: crates.io, four platform
artifacts, checksums, installer, and attestations.
