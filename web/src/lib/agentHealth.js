// Pure helpers for the audit-health UI (agents view, dashboard card, sidebar
// badge). Health comes from GET /api/agents (`health`) and /api/overview.

const STATUSES = ["ok", "warn", "critical", "unknown"];
const RANK = { critical: 0, warn: 1, unknown: 2, ok: 3 };
const KNOWN_CODES = [
  "audit_disabled",
  "audit_stopped",
  "read_error",
  "audit_notice",
  "lag",
  "disk_low",
  "no_data",
  "agent_offline",
  "audit_drift",
  "audit_drift_extra",
  "drift_unknown",
  "audit_script_outdated",
  "exclusions_degraded",
  "coverage_at_risk",
  "coverage_exceeded",
  "reading_degraded",
];
// Codes whose server message carries the specific items (what is missing,
// disabled or extra); the UI shows it next to the localized title.
const DETAIL_CODES = [
  "audit_drift",
  "audit_drift_extra",
  "exclusions_degraded",
  "coverage_at_risk",
  "coverage_exceeded",
  "reading_degraded",
  "audit_notice",
];
// Severity of a reason code. lag and disk_low can also be critical past the
// server thresholds; the status chip stays the source for the final status.
const SEVERITY = {
  audit_disabled: "critical",
  audit_stopped: "critical",
  read_error: "critical",
  agent_offline: "critical",
  audit_drift: "critical",
  lag: "warn",
  disk_low: "warn",
  audit_drift_extra: "warn",
  drift_unknown: "warn",
  exclusions_degraded: "warn",
  coverage_at_risk: "warn",
  coverage_exceeded: "critical",
  reading_degraded: "warn",
  audit_notice: "warn",
  audit_script_outdated: "info",
};

// Audit reading modes reported by the agent; empty means unknown (old agent).
const READING_MODE_SEVERITY = {
  per_file: "ok",
  whole_pattern: "warn",
  full_scan_fallback: "warn",
};

// i18n key of a known reading mode; empty when hidden or unknown (raw shown).
export function readingModeLabel(mode) {
  return typeof mode === "string" && Object.hasOwn(READING_MODE_SEVERITY, mode)
    ? "health.readingMode." + mode
    : "";
}

export function readingModeSeverity(mode) {
  return Object.hasOwn(READING_MODE_SEVERITY, mode) ? READING_MODE_SEVERITY[mode] : "unknown";
}

export function reasonSeverity(code) {
  return SEVERITY[code] || "unknown";
}

export function healthStatus(agent) {
  const status = agent?.health?.status;
  return STATUSES.includes(status) ? status : "unknown";
}

function auditsFor(audits, path) {
  const list = Array.isArray(audits) ? audits : [];
  const scoped = path ? list.filter((audit) => audit?.path === path) : [];
  return scoped.length > 0 ? scoped : list;
}

function finiteNumbers(list, key) {
  return list.map((audit) => audit?.[key]).filter((value) => typeof value === "number" && Number.isFinite(value));
}

// Localizable description of one reason: { key, vars, bytes, text }. `key` is
// null when the code is unknown or the measurement is missing; `text` is then
// the server message (Spanish). `bytes` is set for disk reasons (format it).
export function reasonDescriptor(reason, audits) {
  const text = typeof reason?.message === "string" ? reason.message : "";
  const fallback = { key: null, vars: {}, bytes: null, text };
  const code = reason?.code;
  if (!KNOWN_CODES.includes(code)) return fallback;
  const scoped = auditsFor(audits, reason.path);
  if (code === "lag") {
    const lags = finiteNumbers(scoped, "lag_seconds");
    if (lags.length === 0) return fallback;
    return { key: "health.reason.lag", vars: { minutes: Math.round(Math.max(...lags) / 60) }, bytes: null, text };
  }
  if (code === "disk_low") {
    const disks = finiteNumbers(scoped, "disk_free_bytes");
    if (disks.length === 0) return fallback;
    return { key: "health.reason.disk_low", vars: {}, bytes: Math.min(...disks), text };
  }
  if (code === "agent_offline") {
    const match = /(\d+)\s*min/i.exec(text);
    if (!match) return fallback;
    return { key: "health.reason.agent_offline", vars: { minutes: Number(match[1]) }, bytes: null, text };
  }
  if (DETAIL_CODES.includes(code)) {
    const detail = text || undefined;
    return detail === undefined
      ? { key: "health.reason." + code, vars: {}, bytes: null, text }
      : { key: "health.reason." + code, vars: {}, bytes: null, text, detail };
  }
  return { key: "health.reason." + code, vars: {}, bytes: null, text };
}

export function mainReason(health) {
  const reasons = Array.isArray(health?.reasons) ? health.reasons : [];
  if (reasons.length === 0) return null;
  // Most severe first (critical, warn, unknown); the server order breaks ties.
  const rank = { critical: 0, warn: 1, unknown: 2, info: 3 };
  let best = reasons[0];
  for (const reason of reasons) {
    if (rank[reasonSeverity(reason?.code)] < rank[reasonSeverity(best?.code)]) best = reason;
  }
  return reasonDescriptor(best, health.audits);
}

export function filterAgentsByInstance(agents, instanceId) {
  if (!Array.isArray(agents)) return agents;
  return instanceId ? agents.filter((agent) => agent?.instance_id === instanceId) : agents;
}

// Dashboard card model: one row per instance (worst agent wins), worst first.
export function dashboardHealth(agents, instanceId = "") {
  const byInstance = new Map();
  for (const agent of Array.isArray(agents) ? agents : []) {
    const id = agent?.instance_id;
    if (!id || (instanceId && id !== instanceId)) continue;
    const status = healthStatus(agent);
    const current = byInstance.get(id);
    if (current && RANK[current.status] <= RANK[status]) continue;
    byInstance.set(id, {
      instanceId: id,
      agentId: agent.id,
      status,
      reason: mainReason(agent.health),
      reportedAt: agent.health?.reported_at ?? null,
    });
  }
  const rows = [...byInstance.values()].sort(
    (a, b) => RANK[a.status] - RANK[b.status] || a.instanceId.localeCompare(b.instanceId)
  );
  const counts = { ok: 0, warn: 0, critical: 0, unknown: 0 };
  for (const row of rows) counts[row.status]++;
  return { rows, counts, allOk: rows.length > 0 && counts.ok === rows.length };
}

// Followed tables of one agent and whether a platform database specification
// covers them. `available` is false while the list is empty (the agent has not
// reported its specifications, or the report was truncated), so the UI hides it.
// Uncovered tables come first. filter: "all" | "covered" | "uncovered".
export function followedCoverage(health, { filter = "all", query = "" } = {}) {
  const raw = Array.isArray(health?.followed_coverage) ? health.followed_coverage : [];
  const all = raw
    .filter((item) => item && typeof item === "object")
    .map((item) => ({
      instance: item.instance || "",
      database: item.database || "",
      schema: item.schema || "",
      table: item.table || "",
      covered: item.covered_by_spec === true,
      name: [item.database, item.schema, item.table].filter(Boolean).join("."),
    }));
  const covered = all.filter((row) => row.covered).length;
  const needle = typeof query === "string" ? query.trim().toLowerCase() : "";
  const rows = all
    .filter((row) => (filter === "covered" ? row.covered : filter === "uncovered" ? !row.covered : true))
    .filter((row) => !needle || row.name.toLowerCase().includes(needle))
    .sort((a, b) => Number(a.covered) - Number(b.covered) || a.name.localeCompare(b.name));
  return { rows, total: all.length, covered, uncovered: all.length - covered, available: all.length > 0 };
}

// Per-instance agent service name. Mirrors control-plane factory.ServiceSuffix:
// ids that are lowercase-safe and at most 32 bytes are used as is; anything else
// is lowercased, stripped to [a-z0-9_-], truncated and followed by the FNV-1a
// hash of the original id.
const MAX_SUFFIX = 32;
const HASH_LEN = 9;
function safeCode(code) {
  return (code >= 97 && code <= 122) || (code >= 48 && code <= 57) || code === 95 || code === 45;
}
function fnv1a32(bytes) {
  let h = 0x811c9dc5;
  for (const b of bytes) {
    h ^= b;
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}
export function agentServiceSuffix(instanceId) {
  if (typeof instanceId !== "string" || instanceId === "") return "";
  const bytes = new TextEncoder().encode(instanceId);
  const chars = [...instanceId];
  if (bytes.length <= MAX_SUFFIX && chars.every((c) => c.length === 1 && safeCode(c.charCodeAt(0)))) return instanceId;
  let out = "";
  for (const c of chars) {
    if (out.length === MAX_SUFFIX - HASH_LEN) break;
    const code = c.charCodeAt(0);
    if (c.length === 1 && code >= 65 && code <= 90) out += String.fromCharCode(code + 32);
    else if (c.length === 1 && safeCode(code)) out += c;
    else out += "_";
  }
  return out + "-" + fnv1a32(bytes);
}
export function agentServiceName(instanceId) {
  const suffix = agentServiceSuffix(instanceId);
  return suffix ? "SqlAuditAgent$" + suffix : "";
}

// HOST\INSTANCE (named instance) needs an explicit port in the instance form.
export function namedInstanceHint(host, port) {
  const named = typeof host === "string" && host.includes("\\");
  const portMissing = named && String(port ?? "").trim() === "";
  return { named, portMissing };
}

// Count shown on the "Agentes" sidebar badge and behind the status-bar dot.
export function agentsHealthBadge(overview) {
  const h = overview?.agents_health;
  const n = (value) => (Number.isInteger(value) && value > 0 ? value : 0);
  return n(h?.warn) + n(h?.critical);
}
