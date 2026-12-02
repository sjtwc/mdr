# Development

## Prerequisites

- Rust stable from `rust-toolchain.toml`
- `just`
- `lefthook`
- `cargo-nextest`
- `cargo-deny`
- `cargo-insta`

macOS:

```bash
brew install just lefthook cargo-nextest cargo-deny cargo-insta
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
just run -- --help   # run the binary
just build           # release binary at target/release/mdr
just doctor          # verify required tools are installed
```

`just check` is the same gate CI runs. Do not open a pull request with a failing
`just check`.

## Structure

See [ARCHITECTURE.md](ARCHITECTURE.md). The short version:

- `src/doc` parses Markdown into a document IR.
- `src/layout` measures text and reserves graphic boxes.
- `src/render` paints either a screen viewport or a stdout stream.
- `src/kitty` owns the graphics protocol encoder and placement policy.
- `src/image` resolves, decodes, caches, and fetches images.
- `src/ui` owns the TUI event loop, scroll, search, TOC, links, and cleanup.

## Testing

- Unit tests live next to the code.
- Snapshot tests use `insta`; review with `cargo insta review`.
- PTY tests use `portable-pty` and live under `tests/pty`.
- Real Kitty rendering is a manual check; CI has no terminal emulator.

Before touching the renderer or Kitty transport, read the invariants in
[ARCHITECTURE.md](ARCHITECTURE.md). In particular:

1. Do not put the document pane behind a cell-buffer TUI renderer.
2. Keep protocol encoding pure and unit-tested.
3. Restore terminal state on every exit path.
4. Do not use `panic = "abort"`.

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

Use `MDR_CONFIG` to point at a temporary config while testing.

## Release process

Release automation is added in the next checkpoint. The intended flow is:

1. Conventional commits land on `main`.
2. `release-plz` opens a version/changelog PR.
3. Merging creates the tag and GitHub Release.
4. `dist` attaches macOS and Linux binaries, checksums, and attestations.
5. The crate is published to crates.io as `mdr-cli`; the binary is `mdr`.

Test the pipeline with a pre-release tag before relying on it.
