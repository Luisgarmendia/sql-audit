// Pure helpers for the management reports ("Informes") view: period parameters,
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

// Zone of report requests when neither the URL nor the platform setting names
// one (older server). A zone is always sent.
export const DEFAULT_TIMEZONE = "America/Tegucigalpa";

// Local days a named range covers, today included.
const RANGE_DAYS = { today: 1, "7d": 7, "30d": 30 };
const DAY_MS = 24 * 60 * 60 * 1000;

// The URL's zone, else the platform one.
export function reportZone(value, platform = "") {
  return String(value ?? "").trim() || platform || DEFAULT_TIMEZONE;
}

export function rangeLabelKey(range) {
  return REPORT_RANGES.includes(range) ? "range." + range : "range.today";
}

// Period parameters. The server resolves a named range; only a custom one
// sends from and to. `window` is { range, from, to, timezone }.
function periodParams(window) {
  const params = new URLSearchParams();
  if (window?.range === "custom") {
    if (window.from) params.set("from", window.from);
    if (window.to) params.set("to", window.to);
  } else {
    params.set("range", RANGE_DAYS[window?.range] ? window.range : "today");
  }
  params.set("timezone", reportZone(window?.timezone));
  return params;
}

// Value of the principal filter a typed draft applies: trimmed, and empty
// means "no filter" so the URL drops the parameter.
export function principalFilter(value) {
  return String(value ?? "").trim();
}

// Path of one report endpoint with the filters it accepts.
export function reportPath(kind, filters = {}, window = {}) {
  const params = periodParams(window);
  if (filters.instance) params.set("instance", filters.instance);
  if (kind === "principal" && filters.principal) params.set("principal", filters.principal);
  if (kind === "risk") {
    if (filters.preset) params.set("preset", filters.preset);
    if (filters.dba) params.set("dba", filters.dba);
  } else if (kind !== "principal" && kind !== "instance") {
    throw new Error("unknown report kind: " + kind);
  }
  return "/api/reports/" + kind + "?" + params.toString();
}

// Path of the CSV/PDF export of a report, with the same filters as the screen.
export function exportPath(kind, format, filters = {}, window = {}) {
  const params = new URLSearchParams();
  params.set("kind", kind);
  params.set("format", format);
  for (const [key, value] of periodParams(window)) params.set(key, value);
  if (filters.instance) params.set("instance", filters.instance);
  if (kind === "principal" && filters.principal) params.set("principal", filters.principal);
  if (kind === "risk") {
    if (filters.preset) params.set("preset", filters.preset);
    if (filters.dba) params.set("dba", filters.dba);
  }
  return "/api/reports/export?" + params.toString();
}

// Calendar day of an instant in a zone, as the UTC midnight of that date. A
// zone the browser does not know falls back to UTC: the server rejects it.
function zoneDay(ms, zone) {
  let parts;
  try {
    parts = new Intl.DateTimeFormat("en-US", {
      timeZone: zone,
      year: "numeric",
      month: "numeric",
      day: "numeric",
    }).formatToParts(ms);
  } catch {
    return ms;
  }
  const part = (type) => Number(parts.find((item) => item.type === type).value);
  return Date.UTC(part("year"), part("month") - 1, part("day"));
}

// Name of an exported report, the same the server sends as attachment: local
// days in the zone for a named range, the UTC day of each bound for a custom
// one. It is needed before the request, to open the save picker on the click.
export function reportFileName(kind, format, window = {}, now = Date.now()) {
  const day = (ms) => new Date(ms).toISOString().slice(0, 10);
  let from;
  let to;
  if (window.range === "custom") {
    from = Date.parse(window.from);
    // The server reads a date-only "to" as the end of that day.
    to = Date.parse(window.to) + (/^\d{4}-\d{2}-\d{2}$/.test(window.to) ? DAY_MS : 0);
  } else {
    to = zoneDay(now, reportZone(window.timezone));
    from = to - ((RANGE_DAYS[window.range] || 1) - 1) * DAY_MS;
  }
  return kind + "-" + day(from) + "-" + day(to) + "." + format;
}

// Audit filters for the window a report response resolved.
export function drillRange(range) {
  return { range: "custom", from: range?.from || "", to: range?.to || "" };
}

// Audit filters for one trend bucket [t, end), cut to the report window so the
// audit view lists the events the bar counts.
export function bucketWindow(bucket, range) {
  const later = (a, b) => (Date.parse(b) > Date.parse(a) ? b : a);
  const earlier = (a, b) => (Date.parse(b) < Date.parse(a) ? b : a);
  return { range: "custom", from: later(bucket.t, range?.from), to: earlier(bucket.end, range?.to) };
}

// The per-instance breakdown when the server cut it, else null.
export function instanceTruncation(report) {
  if (!report?.by_instance_truncated) return null;
  return { shown: report.by_instance?.length || 0, total: report.by_instance_total || 0 };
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
    const row = { t: point?.t, end: point?.end, total: point?.total || 0, failed: 0 };
    for (const category of REPORT_CATEGORIES) row[category] = by_category[category] || 0;
    row.by_category = by_category;
    return row;
  });
}

// Text of the risk count line; one match takes the singular.
export function riskCountKey(total) {
  return total === 1 ? "reports.riskCountOne" : "reports.riskCount";
}

// Reason of a risk row in the UI language. The server sends the Spanish text
// in reason_es; an older one does not.
export function reasonText(row, language) {
  return (language === "es" && row?.reason_es) || row?.reason || "";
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
