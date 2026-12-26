import test from "node:test";
import assert from "node:assert/strict";

const S = await import(new URL("../src/lib/security.js", import.meta.url));
const { securityEn, securityEs } = await import(new URL("../src/lib/i18n.security.js", import.meta.url));

const NOW = Date.parse("2026-05-01T12:00:00Z");

test("security constants and API paths match the contract", () => {
  assert.deepEqual(S.TOKEN_SCOPES, ["read", "admin"]);
  assert.equal(S.AUDIT_DEFAULT_LIMIT, 100);
  assert.equal(S.AUDIT_MAX_LIMIT, 500);
  assert.equal(S.TOKEN_NAME_MAX, 100);
  assert.equal(S.EXPIRY_DAYS_MIN, 1);
  assert.equal(S.EXPIRY_DAYS_MAX, 3650);
  assert.equal(S.tokensPath(), "/api/auth/tokens");
  assert.equal(S.tokenPath("t 1"), "/api/auth/tokens/t%201");
  assert.equal(S.tokenRotatePath("t/1"), "/api/auth/tokens/t%2F1/rotate");
  assert.equal(S.sessionsPath(), "/api/auth/sessions");
  assert.equal(S.sessionPath("s1"), "/api/auth/sessions/s1");
  assert.equal(S.auditUrl(), "/api/auth/audit");
});

test("token expiry accepts future RFC 3339 or days and rejects bad values", () => {
  assert.deepEqual(S.expiryFromDays("", NOW), { ok: true, value: null, error: "" });
  assert.deepEqual(S.expiryFromDays(null, NOW), { ok: true, value: null, error: "" });
  assert.deepEqual(S.expiryFromDays("30", NOW), {
    ok: true,
    value: "2026-05-31T12:00:00Z",
    error: "",
  });
  for (const days of ["0", "-1", "1.5", "3651", "abc"]) {
    assert.deepEqual(S.expiryFromDays(days, NOW), {
      ok: false,
      value: null,
      error: "security.err.expiryDays",
    }, String(days));
  }

  assert.deepEqual(S.validateExpiry("", NOW), { ok: true, value: null, error: "" });
  assert.deepEqual(S.validateExpiry("2026-05-02T10:00:00+02:00", NOW), {
    ok: true,
    value: "2026-05-02T08:00:00Z",
    error: "",
  });
  for (const value of ["tomorrow", "2026-05-02", "2026-05-02T10:00:00"]) {
    assert.deepEqual(S.validateExpiry(value, NOW), {
      ok: false,
      value: null,
      error: "security.err.expiryInvalid",
    }, value);
  }
  assert.deepEqual(S.validateExpiry("2026-05-01T12:00:00Z", NOW), {
    ok: false,
    value: null,
    error: "security.err.expiryPast",
  });
  assert.deepEqual(S.validateExpiry("2026-04-30T12:00:00Z", NOW), {
    ok: false,
    value: null,
    error: "security.err.expiryPast",
  });

  assert.deepEqual(S.resolveTokenExpiry({ expiry_mode: "never" }, NOW), {
    ok: true,
    value: null,
    errors: {},
  });
  assert.deepEqual(S.resolveTokenExpiry({ expiry_mode: "days", expires_days: "7" }, NOW), {
    ok: true,
    value: "2026-05-08T12:00:00Z",
    errors: {},
  });
  assert.deepEqual(S.resolveTokenExpiry({ expiry_mode: "days", expires_days: "" }, NOW), {
    ok: false,
    value: null,
    errors: { expires_days: "security.err.expiryDays" },
  });
  assert.deepEqual(S.resolveTokenExpiry({ expiry_mode: "date", expires_at: "" }, NOW), {
    ok: false,
    value: null,
    errors: { expires_at: "security.err.expiryInvalid" },
  });
  assert.deepEqual(
    S.resolveTokenExpiry({ expiry_mode: "date", expires_at: "2026-04-01T00:00:00Z" }, NOW),
    { ok: false, value: null, errors: { expires_at: "security.err.expiryPast" } },
  );
});

test("token form validation mirrors the server contract", () => {
  assert.deepEqual(
    S.validateTokenForm({ name: " CI ", scope: "read", expiry_mode: "never" }, NOW),
    {
      ok: true,
      errors: {},
      payload: { name: "CI", scope: "read", expires_at: null },
    },
  );
  assert.deepEqual(
    S.validateTokenForm({
      name: "ops", scope: "admin", expiry_mode: "date", expires_at: "2026-06-01T00:00:00Z",
    }, NOW),
    {
      ok: true,
      errors: {},
      payload: { name: "ops", scope: "admin", expires_at: "2026-06-01T00:00:00Z" },
    },
  );

  const invalid = S.validateTokenForm(
    { name: " ", scope: "root", expiry_mode: "days", expires_days: "0" },
    NOW,
  );
  assert.equal(invalid.ok, false);
  assert.deepEqual(invalid.errors, {
    name: "security.err.nameRequired",
    scope: "security.err.scope",
    expires_days: "security.err.expiryDays",
  });
  assert.equal(
    S.validateTokenForm({ name: "x".repeat(S.TOKEN_NAME_MAX + 1), scope: "read" }, NOW).errors.name,
    "security.err.nameTooLong",
  );
  assert.deepEqual(S.validateTokenForm(null, NOW).errors, {
    name: "security.err.nameRequired",
    scope: "security.err.scope",
  });
});

test("token rows map the API response and compute state without leaking secrets", () => {
  const res = {
    tokens: [
      {
        id: "t1", name: "ci", scope: "read", created_at: "2026-05-01T10:00:00Z",
        expires_at: "2999-01-01T00:00:00Z", revoked_at: null, last_used_at: "2026-05-02T09:00:00Z",
        secret: "sqlaudit_pat_leak",
      },
      {
        id: "t2", name: "ops", scope: "admin", created_at: "2026-04-01T10:00:00Z",
        expires_at: null, revoked_at: "2026-04-15T10:00:00Z", last_used_at: null,
      },
      {
        id: "t3", name: "old", scope: "read", created_at: "2026-01-01T10:00:00Z",
        expires_at: "2026-02-01T10:00:00Z", revoked_at: null, last_used_at: null,
      },
    ],
  };
  const rows = S.mapTokenRows(res, NOW);
  assert.equal(rows.length, 3);
  assert.equal(rows[0].state, "active");
  assert.equal(rows[0].state_key, "security.tokens.state.active");
  assert.equal(rows[0].scope_key, "security.scope.read");
  assert.equal(rows[0].last_used_at, "2026-05-02T09:00:00Z");
  assert.equal(rows[1].state, "revoked");
  assert.equal(rows[1].scope_key, "security.scope.admin");
  assert.equal(rows[1].last_used_at, null);
  assert.equal(rows[2].state, "expired");
  assert.ok(!Object.prototype.hasOwnProperty.call(rows[0], "secret"));
  assert.ok(!JSON.stringify(rows).includes("sqlaudit_pat_leak"));

  assert.deepEqual(S.mapTokens(null), []);
  assert.deepEqual(S.mapTokens({ tokens: "x" }), []);
  assert.deepEqual(S.mapToken({ id: 1, name: 2, scope: "root" }), {
    id: "",
    name: "",
    scope: "read",
    created_at: "",
    expires_at: null,
    revoked_at: null,
    last_used_at: null,
  });
  assert.equal(S.scopeLabelKey("admin"), "security.scope.admin");
  assert.equal(S.scopeLabelKey("read"), "security.scope.read");
  assert.equal(S.tokenStateKey("revoked"), "security.tokens.state.revoked");
  // Invalid expiry dates never mark a token as expired.
  assert.equal(S.tokenState({ expires_at: "not-a-date" }, NOW), "active");
});

test("session rows map the API response and expose labels", () => {
  const res = {
    sessions: [
      {
        id: "s1", username: "ana", display_name: "Ana Pérez", role: "admin",
        created_at: "2026-05-01T10:00:00Z", expires_at: "2026-05-01T18:00:00Z",
        last_seen_at: "2026-05-01T11:00:00Z", current: true,
      },
      {
        id: "s2", username: "luis", display_name: "", role: "viewer",
        created_at: "2026-05-01T09:00:00Z", expires_at: null, last_seen_at: null,
      },
    ],
  };
  const rows = S.mapSessions(res);
  assert.equal(rows.length, 2);
  assert.deepEqual(rows[0], {
    id: "s1", username: "ana", display_name: "Ana Pérez", role: "admin",
    created_at: "2026-05-01T10:00:00Z", expires_at: "2026-05-01T18:00:00Z",
    last_seen_at: "2026-05-01T11:00:00Z", current: true,
  });
  assert.equal(rows[1].current, false);
  assert.equal(S.sessionLabel(rows[0]), "Ana Pérez");
  assert.equal(S.sessionLabel(rows[1]), "luis");
  assert.equal(S.sessionLabel({}), "—");
  assert.equal(S.sessionRoleKey("viewer"), "auth.roleViewer");
  assert.equal(S.sessionRoleKey("admin"), "auth.roleAdmin");
  assert.equal(S.sessionRoleKey("other"), "auth.roleAdmin");
  assert.deepEqual(S.mapSessions(null), []);
  assert.deepEqual(S.mapSessions({ sessions: 1 }), []);
  assert.deepEqual(S.mapSession({ id: 1, username: 2, current: "yes" }), {
    id: "",
    username: "",
    display_name: "",
    role: "admin",
    created_at: null,
    expires_at: null,
    last_seen_at: null,
    current: false,
  });
});

test("audit query builder clamps the limit and uses the cursor", () => {
  assert.equal(S.auditLimitClamp(undefined), 100);
  assert.equal(S.auditLimitClamp(""), 100);
  assert.equal(S.auditLimitClamp("abc"), 100);
  assert.equal(S.auditLimitClamp(0), 1);
  assert.equal(S.auditLimitClamp(-5), 1);
  assert.equal(S.auditLimitClamp(900), 500);
  assert.equal(S.auditLimitClamp("250"), 250);
  assert.equal(S.auditLimitClamp(12.9), 12);
  assert.equal(S.buildAuditPath(), "/api/auth/audit?limit=100");
  assert.equal(S.buildAuditPath({ limit: 900 }), "/api/auth/audit?limit=500");
  assert.equal(S.buildAuditPath({ limit: 100, before_id: 4 }), "/api/auth/audit?limit=100&before_id=4");
  assert.equal(S.buildAuditPath({ limit: 100, before_id: "0" }), "/api/auth/audit?limit=100");
  assert.equal(S.buildAuditPath({ limit: 100, before_id: "x" }), "/api/auth/audit?limit=100");
  assert.equal(S.buildAuditPath({ limit: 100, before_id: 1.5 }), "/api/auth/audit?limit=100");
});

test("audit entries map the page response and expose the cursor", () => {
  const page = {
    entries: [
      { id: 5, at: "2026-05-01T12:00:00Z", actor: "admin", method: "POST", path: "/api/auth/tokens", status: 201 },
      { id: 4, at: "2026-05-01T11:00:00Z", actor: "ana", method: "DELETE", path: "/api/auth/sessions/s2", status: 200 },
    ],
    has_more: true,
  };
  assert.deepEqual(S.mapAuditPage(page), page);
  assert.deepEqual(S.mapAuditPage(null), { entries: [], has_more: false });
  assert.deepEqual(S.mapAuditPage({ entries: "x", has_more: "yes" }), { entries: [], has_more: false });
  assert.deepEqual(S.mapAuditEntry({ id: "x", status: "200" }), {
    id: 0,
    at: "",
    actor: "",
    method: "",
    path: "",
    status: 0,
  });
  assert.equal(S.auditCursor(page.entries), 4);
  assert.equal(S.auditCursor([]), null);
  assert.equal(S.auditCursor([{ id: 0 }]), null);
});

test("security i18n dictionaries have ES/EN key parity and core labels", () => {
  assert.deepEqual(Object.keys(securityEn).sort(), Object.keys(securityEs).sort());
  for (const [name, dict] of [["en", securityEn], ["es", securityEs]]) {
    for (const [key, value] of Object.entries(dict)) {
      assert.equal(typeof value, "string", name + " " + key);
      assert.ok(value.length > 0, name + " empty " + key);
    }
  }
  assert.equal(securityEs["security.title"], "Seguridad");
  assert.equal(securityEn["security.title"], "Security");
  assert.equal(securityEs["security.scope.read"], "Lectura");
  assert.equal(securityEn["security.scope.read"], "Read");
  assert.equal(securityEs["security.scope.admin"], "Admin");
  assert.equal(securityEn["security.scope.admin"], "Admin");
  assert.equal(
    securityEs["security.secret.warning"],
    "Copia el secreto ahora: no se mostrará de nuevo.",
  );
  assert.equal(
    securityEn["security.secret.warning"],
    "Copy the secret now: it will not be shown again.",
  );
});

test("MFA helpers map state, validate codes, map enrollment and otpauth display", () => {
  assert.equal(S.mfaPath(), "/api/auth/mfa");
  assert.equal(S.mfaEnrollPath(), "/api/auth/mfa/enroll");
  assert.equal(S.mfaConfirmPath(), "/api/auth/mfa/confirm");
  assert.equal(S.mfaDisablePath(), "/api/auth/mfa/disable");
  assert.equal(S.supportsMfa("ldap"), true);
  for (const method of ["admin_token", "api_token", "", null, undefined, "LDAP"]) {
    assert.equal(S.supportsMfa(method), false, String(method));
  }

  assert.deepEqual(S.mapMfaState({ enrolled: true, pending: false, secret: "leak" }), {
    enrolled: true,
    pending: false,
  });
  assert.ok(!JSON.stringify(S.mapMfaState({ enrolled: true, secret: "leak" })).includes("leak"));
  assert.deepEqual(S.mapMfaState({ enrolled: "yes", pending: 1 }), { enrolled: false, pending: false });
  assert.deepEqual(S.mapMfaState(null), { enrolled: false, pending: false });
  assert.equal(S.mfaStatus({ enrolled: true, pending: true }), "active");
  assert.equal(S.mfaStatus({ enrolled: false, pending: true }), "pending");
  assert.equal(S.mfaStatus({ enrolled: false, pending: false }), "none");
  assert.equal(S.mfaStateKey("active"), "security.mfa.state.active");
  assert.equal(S.mfaStateKey("pending"), "security.mfa.state.pending");
  assert.equal(S.mfaStateKey("none"), "security.mfa.state.none");
  assert.equal(S.mfaStateKey("bogus"), "security.mfa.state.none");

  assert.equal(S.normalizeMfaCode("  123456 \n"), "123456");
  assert.equal(S.normalizeMfaCode(null), "");
  assert.deepEqual(S.validateMfaCode(" abcd-efgh "), {
    ok: true,
    value: "abcd-efgh",
    error: "",
  });
  assert.deepEqual(S.validateMfaCode("   "), {
    ok: false,
    value: "",
    error: "security.err.mfaCodeRequired",
  });

  assert.deepEqual(S.validateMfaPassword(""), {
    ok: false,
    value: "",
    error: "security.err.mfaPasswordRequired",
  });
  assert.deepEqual(S.validateMfaPassword(null), {
    ok: false,
    value: "",
    error: "security.err.mfaPasswordRequired",
  });
  assert.deepEqual(S.validateMfaPassword(" p@ss "), {
    ok: true,
    value: " p@ss ",
    error: "",
  });

  assert.deepEqual(
    S.mapMfaEnrollment({
      secret: " JBSWY3DPEHPK3PXP ",
      otpauth_uri: " otpauth://totp/SQLAudit:ana?secret=X ",
      recovery_codes: ["a", "", 3, "b"],
      extra: "ignored",
    }),
    {
      secret: "JBSWY3DPEHPK3PXP",
      otpauth_uri: "otpauth://totp/SQLAudit:ana?secret=X",
      recovery_codes: ["a", "b"],
    },
  );
  assert.deepEqual(S.mapMfaEnrollment(null), { secret: "", otpauth_uri: "", recovery_codes: [] });
  assert.equal(S.otpauthDisplay("  otpauth://totp/SQL?secret=X  "), "otpauth://totp/SQL?secret=X");
  assert.equal(S.otpauthDisplay("https://example.invalid/"), "");
  assert.equal(S.otpauthDisplay(null), "");

  assert.equal(S.mfaErrorKey("invalid code"), "security.mfa.invalidCode");
  assert.equal(S.mfaErrorKey("no pending enrollment"), "security.mfa.noPending");
  assert.equal(S.mfaErrorKey("mfa is not enrolled"), "security.mfa.notEnrolled");
  assert.equal(S.mfaErrorKey("mfa is already enrolled"), "security.mfa.alreadyEnrolled");
  assert.equal(S.mfaErrorKey("invalid username or password"), "security.mfa.wrongPassword");
  assert.equal(S.mfaErrorKey("too many failed attempts; try again later"), "security.mfa.lockedOut");
  assert.equal(S.mfaErrorKey("boom"), "");

  assert.equal(S.loginMfaCode(401, { error: "mfa_required" }), "mfa_required");
  assert.equal(S.loginMfaCode(401, { error: "mfa_invalid" }), "mfa_invalid");
  assert.equal(S.loginMfaCode(401, { error: "invalid credentials" }), "");
  assert.equal(S.loginMfaCode(429, { error: "mfa_required" }), "");
  assert.equal(S.loginMfaCode(401, null), "");
});

test("MFA i18n dictionaries have ES/EN labels for status and actions", () => {
  assert.deepEqual(Object.keys(securityEn).sort(), Object.keys(securityEs).sort());
  assert.equal(securityEs["security.mfa.title"], "Autenticación en dos pasos (MFA)");
  assert.equal(securityEn["security.mfa.title"], "Two-factor authentication (MFA)");
  assert.equal(securityEs["security.mfa.state.active"], "Activa");
  assert.equal(securityEn["security.mfa.state.active"], "Active");
  assert.equal(securityEs["security.mfa.state.pending"], "Pendiente");
  assert.equal(securityEn["security.mfa.state.pending"], "Pending");
  assert.equal(securityEs["security.mfa.state.none"], "No activada");
  assert.equal(securityEn["security.mfa.state.none"], "Not enabled");
  assert.equal(securityEs["security.mfa.enroll"], "Activar");
  assert.equal(securityEn["security.mfa.enroll"], "Enable");
  assert.equal(securityEs["security.mfa.disable"], "Desactivar");
  assert.equal(securityEn["security.mfa.disable"], "Disable");
  assert.equal(securityEs["security.mfa.ldapOnly"], "Solo disponible para sesiones de directorio (LDAP).");
  assert.equal(securityEs["security.mfa.passwordLabel"], "Contraseña de la cuenta");
  assert.equal(securityEn["security.mfa.passwordLabel"], "Account password");
  assert.equal(securityEs["security.mfa.wrongPassword"], "Contraseña de la cuenta incorrecta");
  assert.equal(securityEn["security.mfa.wrongPassword"], "Incorrect account password");
  assert.equal(securityEs["security.mfa.lockedOutWait"], "Demasiados intentos fallidos. Inténtalo de nuevo en {wait}");
  assert.equal(securityEn["security.mfa.lockedOutWait"], "Too many failed attempts. Try again in {wait}");
  assert.equal(securityEs["security.err.mfaPasswordRequired"], "Introduce la contraseña de tu cuenta");
  assert.equal(securityEn["security.err.mfaPasswordRequired"], "Enter your account password");
  assert.equal(
    securityEs["security.mfa.sessionChanged"],
    "La sesión se cerró porque cambió la MFA. Vuelve a iniciar sesión.",
  );
  assert.equal(
    securityEn["security.mfa.sessionChanged"],
    "Your session ended because MFA changed. Sign in again.",
  );
});
