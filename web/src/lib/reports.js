// Pure helpers for the management reports ("Informes") view: range bounds,
// report/export URLs, decision form validation and the small value adapters
// the screen and its tests share. They never touch the DOM or i18n state.

export const REPORT_RANGES = ["today", "7d", "30d", "custom"];

export const RISK_PRESETS = [
  "brute_force_success",
  "off_hours_permission_change",
  "ddl_by_non_dba",
  "first_access_sensitive",
  "xp_cmdshell_use",
];

export const DECISION_SCOPES = ["principal", "instance", "risk"];

export const DECISION_STATUSES = ["revisado", "justificado", "requiere_accion"];

export const DECISION_COMMENT_MAX = 2000;

// Categories of an audit event, in the order the console shows them.
export const REPORT_CATEGORIES = ["login", "ddl", "dml", "permission", "admin"];

const DAY_MS = 24 * 60 * 60 * 1000;

function iso(ms) {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

// Range bounds for the report API (RFC3339). "today" is the UTC day of `now`
// up to `now`; 7d/30d end at `now`; custom passes the URL bounds through.
export function reportBounds(range, from = "", to = "", now = Date.now()) {
  if (range === "custom") return { from: from || "", to: to || "" };
  const days = range === "30d" ? 30 : range === "7d" ? 7 : 0;
  const start = days ? now - days * DAY_MS : Date.UTC(...utcDay(now));
  return { from: iso(start), to: iso(now) };
}

function utcDay(ms) {
  const d = new Date(ms);
  return [d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()];
}

export function rangeLabelKey(range) {
  return REPORT_RANGES.includes(range) ? "range." + range : "range.today";
}

function baseParams(bounds) {
  const params = new URLSearchParams();
  if (bounds?.from) params.set("from", bounds.from);
  if (bounds?.to) params.set("to", bounds.to);
  return params;
}

// Value of the principal filter a typed draft applies: trimmed, and empty
// means "no filter" so the URL drops the parameter.
export function principalFilter(value) {
  return String(value ?? "").trim();
}

// Path of one report endpoint with the filters it accepts.
export function reportPath(kind, filters = {}, bounds = {}) {
  const params = baseParams(bounds);
  if (filters.instance) params.set("instance", filters.instance);
  if (kind === "principal" && filters.principal) params.set("principal", filters.principal);
  if (kind === "risk") {
    if (filters.preset) params.set("preset", filters.preset);
    if (filters.timezone) params.set("timezone", filters.timezone);
    if (filters.dba) params.set("dba", filters.dba);
  } else if (kind !== "principal" && kind !== "instance") {
    throw new Error("unknown report kind: " + kind);
  }
  const qs = params.toString();
  return "/api/reports/" + kind + (qs ? "?" + qs : "");
}

// Path of the CSV/PDF export of a report, with the same filters as the screen.
export function exportPath(kind, format, filters = {}, bounds = {}) {
  const params = new URLSearchParams();
  params.set("kind", kind);
  params.set("format", format);
  for (const [key, value] of baseParams(bounds)) params.set(key, value);
  if (filters.instance) params.set("instance", filters.instance);
  if (kind === "principal" && filters.principal) params.set("principal", filters.principal);
  if (kind === "risk") {
    if (filters.preset) params.set("preset", filters.preset);
    if (filters.timezone) params.set("timezone", filters.timezone);
    if (filters.dba) params.set("dba", filters.dba);
  }
  return "/api/reports/export?" + params.toString();
}

// Name of an exported report, the same the server sends as attachment: the UTC
// day of each bound.
export function reportFileName(kind, format, bounds = {}) {
  const day = (value) => new Date(value).toISOString().slice(0, 10);
  return kind + "-" + day(bounds.from) + "-" + day(bounds.to) + "." + format;
}

// Subject a decision is saved against for the active report.
export function decisionSubject(scope, filters = {}) {
  if (scope === "principal") return filters.principal || "";
  if (scope === "instance") return filters.instance || "*";
  if (scope === "risk") return filters.preset || "";
  return "";
}

// Where a saved decision takes the reader: the tab and report filters to open.
export function decisionJump(decision) {
  const subject = String(decision?.subject ?? "");
  if (decision?.scope === "principal") return { tab: "principal", patch: { principal: subject } };
  if (decision?.scope === "instance") {
    return { tab: "instance", patch: { instance: subject === "*" ? "" : subject } };
  }
  if (decision?.scope === "risk") return { tab: "risk", patch: { preset: subject } };
  return null;
}

// Form validation: a known status and a trimmed comment of at most 2000 chars.
export function validateDecision({ status = "", comment = "" } = {}) {
  if (!DECISION_STATUSES.includes(status)) {
    return { ok: false, error: "reports.decision.errorStatus" };
  }
  const text = String(comment ?? "").trim();
  if (Array.from(text).length > DECISION_COMMENT_MAX) {
    return { ok: false, error: "reports.decision.errorComment" };
  }
  return { ok: true, status, comment: text };
}

// POST body for a decision; the range is sent only as a complete pair.
export function decisionPayload({ scope, subject, status, comment = "", from = "", to = "" }) {
  const body = {
    scope,
    subject,
    status,
    comment: String(comment ?? "").trim(),
  };
  if (from && to) {
    body.range_from = from;
    body.range_to = to;
  }
  return body;
}

// GET /api/reports/decisions query; pending wins over status on purpose.
export function decisionsPath({
  scope = "",
  subject = "",
  status = "",
  pending = false,
  limit = 0,
  offset = 0,
} = {}) {
  const params = new URLSearchParams();
  if (scope) params.set("scope", scope);
  const text = String(subject ?? "").trim();
  if (text) params.set("subject", text);
  if (pending) params.set("pending", "true");
  else if (status) params.set("status", status);
  if (limit > 0) params.set("limit", String(limit));
  if (offset > 0) params.set("offset", String(offset));
  const qs = params.toString();
  return "/api/reports/decisions" + (qs ? "?" + qs : "");
}

// Percent change with one decimal at most: null means the previous count was
// zero, so there is no percentage to show ("new").
export function changeInfo(value) {
  if (value === null || value === undefined || !Number.isFinite(value)) {
    return { state: "new", text: "" };
  }
  const rounded = Math.round(value * 10) / 10;
  if (rounded === 0) return { state: "flat", text: "0%" };
  return {
    state: rounded > 0 ? "up" : "down",
    text: (rounded > 0 ? "+" : "") + String(rounded) + "%",
  };
}

// Rows of the previous-period comparison: the total plus every category.
export function comparisonRows(previous) {
  if (!previous || typeof previous !== "object") return [];
  const counts = previous.by_category || {};
  const changes = previous.change_percent || {};
  return ["total", ...REPORT_CATEGORIES].map((key) => ({
    key,
    current: key === "total" ? previous.total || 0 : counts[key] || 0,
    change: changes[key] ?? null,
  }));
}

// Chart adapter: the report buckets carry by_category, ActivityChart reads
// one flat key per category. Reports do not split failed events per bucket.
export function trendSeries(points) {
  if (!Array.isArray(points)) return [];
  return points.map((point) => {
    const by_category = point?.by_category || {};
    const row = { t: point?.t, total: point?.total || 0, failed: 0 };
    for (const category of REPORT_CATEGORIES) row[category] = by_category[category] || 0;
    row.by_category = by_category;
    return row;
  });
}

export function presetLabelKey(preset) {
  return RISK_PRESETS.includes(preset) ? "reports.preset." + preset : "";
}

export function statusLabelKey(status) {
  return DECISION_STATUSES.includes(status) ? "reports.decision.status." + status : "";
}

export function decisionStatusClass(status) {
  if (status === "revisado") return "ok";
  if (status === "justificado") return "info";
  if (status === "requiere_accion") return "warn";
  return "";
}
