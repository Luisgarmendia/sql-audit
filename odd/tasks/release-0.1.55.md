# Release v0.1.55 and leave only main

Publish the bilingual ES/EN + sanitized history work as release v0.1.55 (tag-driven GitHub Release) and leave the repository with only the `main` branch.

## Specs
- S1 User request (verbatim): "Ok revisemos si podemos ya mandar a publicar y ya dejar solo main para tener todo al dia"
- S2 Repository state at start: `main` local was stale at v0.1.53 (`3889021`) and the rewritten `origin/main` had been pushed from that stale branch, so main lost v0.1.54; `feat/bilingual-en` (30 commits) and `docs/review-illustrations` (4 docs commits) descend from rewritten v0.1.54 (`04b5f98`, tag `v0.1.54` -> GitHub release published) and merge cleanly; every other branch tip is already an ancestor of `04b5f98`.
- S3 Integration on `main`: restore `main` to v0.1.54 (`04b5f98`), fast-forward with `feat/bilingual-en`, merge `docs/review-illustrations` (`--no-ff`); final tree has no employer token and all suites green.
- S4 Release v0.1.55 per `docs/operations/release.md`: `CHANGELOG.md` gets a strict-format Spanish `## [0.1.55] - 2026-12-25` section (user-facing, no commit hashes or internal names), copied to `control-plane/internal/update/CHANGELOG.md`, validated with `go run ./cmd/releasesign -changelog ../CHANGELOG.md -version 0.1.55`; `Makefile` `VERSION ?= 0.1.55`; commits mirror history (`docs: release notes for 0.1.55`, then `chore(release): bump version to 0.1.55`).
- S5 Publish: push `main` (fast-forward from stale origin/main), create annotated/lightweight tag `v0.1.55` as prior tags are, push the tag, watch the `Release` workflow (notes, windows, linux, publish) to success, confirm `gh release view v0.1.55` with the nine release assets; `ci-linux` on main green.
- S6 Branch cleanup: after the release succeeds, delete every local and remote branch except `main` (including `feat/bilingual-en`, `docs/review-illustrations`, `ci/lean-github-actions`, `feat/*`, `fix/*`); tags stay.

## Tasks
- T1 Restore main to v0.1.54 and merge both branches — done (d313ac4)
- T2 Release notes 0.1.55 + Makefile version bump — pending
- T3 Push main, tag v0.1.55, watch Release workflow and verify GitHub release — done (main 30c5c88; ci-linux green; tag v0.1.55; Release run 51859108365 success; gh release v0.1.55 with 9 assets)
- T4 Delete all branches except main (local + remote) — done (local: only main; remote: only main; 41 tags kept)

## Log
- L1 "Ok revisemos si podemos ya mandar a publicar y ya dejar solo main para tener todo al dia"
- L2 Inspection: remote main had regressed to rewritten v0.1.53 due to the history-scrub push script (local main was behind); v0.1.54 tag/GitHub release intact at 04b5f98; docs/review-illustrations only unmerged branch besides feat/bilingual-en; merge-tree clean for bilingual+docs; `gh` authenticated as Luisgarmendia; last releases used tag push -> Release workflow ~16 min.
- L3 T1 done: main = d313ac4 (v0.1.54 + bilingual-en + docs merge), 591 commits, clean tree, no employer token.
- L4 Release published: https://github.com/Luisgarmendia/sql-audit/releases/tag/v0.1.55 with 9 assets; branch cleanup done locally and remotely, only main remains (tags kept). A later request (web section missing/layout) continues separately.
