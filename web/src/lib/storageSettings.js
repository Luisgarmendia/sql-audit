// Pure helpers for Settings → Almacenamiento (hot days, search index, late rows).

export const MAX_HOT_DAYS = 3650;

// Hot days (retention): integer 0..3650, 0 keeps everything. Mirrors the API
// (PATCH /api/storage). `error` is "required" | "integer" | "range".
export function validateHotDays(raw) {
  if (raw === null || raw === undefined) return { ok: false, error: "required" };
  const text = String(raw).trim();
  if (text === "") return { ok: false, error: "required" };
  if (!/^[+-]?\d+$/.test(text)) return { ok: false, error: "integer" };
  const value = Number(text);
  if (value < 0 || value > MAX_HOT_DAYS) return { ok: false, error: "range" };
  return { ok: true, value };
}

// Search index state from GET /api/storage -> { state, key, vars } (i18n key).
export function indexStatus(storage) {
  const state = storage?.search_index_state;
  if (state === "building") {
    const raw = Number(storage?.search_index_percent);
    const percent = Number.isFinite(raw) ? Math.min(100, Math.max(0, Math.round(raw))) : 0;
    return { state, key: "settings.indexBuilding", vars: { percent } };
  }
  if (state === "ready") return { state, key: "settings.indexReady", vars: {} };
  if (state === "unavailable") return { state, key: "settings.indexUnavailable", vars: {} };
  return { state: "unknown", key: "settings.indexUnknown", vars: {} };
}

// Events of already archived days waiting for a late segment.
export function lateRowsStatus(storage) {
  const raw = Number(storage?.archive_late_rows);
  const rows = Number.isFinite(raw) && raw > 0 ? Math.floor(raw) : 0;
  return { pending: rows > 0, rows };
}
