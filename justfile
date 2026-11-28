# Synapse dev commands. Install `just` (pacman -S just), then run `just <recipe>`.

default:
    @just --list

# Format, lint (warnings are errors) and test everything
ci: fmt-check lint test

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

# Review pending insta snapshot changes
snapshots:
    cargo insta review

# Scan a vault: just scan ~/Notes
scan vault="fixtures/obsidian-compat":
    cargo run -q -p synapse-cli -- scan "{{vault}}"

backlinks vault note:
    cargo run -q -p synapse-cli -- backlinks "{{vault}}" "{{note}}"
