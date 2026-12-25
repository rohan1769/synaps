#!/usr/bin/env bash
# Run a cargo command (test, clippy, build…) and, on failure, turn its errors and failing tests into
# GitHub annotations. Annotations show on a run's summary page, which (unlike job logs) is readable
# without signing in.
# Usage: scripts/cargo-annotated.sh test --workspace    |    scripts/cargo-annotated.sh clippy -- -D warnings
set -uo pipefail
export CARGO_TERM_COLOR=never  # plain lines, so the patterns below match
log=$(mktemp)
if cargo "$@" 2>&1 | tee "$log"; then
  exit 0
fi
# compiler and clippy errors: the message line plus the "--> file:line" line under it
grep -E -A3 "^error(\[E[0-9]+\])?:|^error: " "$log" | grep -E "^error|-->" | head -60 | sed 's/^/::error title=cargo '"$1"'::/'
# failing tests and panics, with the first lines after each panic (assertion values)
grep -E "^test .* FAILED$|^---- .* stdout ----$|signal|SIGSEGV|SIGKILL|SIGABRT|didn't exit successfully" "$log" \
  | tail -40 | sed 's/^/::error title=cargo '"$1"'::/'
grep -A6 "panicked at" "$log" | grep -vE "^--$|note: run with" | head -60 | sed 's/^/::error title=cargo '"$1"' (detail)::/'
exit 1
