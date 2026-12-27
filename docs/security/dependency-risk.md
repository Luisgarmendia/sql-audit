---
title: Dependency risk
owner: TBD
sources:
  - agent/Cargo.toml
  - agent/Cargo.lock
  - desktop/Cargo.toml
  - desktop/Cargo.lock
  - desktop/src/api.rs
status: current
---

# Dependency risk

Scope: Rust dependencies of the agent (`agent/`) and the desktop console (`desktop/`) that still carry an advisory (RUSTSEC unmaintained or vulnerability notice) and cannot be removed with a version bump in this release line.

Policy: a reachable advisory with a fix is fixed in the lockfile; one that cannot move is recorded here with the reason it is pinned, the risk it represents in this deployment and the control that compensates for it. Rows are removed when the upstream crate moves.

Risk level rates exploitability in this deployment (the app only talks to the operator's control plane and reads local files), not the advisory severity.

## Remaining advisories

| Crate | Version | RUSTSEC | Lockfile | Why it cannot move | Risk | Compensating control |
|---|---|---|---|---|---|---|
| `chrono` | 0.4.46 | RUSTSEC-2026-0543 (unmaintained, no CVE) | agent + desktop | No patched release exists. Migration touches 16+ files across `agent-core` and desktop, and touches every timestamp the API client formats or parses. | Low | No untrusted format strings, locale or time-zone input reaches `chrono`: all timestamps are UTC values produced or validated by our own code. Accepted risk; migration is tracked separately. |
| `rustls-pemfile` | 2.2.0 | RUSTSEC-2025-0134 (unmaintained) | agent only, via `tonic` 0.12.3 | `tonic` 0.12.3 depends on it and no `tonic` release drops it; `tonic` is the gRPC transport (`agent-core` client), so moving means a major `tonic` upgrade out of this release line. | Low | Only `tonic`'s own TLS bootstrap reads PEM, from the operator-provisioned `client.crt`/`client.key`/`ca.crt` files; no untrusted PEM is parsed. The desktop no longer pulls it (see the note below). |
| `paste` | 1.0.15 | RUSTSEC-2024-0436 (unmaintained) | desktop, lockfile only | Proc-macro used only by `rav1e` 0.8.1, which enters through the optional `avif` feature of `image`; `gpui` 0.3 does not enable that feature, and the unmaintained `paste` has no successor. | Very low | Not in the compiled graph: `cargo tree -i paste` in `desktop/` prints nothing, so no `paste!` macro is built into the binary. |
| `rav1e` (`paste` parent) | 0.8.1 | see `paste` row | desktop, lockfile only | Same chain: `rav1e` → `ravif` → optional `image` `avif` feature not enabled by `gpui`. | Very low | Not compiled; only present because `image`'s optional dependency set is recorded in the lockfile. |
| `ttf-parser` | 0.25.1 | RUSTSEC-2026-0192 | desktop | Direct dependency of `gpui` 0.3 (font parsing for text layout) on every platform; no `gpui` release bumps it. | Low | The desktop parses only the fonts it renders its own UI with (bundled and installed system fonts); no remote, downloaded or user-supplied font file is opened. |
| `zbus_names` | 4.3.5 | RUSTSEC-2026-0370, RUSTSEC-2026-0371, RUSTSEC-2026-0372 | desktop, Linux only | Wayland/X11 integration: `gpui_platform_linux` → `accesskit_unix` → `atspi`/`zbus`/`ashpd`; cannot move while `gpui` 0.3 pins the `zbus` 5.x family. | Low | Linux-only: not built on Windows (the shipped platform) or macOS. The D-Bus clients only talk to the local user session's accessibility/portal services. |
| `zvariant` | 5.15.1 | RUSTSEC-2026-0370, RUSTSEC-2026-0371, RUSTSEC-2026-0372 | desktop, Linux only | Same chain as `zbus_names`. | Low | Same as `zbus_names`. |
| `rand` | 0.7.3 | RUSTSEC-2026-0097 | agent, Windows only | `tiberius` 0.13.0 → `winauth` 0.0.5. `winauth` is an optional `cfg(windows)` dependency enabled by `tiberius`'s default `winauth` feature; no `tiberius` release drops it. | Low | Windows-only and reached only for TDS integrated authentication: `winauth` uses it for SSPI handshake nonces, not for keys or secrets at rest. The agent's own randomness (buffers, temp names, TLS) comes from `ring` and the OS CSPRNG. |

## Notes

- Desktop no longer carries `rustls-pemfile`. In 0.1.70 `desktop/Cargo.toml` dropped `rustls-pemfile` in favour of `rustls-pki-types` (`CertificateDer::pem_slice_iter` in `desktop/src/api.rs` for CA bundles) and moved `rustls-native-certs` 0.7 → 0.8, which uses the same `rustls-pki-types` PEM API instead of `rustls-pemfile`. `cargo tree -i rustls-pemfile` in `desktop/` reports the package as absent; in `agent/` the only path left is `tonic` 0.12.3.
- `paste` and `rav1e` are lockfile entries, not build inputs. `cargo tree -i paste` and `cargo tree -i rav1e` in `desktop/` report nothing; everything else in the table is compiled on its target platform.
- Re-check with `cargo tree -i <crate> --target all` from `agent/` or `desktop/` and the RUSTSEC advisory list; drop the row when the crate moves to a fixed release.
