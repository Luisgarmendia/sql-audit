# Hotfix: allow internal LDAP/AD and SMTP targets (v0.1.73)

## Specs
- S1 Live failure (desktop log 2026-12-27T17:23-17:24Z, control plane 0.1.72 running): POST /api/auth/login -> HTTP 502 `directory unavailable`; POST /api/settings/ldap/test -> 502 `the directory server could not be reached`. Host AD DC reachable: `nltest /dsgetdc:ZAMORANO` returns `\\ZAMO-DC-01` address `172.16.0.1` (RFC1918 private).
- S2 Root cause: security hardening 0.1.70 wired `internal/netguard` (blocks loopback, RFC1918/ULA private, link-local, multicast, unspecified) into directory and SMTP services: `auth/ldap.go` `ValidateURL` uses `netguard.ValidateStaticHost(u.Hostname())` and `dial` uses `netguard.NewDialer`; `api/ldap_settings.go` `ldapTargetCheck = netguard.ValidateHost`; `api/settings.go` smtp guard uses `netguard.ValidateHost` and SMTP delivery client/dialer likely uses strict netguard. This rejects the normal on-prem AD domain controller (172.16.0.1) and internal SMTP relays, breaking LDAP login and SMTP.
- S3 Fix policy: LDAP/AD directory and SMTP are admin-configured internal services; allow **loopback and RFC1918/ULA private** target addresses for directory and SMTP paths, while still rejecting **link-local (169.254/fe80, metadata), multicast, unspecified and nil** addresses. Notification channels/webhooks/Slack/Teams/rule notify targets keep the **strict** guard (block loopback/private/link-local/multicast/unspecified). Implement explicit netguard service policy helpers (e.g. `ValidateStaticHostForService`, `ValidateHostForService`, `NewDialerForService`, and dialer/control variant; names writer's choice) with clear docs; use them in all LDAP auth/save/test/dial paths and SMTP save/test/delivery paths. Keep strict helpers unchanged for channels/webhooks.
- S4 Tests: update security-hardening tests that asserted LDAP/SMTP private refusal to the new policy; add tests proving private/loopback LDAP/SMTP accepted at validation/dial (172.16.0.1, 10.x, 127.0.0.1) while link-local 169.254.169.254/fe80, multicast, unspecified still rejected; keep strict webhook/channel tests blocking private/loopback; LDAP login integration fixture with private address accepted. No changes to TLS/StartTLS/auth semantics.
- S5 Release v0.1.73: docs update (security/netguard/LDAP/SMTP notes, CHANGELOG notes/bump, embedded copy), closure suites (Go without CONTROLD_BACKUP_PASSPHRASE env; desktop/web unaffected but run required/Ci), CI, tag, Release 9 assets.

## Tasks
- T1 (S2-S4) Backend Go netguard service policy + LDAP/SMTP wiring + tests. Writer; allowed control-plane/internal/**.
- T2 (S5) Docs/notes/bump v0.1.73, suites, publish. Parent.

## Log
- L1 Live failure S1, root cause S2, policy S3-S5.

- L2 v0.1.73 published: commit 9970713 (netguard service policy LDAP/SMTP), notes/bump/docs 4385947; CI green on 4385947; tag v0.1.73; Release success 16m41s; gh release v0.1.73 9 assets verified. Stale docs line data-classification.md:101 noted for next docs pass.
