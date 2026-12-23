// Maps the event raw payload to labeled detail rows. Absent keys produce no row.

function parseRaw(raw) {
  if (typeof raw === "string") {
    try {
      raw = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  return raw && typeof raw === "object" && !Array.isArray(raw) ? raw : null;
}

function text(v) {
  if (v == null || typeof v === "object") return "";
  return String(v);
}

// rawFacts returns [{ id, value }] in display order; id maps to the i18n key
// "event.facts.<id>". session_as is hidden when it equals the event principal.
// A row with `key` instead of `value` shows that i18n text.
export function rawFacts(raw, principal, action) {
  const o = parseRaw(raw);
  if (!o) return [];
  const rows = [];
  const add = (id, value) => {
    if (value !== "") rows.push({ id, value });
  };
  const session = text(o.session_server_principal_name);
  if (session !== (principal ?? "")) add("session_as", session);
  add("database_user", text(o.database_principal_name));
  add(
    "target",
    [text(o.target_server_principal_name), text(o.target_database_principal_name)]
      .filter(Boolean)
      .join(", "),
  );
  // SQL Server fills the counts and the duration only on completed batch and
  // RPC events; elsewhere their zero means "not reported".
  const counted = /(BATCH|RPC)_COMPLETED$/.test(action ?? "");
  const at = rows.length;
  let unreported = false;
  for (const [id, field] of [
    ["affected_rows", "affected_rows"],
    ["response_rows", "response_rows"],
    ["duration_ms", "duration_milliseconds"],
  ]) {
    const value = text(o[field]);
    if (!counted && value === "0") unreported = true;
    else add(id, value);
  }
  if (unreported) rows.splice(at, 0, { id: "rows_duration", key: "event.notReported" });
  add("host", text(o.host_name));
  add("transaction", text(o.transaction_id));
  return rows;
}
