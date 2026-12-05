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

# Multi-device sync simulation (fake Drive, faults, crashes): just sync-sim 0 5000
sync-sim seed="0" seeds="1000" *flags="":
    cargo run -q --release -p synapse-cli -- sync-sim --seed {{seed}} --seeds {{seeds}} {{flags}}

# Graph benchmarks on synthetic 1k/5k/20k vaults (results: <dir>/ui-bench.md + console).
# Vaults are kept in <dir> for reuse; open one in the app to read the graph's FPS meter.
# Their indexes live in ~/.local/share/synapse/vaults/ like any other vault's.
bench-graph dir="~/.cache/synapse-bench" sizes="1000 5000 20000":
    #!/usr/bin/env bash
    set -euo pipefail
    dir=$(eval echo "{{dir}}")
    mkdir -p "$dir"
    cargo build -q --release -p synapse-cli
    for n in {{sizes}}; do
      [ -d "$dir/v$n" ] || ./target/release/synapse gen-vault "$dir/v$n" --notes "$n"
      ./target/release/synapse index "$dir/v$n" --init | grep "^Indexed" || true
      ./target/release/synapse graph "$dir/v$n" --json "$dir/g$n.json"
    done
    cd ui && GRAPH_BENCH_DIR="$dir" GRAPH_BENCH_SIZES="$(echo {{sizes}} | tr ' ' ',')" pnpm -s bench:graph
    cat "$dir/ui-bench.md"
