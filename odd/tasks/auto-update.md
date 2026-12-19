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

S9. `controld` refreshes the update status on startup and at most once per hour
from `https://github.com/Luisgarmendia/sql-audit/releases/latest/download/latest.json`,
fetching `latest.json` and `latest.json.sig` and verifying the signature with the
embedded release key before parsing. A fetch, signature or parse error never
offers an update.

S10. `GET /api/update` (same auth as the other `/api` read endpoints) returns 200
with exactly these fields:
`{"current_version":"<version.Current()>","latest_version":"<verified version or empty>","update_available":<bool>,"checked_at":"<RFC3339 UTC or empty>","error":"<short reason or empty>"}`.
It never includes key material, the signature or descriptor bytes.

S11. `update_available` is true only when `latest_version` is strictly newer than
`current_version` (semver comparison); equal, older or unparsable versions are
never update-available, and `dev` on either side never is. The existing
`UpdateAvailable` behavior used by the agents API stays unchanged.

S12. The desktop console shows the update status from `GET /api/update` where it
already shows host information: always `current_version`; when `update_available`
is true, the `latest_version` with a note that the update is applied manually for
now; when `error` is non-empty, that short reason and never an available update.
It shows the `checked_at` of the last check and a "Check now" action re-fetches.

S13. `POST /api/update/apply` (same auth as the other mutating `/api` endpoints)
returns 202 with `{"target_version":"X.Y.Z","status":"applying"}` when the cached
status offers an update and its installer was downloaded and verified; otherwise it
returns 409 with `{"error":"no update available"}`. It never starts an installer
that does not match the signed `latest.json` sha256.

S14. The apply downloads the `installer` named by `latest.json` from the descriptor
URL's directory into a staging directory under the host data directory, verifies
its sha256 against the verified descriptor, and launches it detached with
`/quiet`; the HTTP response is written before the installer can stop `controld`,
and at most one apply runs at a time (a concurrent request is 409). The staged
installer is kept for a manual rollback.

S15. The desktop update block offers "Actualizar" exactly when an update is
available; it asks for confirmation (the host restarts), calls the apply endpoint,
and shows the target version while applying or the short error reason on failure.

S16. `docs/operations/release.md` documents the apply, the host restart and the
rollback: run the previous version's installer from the GitHub releases page.

S17. `proto/audit/v1` gains additive RPCs on the agent-facing service:
`GetAgentUpdateInfo` (unary) returning `available`, `version`, `sha256`, `size`, and
`DownloadAgentUpdate` (server-streaming) returning the binary in chunks. Existing
messages and field numbers are unchanged and `buf lint` passes.

S18. `controld` serves the agent binary placed by the host installer
(`<data-dir>/agent-bin/agent-bin.exe`, with an executable-adjacent `agent-bin/`
fallback for portable layouts), reporting `version.Current()` as its version and the
sha256 of the served bytes. A missing or unreadable file is a clear gRPC
`Unavailable` error naming the path, never an empty success.

S19. No chunk exceeds 1 MiB; the concatenated chunks equal the file exactly (a
test compares length and sha256 against the info response).

S20. The new RPCs use the existing agent mTLS authentication, add no inbound port
or credential, and are documented in `docs/api/`.

S21. The agent side is out of scope: `agent/` does not change in this task.

S22. The agent asks `GetAgentUpdateInfo` on startup and at most once per hour, and
calls `DownloadAgentUpdate` only when the served version is strictly newer than
its own (the `StrictlyNewer` rules; `dev` never updates).

S23. The agent writes the streamed binary to a staging file under its data
directory, verifies the exact size and sha256 from the info response, and only then
renames it to a staged name. A truncated stream, a size or sha mismatch, or an I/O
error removes the partial file and leaves the running installation untouched.

S24. This task never replaces the running binary, the configuration or the disk
buffer; failures are logged with their cause and retried at the next interval.

S25. `HeartbeatResponse` gains an additive string field `apply_update_version`.
Existing fields and numbers are unchanged, `buf lint` passes, and the control plane
keeps returning it empty in this task.

S26. When a heartbeat response names a version equal to the staged binary's
version, the agent re-verifies the staged file's size and sha256, then applies it:
it stops collection and reporting through the normal shutdown path (an in-flight
flush completes, an in-flight download is cancelled, the disk buffer is never
discarded), copies the running `agent-bin.exe` to `agent-bin.exe.previous` and
checks the copy's digest, writes `agent-update/pending.json`
`{"from":"<old version>","to":"<new version>","attempts":0}`, renames
`agent-bin.exe` to `agent-bin.exe.replaced`, moves the staged file to
`agent-bin.exe` and exits with a non-zero service exit code so the configured
service recovery restarts it. Any other named version, or a failed re-verification,
applies nothing and is logged. It never calls `remove_existing_service` or
re-registers the service.

S27. If a step of the swap fails, the agent tries every restore fallback (rename
`.replaced` back, copy `.replaced`, copy `.previous`); once the original
`agent-bin.exe` is back it removes `pending.json` and keeps running the current
version. If every fallback fails, `pending.json` is kept and the exact file state is
logged.

S28. On startup with `pending.json` present and the running version equal to its
`to`, the agent increments `attempts` before connecting. The first successful
heartbeat confirms the update: `pending.json` is removed and
`agent-bin.exe.previous` is kept for a manual rollback.

S29. Rollback: when `attempts` exceeds 3, or 10 minutes pass after start without a
successful heartbeat while unconfirmed, the agent records the rejected version in
`agent-update/rejected.json`, stages a copy of `agent-bin.exe.previous`, renames the
running binary to `agent-bin.exe.failed`, moves the staged copy to `agent-bin.exe`,
removes `pending.json` and exits non-zero so recovery restarts the previous binary.
When the copy cannot be made it moves `.previous` itself (a runnable binary wins
over keeping the manual rollback copy). If every fallback fails, `pending.json` is
kept and the exact file state is logged.

S30. A version listed in `rejected.json` is never staged or applied again; a newer
version is.

S31. Tests drive the apply, failed-swap restore, confirmation and rollback logic
through injectable file operations and exit in a temp directory; no test stops or
starts a real service or replaces a real executable.

S32. `docs/operations/` documents the agent apply, the restart through service
recovery (about 60 s, logged as a service failure exit), confirmation, automatic
rollback and the manual rollback with `agent-bin.exe.previous`.

S33. `POST /api/agents/{id}/update` (admin, same auth as other mutating `/api`
endpoints; `{id}` is the identifier the agents API already uses) sets that agent's
update target to `version.Current()` and returns 202
`{"agent_id":"<id>","target_version":"<version>"}`; an unknown agent is 404, and an
agent whose reported version is not strictly older is 409
`{"error":"agent is up to date"}`. `DELETE /api/agents/{id}/update` clears the
target and returns 204.

S34. The target is persisted through an additive schema change only (no existing
column or row is rewritten) and survives a `controld` restart.

S35. On heartbeat, `HeartbeatResponse.apply_update_version` is the agent's target
when its reported `agent_version` is strictly older than the target, and empty
otherwise. A heartbeat reporting a version equal to or newer than the target clears
the target.

S36. `GET /api/agents` items gain an additive `update_target` string (empty when
none); existing fields, including `latest_version` and `update_available`, are
unchanged.

S37. The desktop agents view offers "Actualizar agente" for an agent with
`update_available`, asks for confirmation (the agent restarts), calls the endpoint,
shows the pending target while set, and shows the short error reason on failure.

S38. `docs/api/` documents both endpoints, `update_target`, and
`HeartbeatResponse.apply_update_version` (replacing the statements that
`HeartbeatResponse` is empty).

S39. The host update installer download is bounded: no progress for 60 seconds,
or more than 10 minutes in total, fails the apply with that cause, releases the
single-apply lock and removes the staging directory, so the next apply can start.

S40. `.github/workflows/release.yml` uses the `actions/checkout` and
`actions/setup-go` major versions that run on Node 24, with no other change to the
workflow's behavior.

S41. When the descriptor URL answers 404 (the latest release publishes no
`latest.json`), `GET /api/update` reports `error` as
`"no update descriptor published"` and offers no update; the desktop shows that
reason in the muted color instead of the error color. Every other error keeps the
error color.

S42. Before staging a download and again before applying, the agent runs the
binary with `--version` (bounded by a timeout) and proceeds only when the reported
version equals the announced version. A mismatch, timeout or failure stages and
applies nothing, records the announced version in `rejected.json`, removes the
downloaded file and is logged with both versions.

S43. On startup with `pending.json` whose `from` equals the running version and
whose `to` differs from it (the swap put back a binary of the old version), the
agent records `to` in `rejected.json`, removes `pending.json` and keeps running. It
never loops on that version again.

S44. `GetAgentUpdateInfo` reports the version of the served file itself, obtained
by running it with `--version` (bounded by a timeout) and cached per file size,
modification time and sha256, never `version.Current()`. When the version cannot be
obtained, `available` is false and the reason is logged. The served path is resolved
to an absolute path at startup and logged. This replaces S18's version source.

S45. `POST /api/agents/{id}/update` targets the served file's version (S44) instead
of `version.Current()`; when the served version is unknown or not strictly newer
than the agent's, it answers 409 `{"error":"agent is up to date"}`. A heartbeat
never sends `apply_update_version` for a version other than the currently served
one.

S46. When upgrading, after terminating a running process the host installer waits
until it has exited (at most 30 s) before copying, and a copy that fails with a
sharing violation (os error 32) is retried with backoff for at most 30 s.

S47. If a destination is still locked after the retries, the installer renames it
aside to `<name>.old` and copies the new file into place; leftover `*.old` files
are removed at the next install.

S48. The upgrade is all or nothing: every payload file (controld, desktop,
agent-bin) is first copied to a temporary name next to its destination and its
sha256 checked against the payload, before any destination is replaced. If any
replacement fails, the files already replaced are restored, the previous service
is started again, and the result line names the file that failed and why.

S49. `GET /api/update` gains an additive `last_apply` object
`{"result":"ok"|"failed","at":"<RFC3339 UTC>","error":"<short reason>"}` taken
from the last result recorded by the host installer, omitted when there is none.
S10's five fields are unchanged. The desktop shows a failed last apply in the
error color with its reason, next to the update block.

## Tasks

- T1 (S1-S5) writer, release workflow + `release` target + update descriptor, commit: b3e3331
- T2 (S1, S6-S8) writer, ed25519 signing in CI + Go verifier, commit: b073c0a
- T3 (S9-S11) writer, host update check + `/api/update`, commit: 5574b10
- T4 (S12) writer, desktop update status, commit: f6aba3b
- T5 (S13-S16) writer, apply the host update from the API and the desktop, commit: b6a876e
- T6 (S17-S21) writer, serve the agent update over gRPC, commit: 1927c90
- T7 (S22-S24) writer, agent fetches and stages its update, commit: 7fd6031
- T8 (S25-S32) writer, agent applies the staged update with confirmation and rollback, commit: 6a3f863 + fix 3a7298b + docs 5320d0a
- T9 (S33-S38) writer, operator target per agent in the control plane and desktop, commit: eeb656b
- T10 (S39-S41) writer, 0.1.20 follow-ups: bounded installer download, Node 24 actions, neutral 404, commit: eec6865 (released 0.1.20, PR #2)
- T11a (S42-S43) writer, agent verifies the binary version and never loops, commit: d01dfc4
- T11b (S44-S45) writer, control plane announces the served file's real version, commit: 5d9acc0
- T11c (S46-S48) writer, host installer upgrade waits, retries and is all or nothing, commit: d83f002 + fixes acdb6f0, 6645f48
- T11d (S49) writer, last apply result in /api/update and the desktop, commit: 4e2e74f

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
L8 (user, verbatim): "si dale con la actualizacion" -> T3 authorized. Decision: update
mode is notify by default and auto configurable; this slice is check + status only.
Applying the installer (backup, `/quiet`, rollback), the desktop surface and agent
pull-update follow.
L9 (verifier, T3 accepted): S9-S11 met; advisories: the `Run` goroutine is cancelled
but not joined, and `ParseEnvelope` leniency stays as in L7. Race detector
unavailable (no cgo/gcc): race safety rests on the mutex review and concurrent
probes. Slice: T3 = 5574b10, 966 authored lines; split at publish time.
L10 (T4 accepted): desktop update status committed f6aba3b, 250 authored lines.
Risk: none (UI only; state logic unit tested, the GPUI layout is not). No
independent verifier for this slice; `cargo test` (328+42+57) and clippy are green.
L11 (verifier, T5 accepted): S13-S16 met; advisories: the Windows detached
launcher is compile-checked only (the real installer is never run here), the
production Applier.Client is nil so http.DefaultClient has no timeout and a
stalled download holds the apply lock until the request context ends, and GET
can offer while apply 409s if a release names an invalid installer. `/quiet`
keeps data and configuration but re-registers the service with default
parameters for non-default installs. Follow-ups before agent updates: applier
client timeout and installer-parameter preservation.
L12 (user choice), verbatim: "Agentes ahora". Decision: agents get their update
from the control plane they report to (not GitHub), so isolated DB servers work and
the existing mTLS trust is reused. Split: T6 serves it (proto + Go), T7 fetches and
verifies it in the agent, T8 applies it with the operator trigger and rollout
safety (drain before restart).
L13 (T6 accepted): the generated pb files under control-plane/internal/pb are
tracked (unlike internal/gen) and were regenerated as part of the change; S18 was
reworded to the real installer layout. Risk: none (additive contract, existing
mTLS auth, exact-reassembly tests), no independent verifier. Slice: T6 = 1927c90,
829 authored lines.
L14 (T7 accepted): the first T7 pass hand-rolled SHA-256 because Cargo.lock was
outside the handoff surfaces; its padding bug hung the test run. Replaced with
`ring::digest` (already locked via rustls; lock gains one dependency edge, no new
package) before commit. Verifier: S22-S24 met; Rust `strictly_newer` matches Go
`StrictlyNewer` on 51/51 cases; staged names are constants (no traversal); writes are
bounded by the announced size. Advisories: the I/O-error and stream-idle paths are
verified by reading only; shutdown waits for an in-flight check (bounded by the
connect/request timeouts and a 60 s idle per chunk); the expected sha256 must be
lowercase. Slice: T7 = 7fd6031, 1002 authored lines.
L15 (explorer evidence + decision): service `SqlAuditPlatformAgent` runs as
LocalSystem (inferred from `sc create` without `obj=`) with recovery set to restart
after 60 s, also on non-crash failures (`platform_windows.rs:147-162`); `install`
deletes and recreates the service, so it is not used for updates. The disk buffer is
fsynced and survives stop/start, and the control plane dedups by `sequence_no`, so
no drain beyond the normal shutdown is needed. The agent self-swaps by renaming
its running executable (allowed on Windows) and exits non-zero so recovery restarts
the new binary; this avoids a helper process and the 30 s stop wait. Agents only
pull today, so the operator signal is an additive `HeartbeatResponse` field. T8 is
the agent side (dormant until T9 sets the field); T9 is the control-plane target,
API and desktop.
L16 (user choice): "Esperar T8 + T9 (recomendado)". 0.1.19 ships only after T8
and T9, so hosts and agents on 0.1.18 need a single manual install; automatic
updates start with 0.1.20. Release steps after T9: PR to main, bump VERSION to
0.1.19, tag v0.1.19 (first real run of the release workflow).
L17 (T8 verifier on 6a3f863): restore paths could leave no agent-bin.exe (P1-P3,
P6), a failed swap deleted the old .previous, pending.json was written after the
swap, and a failed confirm removal re-armed the rollback timeout. Fixed in 3a7298b
(verified .previous copy and pending.json before the swap, every restore fallback
tried, rollback staged first, sticky confirmation). Remaining documented window: a
crash between the two swap renames leaves no agent-bin.exe; recovery is manual.
L18 (T9 accepted, eeb656b): S33-S38 met. Probes: viewer 403, unauthenticated 401,
caller-supplied target ignored, migration 0014 leaves existing rows and the other
schema objects byte-identical, a heartbeat cannot touch another agent's target.
Notes: a heartbeat reporting `dev` clears a pending target; DELETE of an unknown
agent is 204; the mTLS identity branch and the GUI were read, not run.
L19 (T8 re-verification of 3a7298b): P1-P4, P6, confirm and is_rejected closed by
fault-injection probes; 192 tests pass. Blockers were documentation only: S26/S27/S29
still described the pre-fix sequence (updated here to the implemented copy-first
design), and docs/operations/agent-update.md omitted the rollback crash window, the
all-fallbacks-failed rollback state, the `.previous` move fallback and that
`pending.json` stays on failure. Accepted: the failed binary may run up to 3 more
starts after a failed rollback (bounded by the attempt limit); the service exit code
is read from code, not observed on a real service.
L20 (user choice, verbatim): "Un PR, revisión por commits (recomendado)". Full suite
green before the push (go vet/test, buf lint, agent and desktop test/clippy/fmt; no
key file ever committed). Opened PR #1
(https://github.com/Luisgarmendia/sql-audit/pull/1), 26 commits. Remaining after
review: merge, bump VERSION to 0.1.19, tag v0.1.19.
L21 (release): PR #1 merged as 9f7c081 (bump e4ba6e3); tag v0.1.19 ran release.yml
successfully (run 50345749013) and published v0.1.19 as Latest with the 5 assets;
the public latest.json.sig verifies against the embedded key and the published
installer sha256 matches latest.json. The CI build is not byte-identical to a local
build of the same commit.
L22 (user, verbatim): "todo funciona correctamente ahora probemos hacer un cambio
para poder ver el flujo corecto". Decision: 0.1.20 ships the recorded follow-ups
(T10) and exercises the full flow: host offered and applied from the desktop, then
an agent targeted and updated.
L23 (field evidence, 0.1.20 on the user's host): the host updated itself through
the desktop (controld.exe sha matches the 0.1.20 manifest) but sql-audit-desktop.exe
stayed the 0.1.19 file, and `<data-dir>\agent-bin\agent-bin.exe` is missing. The
agent was targeted and looped every ~90 s: controld announced version.Current()
(0.1.20) for an 8,310,784-byte binary that is a 0.1.19 build; after the swap the
agent ran 0.1.19 with pending.json to 0.1.20, so it neither confirmed nor rolled
back, and the persisted target re-triggered the apply. Root causes: S18 sourced the
version from controld instead of the served bytes (spec error), the agent never
checked the staged binary's version, and a mismatched pending.json was ignored.
Mitigation given to the user: rejected.json with 0.1.20 and removal of pending.json.
The source of the served file and the partial host upgrade await the host's
controld and platform-setup logs.
L24 (field evidence, platform-setup.log): the served file was
`C:\ProgramData\SQL Audit Platform\platform\agent-bin\agent-bin.exe` (8,310,784 bytes,
11:27:45, left by the 0.1.19 install). The 0.1.20 upgrade ran
`taskkill /IM sql-audit-desktop.exe /F` (SUCCESS) and in the same second copied
controld, then failed copying sql-audit-desktop.exe with os error 32 (file still in
use by the exiting process) and stopped: agent-bin was never replaced and
`result: failed` was visible only in that log. Fixes: T11c (wait, retry, rename
aside, all or nothing) and T11d (surface the last apply result).
L25 (verification): T11a/T11b verified (S42-S45 met; the L23 loop reproduced at the
baseline and blocked at HEAD). T11c needed two correction rounds: running
executables return os error 5 (now transient like 32), a failed placement or
rollback could strand files under .old/.bak, a double-fault rollback left the
destination missing with wrong wording, and the retry budget slept 31.1 s. All
fixed with reproducing tests (71 installer tests pass). The first T11c pass
hand-rolled SHA-256 again (Cargo.toml/lock outside the surfaces); replaced with
`ring` before commit. Advisories: a failed --version probe is not negatively
cached; the heartbeat hashes the served binary (~12 ms) while a target is set; a
half-written restore copy is still described as the new version. Hosts on 0.1.20
upgrade with the 0.1.20 installer, so close the desktop before applying 0.1.21.
L26 (field result, 0.1.21): the user's host updated 0.1.20 -> 0.1.21 from the desktop
in one pass (footer v0.1.21, no failed last_apply). The agent, targeted at 0.1.21
through POST /api/agents/{id}/update, staged the real 0.1.21 after a restart,
swapped once, was restarted by service recovery after 60 s and confirmed on the
first heartbeat (`agent update confirmed by a successful heartbeat
version=0.1.21`); 753 buffered events were delivered after the restart, none
rejected. End-to-end flow confirmed on real Windows. Follow-ups found during the
test (T12): the agent only stages at startup and hourly, so an operator trigger
waits up to an hour (stage immediately when apply_update_version names a newer
version); a stale stored target (0.1.20) hides the desktop "Actualizar agente"
button (show it as stale and allow re-targeting); a failed --version probe is not
negatively cached.
