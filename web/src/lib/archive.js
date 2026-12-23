// Pure helpers for Settings → Archivo and the archived (consult) audit log.
// Contracts: docs/api/http.md (cold archive settings, days, verify, consult).

export const PUBLIC_KEY_FILENAME = "sqlaudit-archive-public-key.pem";
export const MAX_CONSULT_DAYS = 31;
const DAY_RE = /^\d{4}-\d{2}-\d{2}$/;
const STATUSES = ["verified", "archived", "failed"];
const MAX_PAGE = 500;

function text(value) {
  return typeof value === "string" ? value : "";
}
function count(value) {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0;
}

// Destination must be an absolute local path, a drive path or a UNC share.
// controld probes it for real; this only catches the obvious mistakes early.
// error: "required" | "absolute".
export function validateArchiveForm({ enabled, destination }) {
  if (!enabled) return { ok: true };
  const dest = text(destination).trim();
  if (dest === "") return { ok: false, error: "required" };
  if (!/^([A-Za-z]:[\\/]|\\\\|\/)/.test(dest)) return { ok: false, error: "absolute" };
  return { ok: true };
}

export function keyStatus(settings) {
  const error = text(settings?.key_error);
  return { ok: error === "", error };
}

function mapUnit(item) {
  const src = item && typeof item === "object" ? item : {};
  const segment = count(src.segment);
  const day = text(src.day);
  return {
    id: day + "#" + segment,
    day,
    segment,
    late: segment > 0,
    rows: count(src.rows),
    bytes: count(src.bytes),
    status: STATUSES.includes(src.status) ? src.status : "unknown",
    reason: text(src.reason),
    verifiedAt: text(src.verified_at) || null,
    path: text(src.path),
  };
}

export function mapArchiveDays(res) {
  const items = Array.isArray(res?.items) ? res.items : [];
  const total = typeof res?.total === "number" && Number.isFinite(res.total) ? res.total : items.length;
  return { rows: items.map(mapUnit), total: Array.isArray(res?.items) ? total : 0 };
}

export function archiveDaysPath({ limit = 50, offset = 0 } = {}) {
  const l = Number.isInteger(limit) && limit > 0 ? Math.min(limit, MAX_PAGE) : 50;
  const o = Number.isInteger(offset) && offset > 0 ? offset : 0;
  return "/api/archive/days?limit=" + l + "&offset=" + o;
}

export function archiveVerifyPath(day) {
  return "/api/archive/days/" + encodeURIComponent(day) + "/verify";
}

// POST /api/archive/days/{day}/verify: overall ok is never trusted over the
// files (a failed file always makes the day failed).
export function mapVerifyResult(res) {
  if (!res || typeof res !== "object") return { day: "", ok: false, failed: 0, files: [] };
  const files = (Array.isArray(res.files) ? res.files : []).map((file) => ({
    ...mapUnit({ ...file, day: file?.day ?? res.day }),
    ok: file?.ok === true,
    error: text(file?.error),
    // "not exported": the unit never produced files, so nothing was verified.
    skipped: text(file?.skipped),
  }));
  const failed = files.filter((file) => !file.ok && !file.skipped).length;
  return { day: text(res.day), ok: res.ok === true && failed === 0, failed, files };
}

function parseDay(value) {
  if (!DAY_RE.test(value)) return null;
  const ms = Date.parse(value + "T00:00:00Z");
  if (Number.isNaN(ms) || new Date(ms).toISOString().slice(0, 10) !== value) return null;
  return ms;
}

// Consult range, inclusive, at most 31 days. error: "required" | "invalid" |
// "reversed" | "tooLong".
export function validateConsultRange(from, to) {
  const a = text(from).trim();
  const b = text(to).trim();
  if (a === "" || b === "") return { ok: false, error: "required" };
  const start = parseDay(a);
  const end = parseDay(b);
  if (start === null || end === null) return { ok: false, error: "invalid" };
  if (end < start) return { ok: false, error: "reversed" };
  const days = Math.round((end - start) / 86400000) + 1;
  if (days > MAX_CONSULT_DAYS) return { ok: false, error: "tooLong" };
  return { ok: true, days };
}

// POST /api/archive/consult response -> view state, or null without a session id.
export function consultSession(res) {
  const session = text(res?.session);
  if (session === "") return null;
  return {
    session,
    fromDay: text(res.from_day),
    toDay: text(res.to_day),
    rows: count(res.rows),
    units: Array.isArray(res.units) ? res.units.length : 0,
    expiresAt: text(res.expires_at),
  };
}

export function consultSessionPath(session) {
  return "/api/archive/consult/" + encodeURIComponent(session);
}

export function consultEventsBase(session) {
  return consultSessionPath(session) + "/events";
}

// The session expired (idle 30 min) or was already closed.
export function isSessionGone(err) {
  return err?.status === 404;
}
