// Pure helpers for Settings → Security: API tokens, active sessions and the
// administrator audit trail. No Svelte or i18n imports so they run under
// node --test.

export const TOKEN_SCOPES = ["read", "admin"];
export const TOKEN_NAME_MAX = 100;
export const EXPIRY_DAYS_MIN = 1;
export const EXPIRY_DAYS_MAX = 3650;
export const AUDIT_DEFAULT_LIMIT = 100;
export const AUDIT_MAX_LIMIT = 500;

const DAY_MS = 86400000;
// RFC 3339 instant with an explicit UTC or numeric offset.
const RFC3339_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/;

function text(value) {
  return typeof value === "string" ? value : "";
}

function intOrNull(value) {
  if (typeof value === "number" && Number.isFinite(value)) {
    return Number.isInteger(value) ? value : null;
  }
  if (typeof value === "string" && value.trim() !== "") {
    const n = Number(value.trim());
    return Number.isInteger(n) ? n : null;
  }
  return null;
}

function positiveId(value) {
  const n = intOrNull(value);
  return n !== null && n > 0 ? n : null;
}

export function tokensPath() {
  return "/api/auth/tokens";
}

export function tokenPath(id) {
  return "/api/auth/tokens/" + encodeURIComponent(text(id));
}

export function tokenRotatePath(id) {
  return "/api/auth/tokens/" + encodeURIComponent(text(id)) + "/rotate";
}

export function sessionsPath() {
  return "/api/auth/sessions";
}

export function sessionPath(id) {
  return "/api/auth/sessions/" + encodeURIComponent(text(id));
}

export function auditUrl() {
  return "/api/auth/audit";
}

// RFC 3339 of `now + days`, or error key when the day count is not a whole
// number in the allowed range. Empty means no expiry.
export function expiryFromDays(days, now = Date.now()) {
  if (days === "" || days === null || days === undefined) {
    return { ok: true, value: null, error: "" };
  }
  const n = intOrNull(days);
  if (n === null || n < EXPIRY_DAYS_MIN || n > EXPIRY_DAYS_MAX) {
    return { ok: false, value: null, error: "security.err.expiryDays" };
  }
  const value = new Date(now + n * DAY_MS).toISOString().replace(/\.\d{3}Z$/, "Z");
  return { ok: true, value, error: "" };
}

// Validate an optional RFC 3339 instant that must be in the future.
export function validateExpiry(value, now = Date.now()) {
  const raw = text(value).trim();
  if (raw === "") return { ok: true, value: null, error: "" };
  const ms = Date.parse(raw);
  if (!RFC3339_RE.test(raw) || Number.isNaN(ms)) {
    return { ok: false, value: null, error: "security.err.expiryInvalid" };
  }
  if (ms <= now) {
    return { ok: false, value: null, error: "security.err.expiryPast" };
  }
  const normalized = new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
  return { ok: true, value: normalized, error: "" };
}

// Resolve the three create-form expiry modes into a single RFC 3339 value or
// null (never expires).
export function resolveTokenExpiry(input = {}, now = Date.now()) {
  const src = input && typeof input === "object" ? input : {};
  let mode = src.expiry_mode;
  if (mode !== "never" && mode !== "days" && mode !== "date") {
    if (src.expires_days !== undefined && src.expires_days !== "") mode = "days";
    else if (src.expires_at !== undefined && src.expires_at !== "") mode = "date";
    else mode = "never";
  }
  if (mode === "never") return { ok: true, value: null, errors: {} };
  if (mode === "days") {
    const raw = text(src.expires_days ?? "").trim();
    if (raw === "") {
      return { ok: false, value: null, errors: { expires_days: "security.err.expiryDays" } };
    }
    const res = expiryFromDays(src.expires_days, now);
    return { ok: res.ok, value: res.ok ? res.value : null, errors: res.ok ? {} : { expires_days: res.error } };
  }
  const raw = text(src.expires_at).trim();
  if (raw === "") {
    return { ok: false, value: null, errors: { expires_at: "security.err.expiryInvalid" } };
  }
  const res = validateExpiry(raw, now);
  return { ok: res.ok, value: res.ok ? res.value : null, errors: res.ok ? {} : { expires_at: res.error } };
}

// POST /api/auth/tokens form check; the errors hold i18n keys.
export function validateTokenForm(form = {}, now = Date.now()) {
  const f = form && typeof form === "object" ? form : {};
  const name = text(f.name).trim();
  const scope = text(f.scope);
  const errors = {};
  if (name === "") errors.name = "security.err.nameRequired";
  else if (name.length > TOKEN_NAME_MAX) errors.name = "security.err.nameTooLong";
  if (!TOKEN_SCOPES.includes(scope)) errors.scope = "security.err.scope";
  const expiry = resolveTokenExpiry(
    { expiry_mode: f.expiry_mode, expires_days: f.expires_days, expires_at: f.expires_at },
    now,
  );
  Object.assign(errors, expiry.errors);
  return {
    ok: Object.keys(errors).length === 0,
    errors,
    payload: { name, scope, expires_at: expiry.value ?? null },
  };
}

export function scopeLabelKey(scope) {
  return scope === "admin" ? "security.scope.admin" : "security.scope.read";
}

export function tokenStateKey(state) {
  return "security.tokens.state." + state;
}

// Contract fields only: a secret is never carried in list rows.
export function mapToken(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    id: text(src.id),
    name: text(src.name),
    scope: TOKEN_SCOPES.includes(src.scope) ? src.scope : "read",
    created_at: text(src.created_at),
    expires_at: text(src.expires_at) || null,
    revoked_at: text(src.revoked_at) || null,
    last_used_at: text(src.last_used_at) || null,
  };
}

export function mapTokens(res) {
  const src = res && typeof res === "object" && !Array.isArray(res) ? res : {};
  return Array.isArray(src.tokens) ? src.tokens.map(mapToken) : [];
}

export function tokenState(token, now = Date.now()) {
  const src = token && typeof token === "object" ? token : {};
  if (text(src.revoked_at)) return "revoked";
  if (text(src.expires_at)) {
    const ms = Date.parse(src.expires_at);
    if (!Number.isNaN(ms) && ms <= now) return "expired";
  }
  return "active";
}

// List rows with the computed state and i18n keys used by the table.
export function mapTokenRows(res, now = Date.now()) {
  return mapTokens(res).map((row) => {
    const state = tokenState(row, now);
    return {
      ...row,
      state,
      state_key: tokenStateKey(state),
      scope_key: scopeLabelKey(row.scope),
    };
  });
}

export function mapSession(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    id: text(src.id),
    username: text(src.username),
    display_name: text(src.display_name),
    role: src.role === "viewer" ? "viewer" : "admin",
    created_at: text(src.created_at) || null,
    expires_at: text(src.expires_at) || null,
    last_seen_at: text(src.last_seen_at) || null,
    current: src.current === true,
  };
}

export function mapSessions(res) {
  const src = res && typeof res === "object" && !Array.isArray(res) ? res : {};
  return Array.isArray(src.sessions) ? src.sessions.map(mapSession) : [];
}

export function sessionLabel(session) {
  const row = mapSession(session);
  return row.display_name || row.username || "—";
}

export function sessionRoleKey(role) {
  return role === "viewer" ? "auth.roleViewer" : "auth.roleAdmin";
}

// GET /api/auth/audit limit: whole number clamped to 1..500, default 100.
export function auditLimitClamp(value) {
  let n;
  if (typeof value === "number" && Number.isFinite(value)) {
    n = Math.trunc(value);
  } else if (typeof value === "string" && value.trim() !== "") {
    const parsed = Number(value.trim());
    if (!Number.isFinite(parsed)) return AUDIT_DEFAULT_LIMIT;
    n = Math.trunc(parsed);
  } else {
    return AUDIT_DEFAULT_LIMIT;
  }
  if (n < 1) return 1;
  if (n > AUDIT_MAX_LIMIT) return AUDIT_MAX_LIMIT;
  return n;
}

export function buildAuditPath({ limit, before_id } = {}) {
  let path = auditUrl() + "?limit=" + auditLimitClamp(limit);
  const cursor = positiveId(before_id);
  if (cursor !== null) path += "&before_id=" + cursor;
  return path;
}

export function mapAuditEntry(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const id = typeof src.id === "number" && Number.isInteger(src.id) ? src.id : 0;
  const status = typeof src.status === "number" && Number.isInteger(src.status) ? src.status : 0;
  return {
    id,
    at: text(src.at),
    actor: text(src.actor),
    method: text(src.method),
    path: text(src.path),
    status,
  };
}

export function mapAuditPage(res) {
  const src = res && typeof res === "object" && !Array.isArray(res) ? res : {};
  return {
    entries: Array.isArray(src.entries) ? src.entries.map(mapAuditEntry) : [],
    has_more: src.has_more === true,
  };
}

// Entries are newest first, so the last row is the before_id cursor.
export function auditCursor(entries) {
  if (!Array.isArray(entries) || entries.length === 0) return null;
  const last = entries[entries.length - 1];
  const id = last && last.id;
  return typeof id === "number" && Number.isInteger(id) && id > 0 ? id : null;
}

// ---------- TOTP MFA (LDAP directory sessions only) ----------

export function mfaPath() {
  return "/api/auth/mfa";
}

export function mfaEnrollPath() {
  return "/api/auth/mfa/enroll";
}

export function mfaConfirmPath() {
  return "/api/auth/mfa/confirm";
}

export function mfaDisablePath() {
  return "/api/auth/mfa/disable";
}

// MFA only applies to directory (LDAP) sessions; admin and API tokens cannot enroll.
export function supportsMfa(method) {
  return method === "ldap";
}

// GET /api/auth/mfa carries only the two flags; never keep extra fields.
export function mapMfaState(res) {
  const src = res && typeof res === "object" && !Array.isArray(res) ? res : {};
  return { enrolled: src.enrolled === true, pending: src.pending === true };
}

export function mfaStatus(mfa) {
  const src = mapMfaState(mfa);
  if (src.enrolled) return "active";
  if (src.pending) return "pending";
  return "none";
}

export function mfaStateKey(state) {
  if (state === "active") return "security.mfa.state.active";
  if (state === "pending") return "security.mfa.state.pending";
  return "security.mfa.state.none";
}

export function normalizeMfaCode(value) {
  return text(value).trim();
}

// TOTP codes and recovery codes share the same field; empty is the only local error.
export function validateMfaCode(value) {
  const code = normalizeMfaCode(value);
  if (code === "") return { ok: false, value: "", error: "security.err.mfaCodeRequired" };
  return { ok: true, value: code, error: "" };
}

// Re-authentication password for confirm/disable: kept as typed and never
// trimmed; empty is the only local error.
export function validateMfaPassword(value) {
  const password = typeof value === "string" ? value : "";
  if (password === "") return { ok: false, value: "", error: "security.err.mfaPasswordRequired" };
  return { ok: true, value: password, error: "" };
}

// POST /api/auth/mfa/enroll response: secret, otpauth URI and recovery codes.
export function mapMfaEnrollment(res) {
  const src = res && typeof res === "object" && !Array.isArray(res) ? res : {};
  const recovery = Array.isArray(src.recovery_codes)
    ? src.recovery_codes.filter((code) => typeof code === "string" && code.trim() !== "")
    : [];
  return {
    secret: text(src.secret).trim(),
    otpauth_uri: text(src.otpauth_uri).trim(),
    recovery_codes: recovery,
  };
}

// Only show a well-formed otpauth URI; anything else is treated as absent.
export function otpauthDisplay(uri) {
  const raw = text(uri).trim();
  return raw.startsWith("otpauth://") ? raw : "";
}

// Server error strings from the MFA endpoints mapped to their i18n key.
export function mfaErrorKey(message) {
  switch (text(message).trim()) {
    case "mfa is already enrolled":
      return "security.mfa.alreadyEnrolled";
    case "invalid code":
      return "security.mfa.invalidCode";
    case "no pending enrollment":
      return "security.mfa.noPending";
    case "mfa is not enrolled":
      return "security.mfa.notEnrolled";
    case "invalid username or password":
      return "security.mfa.wrongPassword";
    case "too many failed attempts; try again later":
      return "security.mfa.lockedOut";
    default:
      return "";
  }
}

// Login 401 body error: mfa_required (ask for a code) or mfa_invalid (retry).
export function loginMfaCode(status, body) {
  if (status !== 401) return "";
  const err = body && typeof body === "object" ? text(body.error) : "";
  return err === "mfa_required" || err === "mfa_invalid" ? err : "";
}
