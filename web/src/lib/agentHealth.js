// Pure helpers for the audit-health UI (agents view, dashboard card, sidebar
// badge). Health comes from GET /api/agents (`health`) and /api/overview.

const STATUSES = ["ok", "warn", "critical", "unknown"];
const RANK = { critical: 0, warn: 1, unknown: 2, ok: 3 };
const KNOWN_CODES = ["audit_disabled", "audit_stopped", "read_error", "lag", "disk_low", "no_data"];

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
  return { key: "health.reason." + code, vars: {}, bytes: null, text };
}

export function mainReason(health) {
  const reasons = Array.isArray(health?.reasons) ? health.reasons : [];
  if (reasons.length === 0) return null;
  return reasonDescriptor(reasons[0], health.audits);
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

// Count shown on the "Agentes" sidebar badge and behind the status-bar dot.
export function agentsHealthBadge(overview) {
  const h = overview?.agents_health;
  const n = (value) => (Number.isInteger(value) && value > 0 ? value : 0);
  return n(h?.warn) + n(h?.critical);
}
