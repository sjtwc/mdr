# Contributing to mdr

Thanks for helping make `mdr` better. The project is early, so small, focused
changes are especially welcome.

## Development setup

Prerequisites:

- Rust stable (see `rust-toolchain.toml`)
- [`just`](https://github.com/casey/just)
- [`lefthook`](https://github.com/evilmartians/lefthook)
- `cargo-nextest`
- `cargo-deny`
- `cargo-insta` (for snapshot review)

On macOS:

```bash
brew install just lefthook cargo-nextest cargo-deny cargo-insta
lefthook install
```

## Before opening a pull request

```bash
just check
```

This runs formatting, clippy, nextest, doctests, and cargo-deny. If you changed
rendering behavior, also run the viewer manually in Kitty or Ghostty and include a
screenshot or short recording in the PR.

## Commit style

Use [Conventional Commits](https://www.conventionalcommits.org/):

```
feat(render): add OSC 66 heading scaling
fix(input): restore raw mode after panic
docs: clarify remote image limits
chore(deps): update clap
```

## Pull requests

- Keep PRs focused; split unrelated changes.
- Add or update tests for behavior changes.
- Update `CHANGELOG.md` only when asked; release notes are generated from commits.
- By contributing, you agree that your contribution is licensed under the MIT
  license.

## Architecture

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before changing the renderer,
layout engine, or Kitty transport. Two rules are load-bearing:

1. Do not put the document pane behind a cell-buffer TUI renderer; OSC 66 and APC
   sequences must survive.
2. Keep protocol encoding pure and unit-tested, separate from placement policy.

## Code of conduct

Participation is governed by [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
