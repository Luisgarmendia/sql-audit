# Documentation sync for v0.1.77 (public README + site docs)

## Specs
- S1 User question (verbatim): "Ok esta actualizada la documentación?"
- S2 Audit findings: repo docs (operations/security/api/architecture) updated through v0.1.77; public artifacts stale:
  - `README.md`/`README.es.md`: installer artifact described as monolithic; `VERSION ?= 0.1.69` and `sqlaudit-platform-setup-0.1.69.exe` examples; missing real-time SSE, installer roles/IIS, portal TLS renewal/settings, remote client config.
  - `site/docs/index.html` + `site/es/docs/index.html` (and `site/assets/search-index.js`): no mention of IIS/portal TLS/roles/client-only/hot reload/SSE; examples still use 8443; search index lacks these topics.
- S3 Update README EN/ES: installer description (roles Full/Server/Client; portal modes Local/Direct/IIS; certificate/key/CA import, timezone selector, browse buttons, info tooltips, 443 default; server/client remote deployment), latest features (SSE real-time + toasts, portal TLS hot reload + Settings › Servidor/certificado panel, IIS reverse-proxy mode, admin token loopback-only, internal LDAP/SMTP policy, settings roles), update VERSION examples to generic/0.1.77, add remote-deployment/runbook links, keep structure/links/screenshots.
- S4 Update site docs EN/ES + search index: comprehensive coverage for new features: installer roles and portal publication modes (local/direct/IIS with preflight prerequisites & IIS-managed cert), certificate renewal/hot reload & `/api/settings/tls` + console panels, timezone/file pickers/info icons/443 default, remote deployment/client settings, real-time SSE events/toasts/polling fallback, internal LDAP/SMTP policy vs strict webhooks; update examples from 8443 to 443 where installer/portal default; keep same anchors/EN-ES parity; update search-index entries/keywords for new content (queries like IIS, portal TLS, certificate renewal, roles, cliente, SSE, timezone, LDAP interno) and keep index/anchors consistent; validation checks (refs, anchors, index coverage, search smoke, no external assets).
- S5 Commit/push Pages deploy; verify live.

## Tasks
- T1 README.md + README.es.md sync. Writer A.
- T2 site/docs EN/ES + search-index sync. Writer B.
- T3 Parent verify, commit, push, Pages deploy, verify live.

## Log
- L1 User question S1; audit S2; scope S3-S5.

- L2 Docs sync published: commits 3efe8f3 (spec), ff7bfbf (README EN/ES), 213bd3a (site docs EN/ES + search index 174 entries); search smoke verified; Pages deploy 52187067605 success; live docs/ 200 (227902), es/docs/ 200 (245876), search-index.js 200 (446310), IIS anchor present both languages.
