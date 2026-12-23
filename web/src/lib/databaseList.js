// The rows of the Databases view: the inventory list (with each database's state)
// merged with the databases seen in audit events.
export const UNREADABLE = ["no_permission", "offline", "error"];
export const STATE_FILTERS = ["all", "read", "unreadable", ...UNREADABLE, "system", "unknown"];

const dbKey = (instanceId, databaseName) => instanceId + "\u0000" + databaseName;
const list = (value) => (Array.isArray(value) ? value.filter((item) => item?.instance_id && item.database_name) : []);
const count = (value) => (Number.isFinite(Number(value)) ? Number(value) : 0);

export function mergeDatabases(inventory, events) {
  const map = new Map();
  const reported = new Set();
  let hasStates = false;
  for (const raw of list(inventory)) {
    const key = dbKey(raw.instance_id, raw.database_name);
    const status = raw.status || "";
    const updated = raw.updated_at || "";
    if (status) hasStates = true;
    if (raw.reported_at) reported.add(raw.instance_id);
    map.set(key, {
      key,
      instance_id: raw.instance_id,
      database_name: raw.database_name,
      status,
      tables: count(raw.tables),
      columns: count(raw.columns),
      updated_at: updated,
      hasInventory: updated !== "",
      // Counts kept from before the database stopped being read.
      stale: updated !== "" && (UNREADABLE.includes(status) || status === "system"),
      event_count: null,
      last_event_at: null,
    });
  }
  for (const raw of list(events)) {
    const key = dbKey(raw.instance_id, raw.database_name);
    let row = map.get(key);
    if (!row) {
      row = {
        key,
        instance_id: raw.instance_id,
        database_name: raw.database_name,
        status: hasStates ? (reported.has(raw.instance_id) ? "not_listed" : "unknown") : "",
        tables: null,
        columns: null,
        updated_at: "",
        hasInventory: false,
        stale: false,
      };
      map.set(key, row);
    }
    row.event_count = count(raw.event_count);
    row.last_event_at = raw.last_event_at || null;
  }
  return Array.from(map.values()).sort(
    (a, b) => a.instance_id.localeCompare(b.instance_id) || a.database_name.localeCompare(b.database_name)
  );
}

// null when the server sends no states.
export function statusCounts(rows) {
  if (!rows.some((row) => row.status)) return null;
  const of = (match) => rows.filter((row) => match(row.status)).length;
  return {
    read: of((s) => s === "read"),
    unreadable: of((s) => UNREADABLE.includes(s)),
    system: of((s) => s === "system"),
    unknown: of((s) => s === "unknown"),
  };
}

export function filterDatabases(rows, { query = "", state = "all" } = {}) {
  const q = query.trim().toLowerCase();
  return rows.filter((row) => {
    if (state !== "all" && !(state === "unreadable" ? UNREADABLE.includes(row.status) : row.status === state)) return false;
    return !q || row.instance_id.toLowerCase().includes(q) || row.database_name.toLowerCase().includes(q);
  });
}
