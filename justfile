# Synapse dev commands. Install `just` (pacman -S just), then run `just <recipe>`.

default:
    @just --list

# Run the desktop app in dev mode (hot reload for the UI)
app:
    cd ui && pnpm app

# Regenerate ui/src/bindings.ts from the Rust commands
bindings:
    cargo test -q -p synapse-desktop export_bindings

# Format, lint (warnings are errors) and test everything (Rust + UI)
ci: fmt-check lint test ui-check

# UI: TypeScript check + Vitest (unit tests + no-dead-buttons crawler)
ui-check:
    cd ui && pnpm typecheck && pnpm test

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

# Build/update the index: just index ~/Notes
index vault="fixtures/obsidian-compat":
    cargo run -q -p synapse-cli -- index "{{vault}}"

search vault +query:
    cargo run -q -p synapse-cli -- search "{{vault}}" {{query}}

tasks vault="fixtures/obsidian-compat":
    cargo run -q -p synapse-cli -- tasks "{{vault}}"
