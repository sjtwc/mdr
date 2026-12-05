set shell := ["bash", "-uc"]

default:
    @just --list

doctor:
    @for t in cargo rustc just lefthook cargo-nextest cargo-deny cargo-insta; do \
        command -v "$t" >/dev/null || { echo "missing: $t"; exit 1; }; \
    done
    @echo "toolchain: $(rustc --version)"
    @echo "all required tools are available"

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all --check

lint:
    cargo clippy --all-targets --all-features -- -D warnings

test:
    cargo nextest run --all-features
    cargo test --doc --all-features

deny:
    cargo deny check

lint-actions:
    actionlint .github/workflows/*.yml

check: fmt-check lint test deny

run *args:
    cargo run --bin mdr -- {{args}}

build:
    cargo build --release --bin mdr

bench:
    cargo bench --bench render

clean:
    cargo clean
