# Testing Strategy

> Status: **M0 draft for approval**

## 1. Principles
- **Data safety tests come first.** Any code path that writes to the vault or syncs has fault-injection tests before it ships.
- The core is in Tauri-free crates, so **most behaviour is tested headlessly** in Rust (fast, deterministic).
- Invariants are tested as **properties** (proptest), not just examples.
- Each milestone's quality gates (below) are executable tests or scripted manual checks recorded in the milestone report.

## 2. Test pyramid

| Layer | Tools | What |
|---|---|---|
| Rust unit | `cargo nextest`, `insta` snapshots, `proptest` | Markdown parsing (frontmatter round-trip, links, tasks, chunking), ID derivation, path confinement, secret redaction |
| Rust integration | nextest + temp dirs + fixture vaults | Indexer end-to-end, rebuild equivalence, watcher + reconciler, job queue crash/resume, migrations |
| Sync simulation | Fake `RemoteProvider` + deterministic scheduler + fault injection (`synapse-sync::testkit`, `synapse sync-sim`) | Convergence, no-lost-writes, conflict handling, interrupted sync, rename/delete races, case collisions. 530 seeds per `cargo test`; run thousands with `just sync-sim 0 5000`. See `docs/architecture/sync-engine-plan.md` |
| Drive provider | Pure mapping/audit unit tests; HTTP retry/refresh against a scripted local server; **opt-in live tests on real Drive** (`#[ignore]`, need `synapse drive login`; each test trashes its own folder) | PKCE, error mapping, emulated CAS on the real API (stale write refused, trash keeps rev, trashed files refuse writes), two-device sync through real Drive. See `docs/architecture/drive-provider.md` |
| Qdrant integration | Real Qdrant (Docker in CI, sidecar locally) | Idempotent upserts, stale-point deletion, collection switch, loopback-only binding |
| AI | Recorded fixtures (VCR-style) + a mock provider; a few live smoke tests behind a flag | Context assembly, citation mapping, suggestion-only writes, injection fixtures |
| Retrieval eval | `synapse-cli eval` over labelled query sets | P@K, R@K, MRR, nDCG, latency, index time, storage, cost |
| Frontend unit | Vitest + Testing Library | Components, stores, editor extensions (CM6 state tests) |
| Parser conformance | Shared JSON fixtures run by insta (Rust) and Vitest (TS) | comrak vs Lezer agreement on links, tasks, headings, block IDs |
| E2E | Playwright against the UI with mocked IPC (all OS); tauri-driver + WebdriverIO on Linux/Windows | Every route reachable, every visible control works ("no dead buttons" crawler), core journeys |
| Performance | criterion benches + scripted large-vault fixtures (1k/10k/50k notes) | NFR targets in the PRD |
| Security | cargo-audit, cargo-deny (licences), pnpm audit, adversarial fixtures | See security-architecture §3 |

## 3. Fixture vaults (`fixtures/`)
- `minimal/`: a handful of notes of each type.
- `obsidian-compat/`: real-world Obsidian syntax (callouts, embeds, block refs, Tasks emoji, Dataview fields, odd YAML).
- `para-demo/`: a realistic synthetic second brain (projects, decisions, dailies over 6 months), also used for the retrieval eval.
- `nasty/`: unicode/RTL names, case collisions, huge notes, empty files, invalid YAML, symlinks, CRLF, BOM, illegal-on-Windows names.
- `generated-N/`: script-generated vaults for performance tests.

## 4. Key invariants (property-tested)
1. `parse(write(parse(x))) == parse(x)`, and frontmatter edits preserve unknown keys and comments.
2. Rebuild from scratch ≡ incremental indexing after any sequence of edits.
3. Indexing is idempotent (no duplicate rows/points).
4. Sync: for any interleaving of local edits, remote edits and failures, after quiescence both replicas converge **and every written version is either present or preserved as a conflict copy/history**.
5. No AI code path can write to the vault without an approval event.

## 5. "No dead UI" gate
**Implemented (M2 wk 1):** `ui/src/test/crawler.test.tsx` renders each screen against an in-memory fake backend and clicks every enabled button on a fresh app instance, failing on thrown errors, console errors, unhandled rejections, or a click that changes neither the DOM nor calls the backend. Buttons for the already-current state carry `aria-pressed`/`aria-current` and are skipped; only buttons inside an open dialog are clicked. Verified to catch a planted dead button. Controls for unfinished features must not be rendered at all. A Playwright/tauri-driver E2E layer against the real app remains planned.

## 6. CI
GitHub Actions (or local `just ci` until a remote exists): fmt + clippy (deny warnings) → nextest → vitest → conformance → Qdrant integration (Docker) → E2E (Linux) → build matrix (Linux/Windows/macOS) on tags.
