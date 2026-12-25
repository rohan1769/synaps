#!/usr/bin/env bash
# Run a cargo command (test, clippy, build…) and, on failure, turn its errors and failing tests into
# GitHub annotations. Annotations show on a run's summary page, which (unlike job logs) is readable
# without signing in. GitHub keeps only 10 error annotations per step, so the most useful lines go
# first: compiler errors with their locations, then panics, then the last lines of output.
# Usage: scripts/cargo-annotated.sh test --workspace    |    scripts/cargo-annotated.sh clippy -- -D warnings
set -uo pipefail
export CARGO_TERM_COLOR=never  # plain lines, so the patterns below match
log=$(mktemp)
if cargo "$@" 2>&1 | tee "$log"; then
  exit 0
fi
{
  # "error[E0599]: message" followed by its "  --> file:line" on one annotation
  awk '/^error(\[E[0-9]+\])?: / && !/could not compile|test failed|target failed/ { msg=$0; next }
       msg && /-->/ { print msg " @" $0; msg=""; next }
       msg && /^$/ { print msg; msg="" }' "$log"
  # panics: "panicked at file:line:" plus the message line after it
  awk '/panicked at/ { p=$0; getline m; print p " " m }' "$log"
  grep -E "^error: (failed to run|linking with|could not find)|SIGSEGV|SIGKILL|SIGABRT|STATUS_" "$log"
} | awk '!seen[$0]++' | head -8 | sed 's/^/::error title=cargo '"$1"'::/'
tail -n 2 "$log" | sed 's/^/::error title=cargo '"$1"' (end of output)::/'
exit 1
