# Directory login (AD/LDAP first, SSO OIDC later)
Per-user login for web and desktop consoles; admin token kept for emergency/bootstrap.

## Specs
- S1 User request (verbatim): "deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion"
- S2 Decision (user, 2026-12-16): "Primero AD/LDAP, SSO después" — phase 1 AD/LDAP, phase 2 OIDC SSO.
- S3 User go-ahead (verbatim, 2026-12-16): "SIGUE CON EL LOGIN".
- S4 Directory settings (Ajustes → Directorio): `GET/PUT /api/settings/ldap` → `{"enabled":false,"url":"ldaps://dc.example.com:636","start_tls":false,"insecure_skip_verify":false,"ca_pem":"","bind_dn":"","bind_password_set":false,"base_dn":"","user_filter":"(&(objectClass=user)(sAMAccountName={username}))","admin_group_dn":"","viewer_group_dn":"","session_hours":8}`. PUT takes the same fields plus `bind_password` (empty keeps; changing url/bind_dn without a new password → 400, like SMTP F1). Bind password sealed with the master key (store.SealSecret, own AAD). `POST /api/settings/ldap/test` `{"username","password"}` → `{"ok":true,"user":{"username","display_name","role"}}` or `{"error"}`. Plain `ldap://` without StartTLS is always rejected (credentials would travel in clear); `insecure_skip_verify` only skips certificate verification and the UI must warn about it.
- S5 Login: `POST /api/auth/login` `{"username":"CONTOSO\\jdoe"|"jdoe"|"jdoe@contoso.local","password"}` → service bind, search user by filter (username normalized: strip `DOMAIN\\` and `@realm`, escape LDAP filter metacharacters), bind as the user DN with the password (empty password always rejected — anonymous bind trap), read group membership (memberOf incl. nested via LDAP_MATCHING_RULE_IN_CHAIN 1.2.840.113556.1.4.1941), role = admin if in admin group, else viewer if in viewer group, else 403 `{"error":"user is not in an allowed group"}`. 200 `{"token":"<opaque>","expires_at":"RFC3339","user":{"username","display_name","role":"admin"|"viewer"}}`. Failure 401 `{"error":"invalid username or password"}` (same message for unknown user / bad password).
- S6 Sessions: opaque random 32-byte token, stored only as SHA-256 in DB with user, role, created, expires, last_seen; sent by clients as `Authorization: Bearer <token>` (same header as today). `GET /api/auth/me` → `{"user":{…},"expires_at","method":"ldap"|"admin_token"}`; `POST /api/auth/logout` revokes. Expired sessions purged periodically. The existing admin token keeps working as break-glass with role admin and method `admin_token`.
- S7 Authorization: role `viewer` may only call GET endpoints except downloads of secrets/installers (backup, agent setup/.run, scripts with secrets) and settings that reveal config → 403 `{"error":"forbidden"}`; all non-GET → 403. Role admin: everything. `/api/auth/login` and the static UI are unauthenticated; everything else requires a valid token as today.
- S8 Protection: per-username and per-client-IP failed-login throttling (e.g. 5 failures → 5-minute lockout, exponential up to 30 min), constant-ish timing; log every login success/failure/lockout with username, IP and reason (never the password). No LDAP config or disabled → login returns 503 `{"error":"directory login is not configured"}` and the UI offers only the admin token.
- S9 Clients: web and desktop login screen with Usuario + Contraseña (default when directory login is enabled) and a secondary "Usar token de administrador" option; user menu with name, role and Cerrar sesión; viewer role hides/disables mutating actions; Ajustes → Directorio (LDAP) section (admin only) with Probar.

## Tasks
- T1 S4-S8 controld: LDAP settings, login/me/logout, sessions, role enforcement, throttling — route: Go writer, then independent verify (Risk item 2) — implemented (Go writer: S4-S8 done, checks green); independent verify pending
- T2 S9 web: login screen, user menu, viewer gating, Ajustes → Directorio — route: web writer — pending
- T3 S9 desktop: login screen, user menu, viewer gating, Ajustes → Directorio — route: desktop writer — pending
- T4 S5 live test against the real CONTOSO domain (user supplies a test account) — pending
- T5 S1 phase 2: OIDC (Entra ID / Okta / Google) — pending

## Log
- L1 "ok el punto 1 es muy importante, el 3 esta muy bien y deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion  veo que es encesario tener una seccion de los log por agente, que yo pueda ver desde el panel o web los log del mismo agente para asi no tener que entrar a revisar solo que no sea una perdida de conexcion o algo por el estilo, y dime que funcionalidad principal no hace falta, a mira se me ocurrio una, por ejemplo yo deberia de poder ver a nivel bases de datos, hacer un seguimiento a una tabla especifica o hacer una clasificacion o algo por el estilo. aterrizemos la idea de eso de las tablas y vemos el flujo para que todo funcione"
- L2 Decision S2 answered via questionnaire.
- L3 "SIGUE CON EL LOGIN" — start phase 1.
