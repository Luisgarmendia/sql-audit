# Auto-update

Release and update pipeline for the SQL Audit platform: tag-driven GitHub
Releases, then host and agent updates. Writers read this document until
`## Log`; everything after it is history.

## Specs

S1. A `vX.Y.Z` tag on the public repository `Luisgarmendia/sql-audit` publishes a
GitHub Release with exactly these assets for `X.Y.Z`:
`sqlaudit-platform-setup-X.Y.Z.exe`,
`sqlaudit-platform-setup-X.Y.Z.exe.sha256`,
`sqlaudit-platform-setup-X.Y.Z.manifest.json`, `latest.json` and
`latest.json.sig`.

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

S6. `latest.json.sig` is the compact JSON
`{"key_id":"sqlaudit-update-23ef580e","signature":"<base64 of the 64-byte ed25519 signature>"}`
and the signature covers the exact UTF-8 bytes of the published `latest.json`.

S7. A client verifies `latest.json.sig` against the embedded release public key
before parsing `latest.json`: a missing, malformed, unknown-`key_id` or invalid
signature is rejected, never partially accepted. The Go verifier is
`control-plane/internal/update`, the release public key is a compile-time
constant there, and a test asserts that the sha256 of its SPKI encoding starts
with the `key_id` hex.

S8. The release workflow signs inside the `release` environment using the
`SQLAUDIT_UPDATE_SIGNING_KEY` secret and fails closed when it is missing or
invalid; it verifies the produced signature before publishing.

## Tasks

- T1 (S1-S5) writer, release workflow + `release` target + update descriptor, commit: b3e3331
- T2 (S1, S6-S8) writer, ed25519 signing in CI + Go verifier, commit: pending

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
L5 (evidence + decision): the release ed25519 public key was provided by the user
(SPKI sha256 23ef580ea40fdf0648fd4f65250093eaf5ccf0963e1bb10ef1530ce08eb58ebd); the
private key lives only in the `release` environment secret
`SQLAUDIT_UPDATE_SIGNING_KEY`. S1 is extended to a fifth asset and the signature is
detached in `latest.json.sig` over the exact `latest.json` bytes, so verification
needs no JSON canonicalization.
L6 (slice): T2 shipped as the single work unit b073c0a, 704 authored lines
(update package + signer + workflow + docs, tests alongside). Kept as one commit
because it is one trust contract; split at publish time if the review prefers.
L7 (verifier advisories, T2 accepted): ParseEnvelope tolerates unknown fields and
duplicate keys (Go keeps the last key_id). Nothing bypasses key_id or signature
checks today, but a Rust client must not disagree on duplicate keys: T3 specs strict
envelope parsing in both languages.
