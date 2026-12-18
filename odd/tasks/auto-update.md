# Auto-update

Release and update pipeline for the SQL Audit platform: tag-driven GitHub
Releases, then host and agent updates. Writers read this document until
`## Log`; everything after it is history.

## Specs

S1. A `vX.Y.Z` tag on the public repository `Luisgarmendia/sql-audit` publishes a
GitHub Release with exactly these assets for `X.Y.Z`:
`sqlaudit-platform-setup-X.Y.Z.exe`,
`sqlaudit-platform-setup-X.Y.Z.exe.sha256`,
`sqlaudit-platform-setup-X.Y.Z.manifest.json` and `latest.json`.

S2. `make release VERSION=X.Y.Z` produces the same artifacts locally in `dist/`
without contacting GitHub, and refuses to run when `VERSION` does not come from
the command line.

S3. `latest.json` has exactly these fields and values:
`{"version":"X.Y.Z","installer":"sqlaudit-platform-setup-X.Y.Z.exe","sha256":"<sha256 of the installer>","manifest":"sqlaudit-platform-setup-X.Y.Z.manifest.json"}`.
`sha256` equals the installer hash and the `installer`/`manifest` names are
assets published in the same release.

S4. The tag workflow fails closed: no release is published when a build fails,
when `latest.json` `version` differs from the tag without its `v` prefix, or
when the installer's sha256 differs from `latest.json` `sha256`.

S5. The workflow runs only for `v*` tags (never for pull requests or branches),
requests only `contents: write`, builds on `windows-latest`, and prefers
preinstalled toolchains and `gh` over third-party actions.

## Tasks

- T1 (S1-S5) writer, release workflow + `release` target + update descriptor, commit: b3e3331

## Log

L1 (user request, verbatim): "quiero que analicemos como podemos hacer que la app sea auto actualizable y que igual los agentes se puedan mandar a actualizar tenmos el repo publico en GITHUB como hacemos para que sea automatico"
L2 (user, verbatim): "ok analicemos lo que tenemos y dale"
L3 (decision): phased delivery. Phase 1 is T1 (tag-driven release pipeline,
unsigned `latest.json`). Signing needs a human-owned key and lands with the host
updater; then the agent pull-update.
L4 (incident, evidence: reflog): while T1 was in flight the worktree was switched to
`main` and `main` was fast-forwarded to `docs/architecture-docs` outside this session;
the T1 commit landed on `main` as b3e3331. Recovered: `feat/auto-update` now holds
b3e3331 and `main` was restored to `origin/main` (3f8016b).
