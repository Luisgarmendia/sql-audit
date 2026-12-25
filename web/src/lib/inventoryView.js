// Pure helpers for the grouped Bases de datos view: instance groups,
// followed-object counters, general-audit notices, follow payloads and
// procedure execution charts.

const AUDIT_CATEGORIES = ["dml", "ddl"];
const HOUR_MS = 60 * 60 * 1000;

export function groupDatabaseRows(rows, instances = []) {
  const list = Array.isArray(rows) ? rows : [];
  const infoList = Array.isArray(instances) ? instances : [];
  const by = new Map();
  for (const row of list) {
    if (!row || !row.instance_id) continue;
    if (!by.has(row.instance_id)) by.set(row.instance_id, []);
    by.get(row.instance_id).push(row);
  }
  return [...by.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([instanceId, groupRows]) => {
      const info = infoList.find((item) => item && item.id === instanceId) || null;
      return {
        instance_id: instanceId,
        name: info?.name || info?.id || instanceId,
        info,
        rows: groupRows,
        read: groupRows.filter((row) => row.status === "read").length,
      };
    });
}

export function followedCountsByDatabase(followed) {
  const counts = new Map();
  for (const item of Array.isArray(followed) ? followed : []) {
    if (!item || !item.instance_id || !item.database_name) continue;
    const key = item.instance_id + "\u0000" + item.database_name;
    counts.set(key, (counts.get(key) || 0) + 1);
  }
  return counts;
}

export function followedCountsByInstance(followed) {
  const counts = new Map();
  for (const item of Array.isArray(followed) ? followed : []) {
    if (!item || !item.instance_id) continue;
    counts.set(item.instance_id, (counts.get(item.instance_id) || 0) + 1);
  }
  return counts;
}

export function missingAuditCategories(instance) {
  const categories = Array.isArray(instance?.categories) ? instance.categories : null;
  if (!categories) return [];
  return AUDIT_CATEGORIES.filter((category) => !categories.includes(category));
}

export function followTableBody(database, table, label = "") {
  const body = {
    instance_id: database?.instance_id || "",
    database_name: database?.database_name || "",
    schema_name: table?.schema_name || "",
    table_name: table?.table_name || "",
    object_type: "table",
  };
  const trimmed = String(label ?? "").trim();
  if (trimmed) body.label = trimmed;
  return body;
}

export function followProcedureBody(database, schemaName, procedureName) {
  return {
    instance_id: database?.instance_id || "",
    database_name: database?.database_name || "",
    schema_name: String(schemaName ?? "").trim() || "dbo",
    table_name: String(procedureName ?? "").trim(),
    object_type: "procedure",
  };
}

export function procedureMetrics(summary) {
  const byAction = Array.isArray(summary?.by_action) ? summary.by_action : [];
  const execute = byAction.find((row) => String(row?.action || "").toUpperCase() === "EXECUTE");
  const count = Number(execute?.count);
  const principals = Array.isArray(summary?.by_principal) ? summary.by_principal : [];
  return {
    executions: Number.isFinite(count) ? count : 0,
    lastExecutionAt: summary?.last_event_at || null,
    accounts: principals.length,
  };
}

export function hourlyExecutionBuckets(events, now = Date.now()) {
  const buckets = Array(24).fill(0);
  const end = Number(now);
  if (!Number.isFinite(end)) return buckets;
  for (const event of Array.isArray(events) ? events : []) {
    const at = Date.parse(event?.occurred_at);
    if (!Number.isFinite(at)) continue;
    const age = end - at;
    if (age < 0 || age >= 24 * HOUR_MS) continue;
    const index = 23 - Math.floor(age / HOUR_MS);
    if (index >= 0 && index < 24) buckets[index] += 1;
  }
  return buckets;
}
