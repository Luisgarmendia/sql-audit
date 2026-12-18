# Release procedure

Releases are tag-driven. Pushing a `vX.Y.Z` tag to the public repository
`Luisgarmendia/sql-audit` runs `.github/workflows/release.yml`, which builds the
Windows host installer and publishes a GitHub Release.

## Artifacts

For version `X.Y.Z` a release contains exactly four assets:

- `sqlaudit-platform-setup-X.Y.Z.exe` - the host installer
- `sqlaudit-platform-setup-X.Y.Z.exe.sha256` - `sha256sum`-compatible checksum
- `sqlaudit-platform-setup-X.Y.Z.manifest.json` - payload and installer hashes
- `latest.json` - the update descriptor:

  ```json
  {"version":"X.Y.Z","installer":"sqlaudit-platform-setup-X.Y.Z.exe","sha256":"<installer sha256>","manifest":"sqlaudit-platform-setup-X.Y.Z.manifest.json"}
  ```

`latest.json` is unsigned for now; signing lands with the host updater.

## Cut a release

1. Make sure `main` is green and the version is the one you intend to ship.
2. Optionally build and inspect the artifacts locally (this never contacts
   GitHub, and `VERSION` must be on the command line):

   ```sh
   make release VERSION=X.Y.Z
   ```

   This runs the web build, builds `controld`, the desktop binaries and the
   agent binary, then runs `packhost` to write the installer, its `.sha256`
   and manifest, and `latest.json` into `dist/`.
3. Tag and push:

   ```sh
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```
4. Watch the `Release` workflow. It runs only for `v*` tags, on
   `windows-latest`, with `contents: write` and a per-tag concurrency group.
   It uses `actions/checkout`, `actions/setup-go` (Go version from
   `control-plane/go.mod`) and the runner's preinstalled Rust, Node and `gh`.
   If GNU make is missing it is installed with Chocolatey, and re-running the
   workflow for an existing tag re-uploads the four assets with
   `gh release upload --clobber`.
5. Confirm the published release:

   ```sh
   gh release view vX.Y.Z
   ```

## Fail-closed checks

The workflow publishes nothing when a build fails, when `latest.json`
`version` differs from the tag without its `v` prefix, when the descriptor's
`installer`/`manifest` names are not the expected assets, or when the
installer's SHA-256 differs from `latest.json` `sha256`. The tag job never runs
for pull requests or branches.

## Manual verification

After a local build:

```sh
sha256sum -c dist/sqlaudit-platform-setup-X.Y.Z.exe.sha256
```

On Windows without `sha256sum`, compare
`(Get-FileHash dist/sqlaudit-platform-setup-X.Y.Z.exe -Algorithm SHA256).Hash`
with `sha256` in `dist/latest.json`.
