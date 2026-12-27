---
title: Release procedure
owner: TBD
sources:
  - .github/workflows/release.yml
  - control-plane/cmd/releasesign/main.go
  - control-plane/cmd/packhost/main.go
  - control-plane/internal/update/check.go
  - control-plane/internal/update/apply.go
verified: db5df24
status: current
---

# Release procedure

Releases are tag-driven. Pushing a `vX.Y.Z` tag to the public repository
`Luisgarmendia/sql-audit` runs `.github/workflows/release.yml`, which builds the
Windows host installer and the Linux tarballs and publishes one GitHub Release.

## Artifacts

For version `X.Y.Z` a release contains exactly nine assets:

- `sqlaudit-platform-setup-X.Y.Z.exe` - the Windows host installer
- `sqlaudit-platform-setup-X.Y.Z.exe.sha256` - `sha256sum`-compatible checksum
- `sqlaudit-platform-setup-X.Y.Z.manifest.json` - payload and installer hashes
- `sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz` (+ `.sha256`) - the static musl `agent-bin`, `LICENSE` and `README.md` (the [agent on Linux](agent-on-linux.md) notes, including the systemd unit)
- `sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz` (+ `.sha256`) - the static `controld` (`CGO_ENABLED=0`, web console embedded, version stamped like `make build`), `LICENSE` and `README.md` (the [controld on Linux](controld-on-linux.md) notes)
- `latest.json` - the update descriptor. The first four fields are the original schema and are what releases before multi-platform clients read (the Windows installer); `assets` is additive:

  ```json
  {"version":"X.Y.Z","installer":"sqlaudit-platform-setup-X.Y.Z.exe","sha256":"<installer sha256>","manifest":"sqlaudit-platform-setup-X.Y.Z.manifest.json",
   "assets":[
    {"os":"windows","arch":"amd64","kind":"platform-installer","name":"sqlaudit-platform-setup-X.Y.Z.exe","sha256":"<sha256>"},
    {"os":"linux","arch":"amd64","kind":"agent","name":"sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz","sha256":"<sha256>"},
    {"os":"linux","arch":"amd64","kind":"controld","name":"sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz","sha256":"<sha256>"}],
   "notes":[{"version":"X.Y.Z","date":"YYYY-MM-DD","groups":[{"title":"Mejoras","items":["..."]}]}]}
  ```

  (shown on several lines; the file itself is compact JSON). `os` and `arch` use Go
  `GOOS`/`GOARCH` names, `kind` is `platform-installer`, `agent` or `controld`, `name` is a
  plain release asset file name resolved next to `latest.json` (there is no free-form URL,
  so a descriptor can never point a client elsewhere) and `sha256` is the full lowercase hex
  digest. Clients ignore entries they do not understand (unknown kind, malformed name or
  digest) and releases without `assets` keep working as before.

- `latest.json.sig` - the detached ed25519 signature over the exact UTF-8
  bytes of `latest.json`:

  ```json
  {"key_id":"sqlaudit-update-23ef580e","signature":"<base64 of the 64-byte signature>"}
  ```

Clients verify `latest.json.sig` against the release public key embedded in
`control-plane/internal/update` **before** parsing `latest.json`. The release
public key is not secret; the private key exists only as the `release`
environment secret `SQLAUDIT_UPDATE_SIGNING_KEY`.

`latest.json` also carries per-artifact signed descriptors, added by
`releasesign -update-signatures` before `latest.json` itself is signed:

```json
{"installer_signature":{"version":"X.Y.Z","size":123,"sha256":"<hex>","key_id":"sqlaudit-update-23ef580e","signature":"<base64>"},
 "agent_updates":[{"os":"windows","arch":"amd64","version":"X.Y.Z","size":456,"sha256":"<hex>","key_id":"sqlaudit-update-23ef580e","signature":"<base64>"}]}
```

Each signature is Ed25519 over `version + "\n" + size + "\n" + sha256` with the
release signing key.

`latest.json` also carries a signed `expires` timestamp (RFC3339 UTC, 30 days
ahead by default and overridable with `-expires`) and an optional signed
`next_key` object (`{"key_id":"...","public_key":"<base64 raw Ed25519>"}`)
embedded by `releasesign -latest` with `-next-key-id` and `-next-public-key`.
Both fields live inside `latest.json`, so `latest.json.sig` covers them. Every
verifier (the `controld` update check, the agent and the desktop) refuses an
expired descriptor: `controld` reports the update unavailable with a reason, the
agent logs the reason without blocking and does not offer the update, and the
desktop offers no update.

`latest.json` also carries a signed `expires` timestamp (RFC3339 UTC, 30 days
ahead by default and overridable with `-expires`) and an optional signed
`next_key` object (`{"key_id":"...","public_key":"<base64 raw Ed25519>"}`)
embedded by `releasesign -latest` with `-next-key-id` and `-next-public-key`.
Both fields live inside `latest.json`, so `latest.json.sig` covers them. Every
verifier (the `controld` update check, the agent and the desktop) refuses an
expired descriptor: `controld` reports the update unavailable with a reason,
the agent logs the reason without blocking and does not offer the update, and
the desktop offers no update. The agent verifies the descriptor it receives over mTLS
before downloading and re-verifies the staged bytes before running `--version`
(refusing advertised sizes above 256 MiB); the desktop verifies the installer
descriptor and its SHA-256 before offering or saving an installer. `controld`
never loads the private key: it serves only an agent descriptor whose signature
it can re-verify against the signed `latest.json`, and when the descriptor has
no signed entry for the served binary it reports no update available.

## Release notes

`CHANGELOG.md` at the repository root is what users read, in Spanish, newest first:

```markdown
## [Sin publicar]

## [X.Y.Z] - YYYY-MM-DD

### Novedades
- One short point; **bold** and `code` are allowed.
```

The groups are `Novedades`, `Mejoras`, `Correcciones` and `Antes de actualizar`; each section
needs at least one. Write for administrators, without commit hashes or internal names, and only
what ships in that version. The format is strict (no nested lists, no other text in a section;
indent continuation lines with two spaces). The binary embeds a copy, so after editing:

```sh
cp CHANGELOG.md control-plane/internal/update/CHANGELOG.md
cd control-plane
go run ./cmd/releasesign -changelog ../CHANGELOG.md -version X.Y.Z
```

The workflow uses the same parser: the `notes` job fails on a bad format, a stale copy or (on a
tag) a missing or empty section. The `publish` job writes the section plus the compare link as
the release body (also on a re-run) and adds `notes` to `latest.json` before signing, so the
signature covers them. `notes` holds the released version and as many older ones as fit in
64 KiB. The web console and desktop app read `notes` (pending versions) and
`current_notes` (the installed version) and show them in "Ver novedades"; a missing or invalid
`notes` never blocks an update.

## Continuous integration

Three workflows run on the repository:

| Workflow | Triggers | Runs |
|---|---|---|
| `ci-linux` | every push to `main` and every pull request | `cargo fmt --check`, `cargo clippy`, `cargo test`, the root-only ownership tests, the static musl build and `go test ./...` |
| `agent-service` | the `ci-completo` label added to a pull request, or `workflow_dispatch` | restart orders and update rollback against the Windows service manager and systemd (`scripts/ci/agent-service.mjs`) |
| `Release` | a `v*` tag push, the `ci-completo` label added to a pull request, or `workflow_dispatch` | builds, signs and publishes on a tag; a dry run otherwise |

A pull request push runs only `ci-linux`. `ci-linux` has one concurrency group per workflow
and branch with `cancel-in-progress: true`, so a new push cancels the run it supersedes and
only the newest commit is checked.

To run the other two, add the label `ci-completo` to the pull request (any label other than
it is ignored) or run the workflow by hand. On pull requests both are opt-in and neither has
a path filter, so the label runs whatever the pull request touches:

- A new push never runs them, even while `ci-completo` is still on the pull request: the
  label fires the run only when it is added (`types: [labeled]`). A label run is for the
  commit the label was added on, so after a new push remove the label and add it again.
- Both can be run by hand on any branch, including one that already has the label:

  ```sh
  gh workflow run agent-service.yml --ref <branch>
  gh workflow run release.yml --ref <branch> -f dry_run=true
  ```

## Run the full checks before tagging

The tag push runs the same build as the dry run and then publishes, so do not tag a commit
whose checks are not green:

1. Add the label `ci-completo` to the pull request. `ci-linux` already runs on every pull
   request; the label starts `agent-service` and the release dry run.
2. Wait for `ci-linux`, `agent-service` and the `Release` dry run to finish green:

   ```sh
   gh run list --branch <branch>
   ```

3. Tag and push, as in [Cut a release](#cut-a-release).

After any change to the branch, repeat step 1: a new push does not run either opt-in
workflow, so remove the label and add it again, or run both by hand.

## Cut a release

1. Make sure `main` is green and the version is the one you intend to ship. The change that bumps the version also adds its [release notes](#release-notes); a tag without them fails before anything is built. Run the [full checks](#run-the-full-checks-before-tagging) on the change itself before tagging.
2. Optionally build and inspect the artifacts locally (this never contacts
   GitHub, and `VERSION` must be on the command line):

   ```sh
   make release VERSION=X.Y.Z
   ```

   This runs the web build, builds `controld`, the desktop binaries and the
   agent binary, then runs `packhost` to write the installer, its `.sha256`
   and manifest, and `latest.json` into `dist/`. It does not sign:
   `installer_signature`, `agent_updates` and `latest.json.sig` are produced
   only by the release workflow, which owns the signing key.
3. Tag and push:

   ```sh
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```
4. Watch the `Release` workflow. It runs for `v*` tags (and for pull requests or by hand as a
   dry run, below), with `contents: write` and a concurrency group per ref whose
   `cancel-in-progress: false` never cancels a run in progress, in three jobs after `notes`
   (which checks the [release notes](#release-notes)):
   - `windows` (`windows-latest`): `make release`, unchanged, then the same
     installer/`latest.json` consistency checks; uploads the installer, checksum,
     manifest and the unsigned `latest.json` as the `release-windows` artifact.
     If GNU make is missing it is installed with Chocolatey.
   - `linux` (`ubuntu-latest`): adds the `x86_64-unknown-linux-musl` target and
     `musl-tools`, then `make release-linux VERSION=X.Y.Z`, which builds the
     static `agent-bin` and `controld` and writes both tarballs and their
     `.sha256` files into `dist/` (see below); uploads them as `release-linux`.
   - `publish` (`ubuntu-latest`, `release` environment, after both): downloads the
     artifacts, adds the Linux assets to `latest.json`, signs the installer and agent
     descriptors into it (`releasesign -update-signatures`), then signs `latest.json`,
     verifies the signature and every asset hash, and uploads all assets. Only this job
     sees the signing key. Re-running it for an existing tag updates the release body and
     re-uploads the assets with `gh release upload --clobber`.
   It uses `actions/checkout`, `actions/setup-go` (Go version from
   `control-plane/go.mod`) and the runner's preinstalled Rust, Node, `jq` and `gh`.
   **Dry run before tagging:** on pull requests it is opt-in. It runs only when the label
   `ci-completo` is added (any other label is ignored), never on a push to the pull request,
   so no path filter applies. You can also run the workflow by hand (Actions > Release
   > Run workflow, or `gh workflow run release.yml --ref <branch> -f dry_run=true`). It builds
   the `windows` and `linux` jobs as version `0.0.0-dryrun`, then a `dry-run` job adds the
   Linux assets with `packhost -append-assets` and checks `latest.json` against every file's
   sha256. It never references the signing key, never uses the `release` environment and
   never creates a release; the `publish` job runs only for tag pushes. A manual run with
   `dry_run=false` fails: publishing is only done by pushing a tag. Run it through
   [Run the full checks before tagging](#run-the-full-checks-before-tagging) before you push a
   tag.
5. Confirm the published release:

   ```sh
   gh release view vX.Y.Z
   ```

The `release` environment must exist in the repository settings and hold the
`SQLAUDIT_UPDATE_SIGNING_KEY` secret (base64 of a PKCS8 PEM ed25519 private
key). The workflow fails closed when it is missing, empty or invalid.

## Linux tarballs

`make release-linux VERSION=X.Y.Z` (run on Linux; `VERSION` must be on the command
line, like `make release`) writes into `dist/`:

```
sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz   controld, LICENSE, README.md
sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz      agent-bin, LICENSE, README.md
*.tar.gz.sha256                              sha256sum -c compatible
```

Each archive holds one top-level directory named like the file without `.tar.gz`. The
`controld` build is `CGO_ENABLED=0 GOOS=linux GOARCH=amd64` with the
`internal/version.Version` ldflag, so the binary reports the release version. `make release`
still builds only the Windows installer and works on Windows as before.

The Linux assets are added to the descriptor by `packhost` before signing:

```sh
cd control-plane
go run ./cmd/packhost -append-assets -latest ../dist/latest.json \
  -asset linux/amd64/agent=../dist/sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz \
  -asset linux/amd64/controld=../dist/sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz
```

`-asset` is `os/arch/kind=path` (repeatable); the asset name is the file's base name and the
sha256 is computed from the file. It rewrites `latest.json` only when every spec is valid, no
`(os, arch, kind)` repeats and every file exists.

## Signing

In the `publish` job, after the Linux assets are added, the workflow first signs the
installer and each agent binary into `latest.json`, then signs the descriptor and
immediately verifies it:

```sh
cd control-plane
version="${VERSION_TAG#v}"
go run ./cmd/releasesign -update-signatures -latest ../dist/latest.json \
  -installer "../dist/sqlaudit-platform-setup-$version.exe" \
  -agent "windows/amd64=../dist/sqlaudit-platform-setup-$version.exe" \
  -agent "linux/amd64=../dist/sqlaudit-agent-$version-linux-amd64.tar.gz"
go run ./cmd/releasesign -latest ../dist/latest.json
go run ./cmd/releasesign -latest ../dist/latest.json -verify
```

`-update-signatures` needs `-latest` plus at least one of `-installer` or `-agent
os/arch=path` (repeatable; a raw agent binary, the platform installer whose payload
carries `agent-bin/agent-bin.exe`, or a Linux agent tarball). It checks that the
installer file matches `latest.json` `installer` and `sha256` when those fields are
present, writes `installer_signature` and `agent_updates` only when every artifact
reads, matches and signs, and otherwise leaves `latest.json` unchanged. It cannot be
combined with `-changelog` or `-verify`. The outer `latest.json.sig` is produced over
the exact bytes of the final `latest.json`, so it covers the installer/agent
descriptors too.

`releasesign` reads the signing key from the environment variable named by
`-key-env` (default `SQLAUDIT_UPDATE_SIGNING_KEY`), signs the exact bytes of
`-latest`, and writes the envelope to `-sig` (default `<latest>.sig`). The
`-key-id` flag defaults to the release key id. `-verify` reads the envelope and
checks it against the embedded release public key; it never needs the private
key. Errors name the cause (missing variable, bad base64, bad PEM or PKCS8,
wrong key type, unknown key id, bad signature) and never echo the key value.

## Key rotation

The pinned release public key and `key_id` (`sqlaudit-update-23ef580e`,
`"sqlaudit-update-"` plus the first 8 hex digits of the SPKI SHA-256) are
embedded in three places that must stay identical:

- `control-plane/internal/update/update.go` (`ReleasePublicKeyPEM`, `ReleaseKeyID`)
- `agent/crates/agent-core/src/update.rs` (`RELEASE_UPDATE_PUBLIC_KEY`, `RELEASE_UPDATE_KEY_ID`)
- `desktop/src/api.rs` (`RELEASE_UPDATE_PUBLIC_KEY`, `RELEASE_UPDATE_KEY_ID`)

`next_key` lets an old pinned client trust a new key before the new key signs a
release. A verifier that accepts a manifest signed by its currently trusted key
and carrying `next_key` persists it next to its update state: the agent in
`<data-dir>/agent-update/next-key.json` with `0600` permissions and the desktop in
its configuration directory as `update-next-key.json`. It then accepts manifests
signed by either the pinned key or the persisted next key with matching `key_id`.
A `next_key` on a manifest with an invalid signature (or an expired manifest) is
ignored and never persisted.

The two-phase procedure is:

1. Generate the new Ed25519 signing key pair and keep the private key out of git.
   Derive its `key_id` as `sqlaudit-update-` plus the first 8 lowercase hex digits
   of the SHA-256 of its SPKI DER encoding, and encode its raw 32-byte public key
   as standard base64 (same format as `latest.json` `next_key.public_key`).
2. Publish a rotation release signed by the current key while still carrying its
   own `latest.json.sig`, and pass the new public key to the final signing step:

   ```sh
   cd control-plane
   go run ./cmd/releasesign -update-signatures -latest ../dist/latest.json \
     -installer ../dist/sqlaudit-platform-setup-X.Y.Z.exe \
     -agent "windows/amd64=../dist/sqlaudit-platform-setup-X.Y.Z.exe" \
     -agent "linux/amd64=../dist/sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz"
   go run ./cmd/releasesign -latest ../dist/latest.json \
     -key-id sqlaudit-update-23ef580e \
     -next-key-id "sqlaudit-update-<new8>" \
     -next-public-key "<base64 raw Ed25519 public key>"
   go run ./cmd/releasesign -latest ../dist/latest.json -verify
   ```

   `-expires` can override the default 30-day signed expiry; keep the rotation
   release fresh until every client has observed it. Agents and desktops persist
   the new key only after they verify the old key's signature over that release.
3. After agents, desktops and the `controld` update cache have accepted the
   rotation release, replace the `SQLAUDIT_UPDATE_SIGNING_KEY` secret with the new
   private key (PKCS8 PEM, base64) and sign subsequent releases with
   `-key-id "sqlaudit-update-<new8>"` (plus a further `-next-key-id` and
   `-next-public-key` only when chaining another rotation). Clients that persisted
   the new key accept these manifests with the new `key_id`; the manifest
   signature and `latest.json.sig` still cover every artifact descriptor.
4. Ship a new agent and desktop build that pins the new public key and `key_id`.
   Once all installations run clients that pin the new key, the old key can be
   retired; clients that never observed the rotation release still reject
   manifests signed only by the new key until they update through the old key.

## Host update check

`controld` checks for host updates at startup and then at most once per hour
(`update.RefreshInterval`). It fetches `latest.json` and `latest.json.sig` from
`https://github.com/Luisgarmendia/sql-audit/releases/latest/download/latest.json`,
verifies the envelope against the embedded release public key and only then
parses the descriptor. A fetch, signature or parse error records a short reason
and never offers an update.

`POST /api/update/check` (admin only; viewers get 403 and use `GET`) forces a
fresh check right away, which is what the "Buscar actualización" / "Check for
update" buttons call, and answers with the same JSON as `GET /api/update`. To
protect the release host, a check that finishes less than 30 seconds
(`update.CheckCooldown`) after the previous real check returns the cached
result without contacting it, and concurrent calls share one check.

The cached result is served by `GET /api/update` with the same bearer-token
auth as the other read endpoints:

```json
{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"2026-02-01T09:00:00Z","error":""}
```

`latest_version`, `checked_at` and `error` are empty until the first check
completes. `update_available` is true only when `error` is empty,
`latest_version` is strictly newer than `current_version` as a semantic version
(a leading `v` is accepted; `dev`, equal, older and unparsable versions never
count), and the verified descriptor can update this host (`update.Status.OffersHost`).
On Windows a host update is always offered (the legacy installer fields). On any other
host, a descriptor that lists `assets` must include a `controld` asset for the host's
`runtime.GOOS`/`runtime.GOARCH`; a descriptor without `assets` (a pre-multi-platform
release) keeps the older strictly-newer answer. When the release lists the host's asset
and an update is available, `GET /api/update` also carries
`"asset":"sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz"` (the `platform-installer` asset on
Windows when `assets` lists it); the field is omitted otherwise. On a non-Windows host, a
release that lists `assets` but has no tarball for the host's architecture reports
`update_available: false`.
The check has no configuration surface yet; the descriptor URL is the package constant
`update.DefaultDescriptorURL`.

## Apply a host update

When the cached check offers a newer release, `POST /api/update/apply` (admin
bearer token or admin session, like the other mutating endpoints) downloads the
installer named by the verified `latest.json` from the descriptor's directory
into an `update-staging-*` directory under the data directory, verifies its
sha256 against the signed descriptor and then starts it detached with
`/quiet`. It answers 202:

```json
{"target_version":"X.Y.Z","status":"applying"}
```

or `409 {"error":"no update available"}` when nothing newer is offered, the
installer cannot be downloaded or verified, or a second apply arrives while
one is running. The response is written before the installer runs: the
installer stops the `controld` service and restarts the host installation, so
the console loses its connection. `/quiet` keeps the data directory (database,
CA, keys, admin token and stored settings) in place; like any unattended
install it uses the installer defaults for the service arguments unless they
are passed on the command line.

From v0.1.54 onward, when the update is requested from the desktop console on Windows,
the console starts a hidden helper from the installed sibling `sqlaudit-tui.exe` in
the user's interactive session immediately before sending `POST /api/update/apply`.
The `/quiet` installer still closes `sql-audit-desktop.exe`; the helper waits
for the old console to exit (at most 90 seconds). If it then observes a running
`sqlaudit-platform-setup*` installer, it waits for the installer to finish (at
most 10 minutes; if the installer is still running at that bound, the helper
settles briefly and reopens anyway). Otherwise, if the desktop executable's
modification time is at or after the helper started, it reopens the console
after a short settle (about 500 ms) even without observing the installer. The
helper reopens the console in the user session once. If the old console is
still alive at the deadline, if neither an installer nor an executable update
is observed (for example the user closed the console manually), or if the
helper cannot be started, nothing is reopened; starting the helper is best
effort and never blocks or cancels the apply request. This reopening is
Windows-only and desktop-initiated: updates started from the web console or the
CLI do not launch the helper, so on Windows they still replace the host binaries
after closing the desktop console without reopening it; start the console again
from the Start Menu once the update completes.

![Desktop update and console relaunch](../images/desktop-update-relaunch.svg)

*Desktop-initiated Windows host update and console relaunch.*

On Linux (any non-Windows host) `POST /api/update/apply` downloads the host's `controld` tarball
into the same `update-staging-*` directory, verifies its sha256 against the signed descriptor
and stops there: nothing is launched, because replacing a running service binary is done by
the operator (see [controld on Linux](controld-on-linux.md#upgrade-with-the-release-tarball)).
It answers 200 with the verified path:

```json
{"target_version":"X.Y.Z","status":"staged","staged_path":"/var/lib/sql-audit-platform/platform/update-staging-123/sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz"}
```

and the same `409 {"error":"no update available"}` when there is nothing to stage. Staging
does not hold the apply lock, so it can be repeated.

The installer waits for the closed desktop console to exit, retries files that are still in
use (renaming a locked one aside to `<name>.old`, removed at the next install) and replaces
the binaries all or nothing: on a failure the replaced files are restored, the previous
service is started again and `platform-setup.log` names the file and reason (see
[install or upgrade the host](deploy-and-rollback.md#install-or-upgrade-the-host)).

The verified installer stays in the staging directory for a manual rollback:
run the previous version's installer from the GitHub releases page, with the
same `/installdir`/`/datadir` and `KEY=VALUE` overrides as the original
installation ([install or upgrade the host](deploy-and-rollback.md#install-or-upgrade-the-host)).

## Fail-closed checks

The workflow publishes nothing when a build fails, when `latest.json`
`version` differs from the tag without its `v` prefix, when the descriptor's
`installer`/`manifest` names are not the expected assets, when the installer's
SHA-256 differs from `latest.json` `sha256`, when a Linux tarball is missing or its
SHA-256 differs from its `assets` entry, when the signing secret is
missing or invalid, or when the produced `latest.json.sig` does not verify
against the embedded release key. Signature verification happens before
`latest.json` is parsed or published. The tag job never runs for pull requests
or branches.

## Manual verification

After a local build:

```sh
sha256sum -c dist/sqlaudit-platform-setup-X.Y.Z.exe.sha256
```

On Windows without `sha256sum`, compare
`(Get-FileHash dist/sqlaudit-platform-setup-X.Y.Z.exe -Algorithm SHA256).Hash`
with `sha256` in `dist/latest.json`.

To check a signature without the private key:

```sh
cd control-plane
go run ./cmd/releasesign -latest ../dist/latest.json -verify
```

If a published release does not reach a host or an agent, see
[Update troubleshooting](update-troubleshooting.md).

## Upgrade note: noise exclusions are agent-only

Since 0.1.46 exclusion rules are applied only by the agent, never in the SQL
Server audit `WHERE`. Changing or deleting a rule takes effect within about a
minute without regenerating or running any script. The `server-audit` script no
longer reads the rules and never writes, replaces or removes the audit filter;
an existing predicate (including one written by an earlier version) is left
touched.

If versions up to 0.1.45 wrote exclusion clauses into a server's audit filter,
the operator restores their own filter manually (or leaves it: the agent applies
the rules anyway):

```sql
SELECT predicate FROM sys.server_audits WHERE name = N'SqlAuditPlatform';
ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF);
ALTER SERVER AUDIT [SqlAuditPlatform] WHERE <su filtro>;
-- or remove any filter:
ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE;
ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = ON);
```

**Disk:** excluded events are still written to the `.sqlaudit` files, so the
audit files keep the same growth and rollover; only the agent stops reading
them into the platform.

## Upgrade note: server audit specification groups

Releases that add audit action groups to the generated `server-spec` script
do not change SQL Server by themselves. After upgrading the control plane, on
**each** audited SQL Server the operator must:

1. Regenerate the `server-spec` script for the instance (or download a new
   agent bundle and use its `setup-sql-audit.sql`).
2. Run it with a login that can alter server audit specifications. It is
   re-runnable: the server audit and its specification are kept, only missing
   groups are added, and the specification state is restored. In `master` it
   also audits xp_cmdshell in `SqlAuditPlatform_DB`: if that named database
   specification exists bound to a NULL or previous audit, it is switched
   `WITH (STATE = OFF)` when enabled, dropped and recreated for the current
   audit. The server audit is never dropped, and a missing server audit still
   raises THROW 50001/50004 (`setup-sql-audit.sql` contains only that guarded
   `DROP DATABASE AUDIT SPECIFICATION`).
3. Run the `verify` script and confirm the new groups appear in section 2.

`SENSITIVITY_CLASSIFICATION_CHANGE_GROUP` is added only on SQL Server 2019 or
later; older servers print a "skipped" message. See
[server audit specification groups](../features/instances-and-certificates/flows.md#server-audit-specification-groups).

### Password changes and unlocks (`LOGIN_CHANGE_PASSWORD_GROUP`)

Scripts from earlier releases do not include this group, so password resets,
own password changes and account unlocks are not audited on those servers. It
belongs to the `permission` category and exists on every supported SQL Server
version (2016 or later). Follow the steps above. On an existing instance:

- The server audit is not dropped or recreated, and earlier audit files are
  kept.
- `SqlAuditPlatform_Server` is switched off only while the missing groups are
  added (about 10 ms on an idle SQL Server 2022), then back on. Events of its
  groups that happen in that moment are not recorded. The script also turns on
  a specification that was off.
- If adding a group fails, the script switches the specification on again and
  reports the error. A cancelled query, a client query timeout, a lost
  connection, a killed session or a server stop can still leave it **off**, and
  `sqlcmd` may exit 0 after a timeout. SQL Server does not allow this change
  inside a transaction. Run the `verify` script; if the specification is off,
  run `server-spec` again. Agent health also reports it as disabled.

What agent health shows for an instance whose categories include `permission`:

| Group | Reported before by this instance | Health |
|---|---|---|
| present | any | nothing |
| absent | no | `audit_script_outdated`: a note that password changes are not audited; the status does not change and nothing is notified for it |
| absent | yes | `audit_drift`, critical: the group was removed |

The control plane remembers the first report of the group. It forgets it, or
stops using it, when the instance categories no longer include `permission`
(at the next report) or when the instance host or port changes. To stop
auditing password changes on purpose, change the instance categories;
regenerating a script with other categories never removes a group.

## Upgrade note: per-platform agent binaries

controld now serves agent binaries (agent self-update and the agent bundle/installer downloads) from `<agent-binary-dir>/<os>-<arch>/<name>`, for example `linux-amd64/agent-bin` and `windows-amd64/agent-bin.exe`. The original flat layout still works, but only for the **same OS and architecture controld itself runs on**. A flat Linux `agent-bin` kept in the agent binary directory of a **Windows** controld is no longer served: move it to `linux-amd64/agent-bin` before upgrading, or Linux agent bundles answer 503 naming the expected path. See [agent self-update](agent-update.md#which-binary-the-agent-gets-per-os-and-architecture).
