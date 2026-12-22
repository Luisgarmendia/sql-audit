# Release procedure

Releases are tag-driven. Pushing a `vX.Y.Z` tag to the public repository
`Luisgarmendia/sql-audit` runs `.github/workflows/release.yml`, which builds the
Windows host installer and publishes a GitHub Release.

## Artifacts

For version `X.Y.Z` a release contains exactly five assets:

- `sqlaudit-platform-setup-X.Y.Z.exe` - the host installer
- `sqlaudit-platform-setup-X.Y.Z.exe.sha256` - `sha256sum`-compatible checksum
- `sqlaudit-platform-setup-X.Y.Z.manifest.json` - payload and installer hashes
- `latest.json` - the update descriptor:

  ```json
  {"version":"X.Y.Z","installer":"sqlaudit-platform-setup-X.Y.Z.exe","sha256":"<installer sha256>","manifest":"sqlaudit-platform-setup-X.Y.Z.manifest.json"}
  ```

- `latest.json.sig` - the detached ed25519 signature over the exact UTF-8
  bytes of `latest.json`:

  ```json
  {"key_id":"sqlaudit-update-23ef580e","signature":"<base64 of the 64-byte signature>"}
  ```

Clients verify `latest.json.sig` against the release public key embedded in
`control-plane/internal/update` **before** parsing `latest.json`. The release
public key is not secret; the private key exists only as the `release`
environment secret `SQLAUDIT_UPDATE_SIGNING_KEY`.

## Cut a release

1. Make sure `main` is green and the version is the one you intend to ship.
2. Optionally build and inspect the artifacts locally (this never contacts
   GitHub, and `VERSION` must be on the command line):

   ```sh
   make release VERSION=X.Y.Z
   ```

   This runs the web build, builds `controld`, the desktop binaries and the
   agent binary, then runs `packhost` to write the installer, its `.sha256`
   and manifest, and `latest.json` into `dist/`. It does not sign:
   `latest.json.sig` is produced only by the release workflow, which owns the
   signing key.
3. Tag and push:

   ```sh
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```
4. Watch the `Release` workflow. It runs only for `v*` tags, on
   `windows-latest`, with `contents: write`, a per-tag concurrency group and the
   `release` environment. It uses `actions/checkout`, `actions/setup-go` (Go
   version from `control-plane/go.mod`) and the runner's preinstalled Rust,
   Node and `gh`. If GNU make is missing it is installed with Chocolatey, and
   re-running the workflow for an existing tag re-uploads the five assets with
   `gh release upload --clobber`.
5. Confirm the published release:

   ```sh
   gh release view vX.Y.Z
   ```

The `release` environment must exist in the repository settings and hold the
`SQLAUDIT_UPDATE_SIGNING_KEY` secret (base64 of a PKCS8 PEM ed25519 private
key). The workflow fails closed when it is missing, empty or invalid.

## Signing

After the build the workflow signs the descriptor and immediately verifies it:

```sh
cd control-plane
go run ./cmd/releasesign -latest ../dist/latest.json
go run ./cmd/releasesign -latest ../dist/latest.json -verify
```

`releasesign` reads the signing key from the environment variable named by
`-key-env` (default `SQLAUDIT_UPDATE_SIGNING_KEY`), signs the exact bytes of
`-latest`, and writes the envelope to `-sig` (default `<latest>.sig`). The
`-key-id` flag defaults to the release key id. `-verify` reads the envelope and
checks it against the embedded release public key; it never needs the private
key. Errors name the cause (missing variable, bad base64, bad PEM or PKCS8,
wrong key type, unknown key id, bad signature) and never echo the key value.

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
completes. `update_available` is true only when `latest_version` is strictly
newer than `current_version` as a semantic version (a leading `v` is accepted;
`dev`, equal, older and unparsable versions never count). The check has no
configuration surface yet; the descriptor URL is the package constant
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
SHA-256 differs from `latest.json` `sha256`, when the signing secret is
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

## Upgrade note: server audit specification groups

Releases that add audit action groups to the generated `server-spec` script
do not change SQL Server by themselves. After upgrading the control plane, on
**each** audited SQL Server the operator must:

1. Regenerate the `server-spec` script for the instance (or download a new
   agent bundle and use its `setup-sql-audit.sql`).
2. Run it with a login that can alter server audit specifications. It is
   re-runnable: the audit and the specification are kept, only missing groups
   are added, and the specification state is restored.
3. Run the `verify` script and confirm the new groups appear in section 2.

`SENSITIVITY_CLASSIFICATION_CHANGE_GROUP` is added only on SQL Server 2019 or
later; older servers print a "skipped" message. See
[server audit specification groups](../features/instances-and-certificates/flows.md#server-audit-specification-groups).
