// Helpers for the per-database row-counts toggle and the derived query result
// shown on access events. Counts belong once to the whole query/batch.

export function rowCountKey(instanceId, databaseName) {
  return String(instanceId ?? "") + "\u0000" + String(databaseName ?? "");
}

export function normalizeRowCounts(data) {
  const items = Array.isArray(data?.items) ? data.items : Array.isArray(data) ? data : [];
  return items.filter(Boolean).map((item) => ({
    instance_id: String(item.instance_id ?? ""),
    database_name: String(item.database_name ?? ""),
    enabled: Boolean(item.enabled),
    enabled_at: item.enabled_at || null,
    script_applied: Boolean(item.script_applied),
    last_batch_at: item.last_batch_at || null,
  }));
}

export function rowCountFor(list, instanceId, databaseName) {
  const key = rowCountKey(instanceId, databaseName);
  for (const item of Array.isArray(list) ? list : []) {
    if (item && rowCountKey(item.instance_id, item.database_name) === key) return item;
  }
  return null;
}

export function upsertRowCount(list, item) {
  const key = rowCountKey(item?.instance_id, item?.database_name);
  const rest = (Array.isArray(list) ? list : []).filter(
    (row) => rowCountKey(row?.instance_id, row?.database_name) !== key
  );
  return item && item.enabled ? [...rest, item] : rest;
}

export function rowCountStatus(item) {
  if (!item || !item.enabled) return "off";
  return item.script_applied ? "applied" : "pending";
}

export function rowCountsPayload(database, enabled) {
  return {
    instance_id: database?.instance_id || "",
    database_name: database?.database_name || "",
    enabled: Boolean(enabled),
  };
}

export function rowCountsScriptPath(database, { download = true } = {}) {
  const params = new URLSearchParams();
  params.set("instance_id", database?.instance_id || "");
  params.set("database_name", database?.database_name || "");
  if (download) params.set("download", "1");
  return "/api/row-counts/script?" + params.toString();
}

// The list-row chip only appears for access rows linked to a unique batch.
// query_unlinked rows never show a number.
export function queryChip(item) {
  if (!item || item.query_unlinked) return null;
  if (item.query_rows === null || item.query_rows === undefined) return null;
  const rows = Number(item.query_rows);
  if (!Number.isFinite(rows)) return null;
  const msRaw = item.query_ms;
  const ms = msRaw === null || msRaw === undefined ? null : Number(msRaw);
  return { rows, ms: ms !== null && Number.isFinite(ms) ? ms : null };
}

export function queryResultView(queryResult) {
  if (!queryResult || typeof queryResult !== "object" || Array.isArray(queryResult)) return null;
  const unlinked = typeof queryResult.unlinked === "string" ? queryResult.unlinked : "";
  if (unlinked) {
    return {
      linked: false,
      unlinked,
      rowsReturned: null,
      rowsAffected: null,
      durationMs: null,
      tables: [],
      linkedEvents: [],
      batchId: "",
      batchOccurredAt: null,
    };
  }
  if (
    queryResult.rows_returned === undefined &&
    queryResult.rows_affected === undefined &&
    queryResult.duration_ms === undefined &&
    !Array.isArray(queryResult.tables)
  ) {
    return null;
  }
  const num = (value) => {
    if (value === null || value === undefined) return null;
    const n = Number(value);
    return Number.isFinite(n) ? n : null;
  };
  const tables = (Array.isArray(queryResult.tables) ? queryResult.tables : [])
    .map((table) => String(table ?? "").trim())
    .filter(Boolean);
  const linkedEvents = [
    queryResult.linked_events,
    queryResult.linked_access_events,
    queryResult.access_events,
    queryResult.linkedEvents,
    queryResult.events,
  ].find((value) => Array.isArray(value)) || [];
  return {
    linked: true,
    unlinked: "",
    rowsReturned: num(queryResult.rows_returned),
    rowsAffected: num(queryResult.rows_affected),
    durationMs: num(queryResult.duration_ms),
    tables,
    linkedEvents,
    batchId: typeof queryResult.batch_id === "string" ? queryResult.batch_id : "",
    batchOccurredAt: queryResult.batch_occurred_at || null,
  };
}

// Show returned rows and/or affected rows as applicable: a zero count is
// hidden when the other count is positive.
export function queryResultRowsView(view) {
  if (!view || !view.linked) return { returned: null, affected: null };
  const r = view.rowsReturned;
  const a = view.rowsAffected;
  const showReturned = r !== null && (r > 0 || a === null || a <= 0);
  const showAffected = a !== null && (a > 0 || r === null || r <= 0);
  return { returned: showReturned ? r : null, affected: showAffected ? a : null };
}
