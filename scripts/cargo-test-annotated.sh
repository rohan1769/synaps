#!/usr/bin/env bash
# Run `cargo test` and, on failure, turn the failing tests and errors into GitHub annotations.
# Annotations show on a run's summary page, which (unlike job logs) is readable without signing in.
# Usage: scripts/cargo-test-annotated.sh [cargo test args...]
set -uo pipefail
log=$(mktemp)
if cargo test "$@" 2>&1 | tee "$log"; then
  exit 0
fi
grep -E "^test .* FAILED$|^---- .* stdout ----$|panicked at|^error(\[E[0-9]+\])?:|signal|SIGSEGV|SIGKILL|SIGABRT|didn't exit successfully|assertion" "$log" \
  | tail -40 | sed 's/^/::error title=cargo test::/'
# the first lines after each panic carry the assertion's left/right values
grep -A6 "panicked at" "$log" | grep -vE "^--$|note: run with" | head -60 | sed 's/^/::error title=cargo test (detail)::/'
exit 1
