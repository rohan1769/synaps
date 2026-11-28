# Contributing

Synapse is currently a personal project. Ground rules (also enforced for AI-assisted work, see CLAUDE.md):

1. Follow the workflow: Explore → Research → Design → Validate → Implement → Test → Document.
2. Architectural changes need a new or superseding ADR in `docs/decisions/`.
3. Every vault-writing or sync code path needs fault-injection / property tests before merge.
4. No placeholder UI, no dead buttons.
5. Licence hygiene: check `docs/research/licensing-review.md`; never copy code from GPL/AGPL projects; `cargo deny` must pass.
6. Update docs and CHANGELOG in the same change as the behaviour.
