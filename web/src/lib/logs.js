// Pure helpers for the agent log view: query building, tolerant parsing and
// cursor paging merge. No Svelte or i18n imports so they run under node --test.

export const LOG_LEVELS = ["error", "warn", "info", "debug", "trace"];
export const LOG_PAGE_SIZES = [50, 100, 200, 500];
export const DEFAULT_LOG_LIMIT = 100;
export const MAX_LOG_LIMIT = 500;
export const MAX_LOG_SEARCH = 200;

function asText(value) {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return "";
}

function asNumber(value) {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && value.trim() !== "") {
    const n = Number(value);
    if (Number.isFinite(n)) return n;
  }
  return null;
}

// normalizeLevel keeps only the levels the API accepts; "" means no filter.
export function normalizeLevel(value) {
  if (typeof value !== "string") return "";
  const level = value.trim().toLowerCase();
  return LOG_LEVELS.includes(level) ? level : "";
}

// normalizeLogLimit mirrors the API: default 100, max 500.
export function normalizeLogLimit(value) {
  const n = asNumber(value);
  if (n === null || n <= 0) return DEFAULT_LOG_LIMIT;
  return Math.min(Math.floor(n), MAX_LOG_LIMIT);
}

// buildLogsQuery builds GET /api/logs with the filters that are set. `before`
// is the opaque id of the last item of the previous page.
export function buildLogsQuery({
  instanceId = "",
  level = "",
  search = "",
  limit = DEFAULT_LOG_LIMIT,
  before = "",
} = {}) {
  const params = new URLSearchParams();
  const instance = asText(instanceId).trim();
  if (instance) params.set("instance_id", instance);
  const normalized = normalizeLevel(level);
  if (normalized) params.set("level", normalized);
  const q = asText(search).trim();
  if (q) params.set("q", q);
  params.set("limit", String(normalizeLogLimit(limit)));
  const cursor = asText(before).trim();
  if (cursor) params.set("before", cursor);
  return "/api/logs?" + params.toString();
}

// parseLogItem tolerates missing fields: unknown values become empty strings,
// the level becomes lowercase, and the timestamp falls back to the epoch millis.
export function parseLogItem(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const unixMs = asNumber(src.timestamp_unix_ms);
  const timestamp = asText(src.timestamp);
  const parsedMs = timestamp ? Date.parse(timestamp) : Number.NaN;
  const timestampMs = unixMs !== null ? unixMs : Number.isNaN(parsedMs) ? null : parsedMs;
  return {
    id: asText(src.id),
    instance_id: asText(src.instance_id),
    timestamp: timestamp || (timestampMs === null ? "" : new Date(timestampMs).toISOString()),
    timestamp_unix_ms: timestampMs,
    level: normalizeLevel(src.level) || asText(src.level).trim().toLowerCase() || "unknown",
    target: asText(src.target),
    message: asText(src.message),
  };
}

export function parseLogsResponse(raw) {
  const src = raw && typeof raw === "object" ? raw : {};
  const items = Array.isArray(src.items) ? src.items.map(parseLogItem) : [];
  const total = asNumber(src.total);
  return { items, total: total === null ? items.length : Math.max(0, Math.floor(total)) };
}

// searchIgnored reports that a search was asked for and the response does not
// echo it: an older server returns every line instead of rejecting `q`.
export function searchIgnored(raw, search) {
  return asText(search).trim() !== "" && typeof raw?.q !== "string";
}

// Lower case one code point at a time, as the server does.
function foldChar(char) {
  return String.fromCodePoint(char.toLowerCase().codePointAt(0));
}

// highlightParts splits text into { text, match } runs, one match per literal
// case-insensitive occurrence of the search.
export function highlightParts(text, search) {
  const source = asText(text);
  if (!source) return [];
  const needle = Array.from(asText(search).trim(), foldChar).join("");
  // Folding may change lengths, so keep the source offset of every unit.
  let folded = "";
  const offsets = [];
  let offset = 0;
  for (const char of source) {
    const lower = foldChar(char);
    for (let i = 0; i < lower.length; i++) offsets.push(offset);
    folded += lower;
    offset += char.length;
  }
  offsets.push(offset);
  const parts = [];
  let done = 0;
  let from = 0;
  while (needle) {
    const at = folded.indexOf(needle, from);
    if (at < 0) break;
    const start = offsets[at];
    const end = offsets[at + needle.length];
    if (start > done) parts.push({ text: source.slice(done, start), match: false });
    parts.push({ text: source.slice(start, end), match: true });
    done = end;
    from = at + needle.length;
  }
  if (done < source.length) parts.push({ text: source.slice(done), match: false });
  return parts;
}

function compareLogItems(a, b) {
  const ta = a && typeof a === "object" ? a.timestamp_unix_ms : null;
  const tb = b && typeof b === "object" ? b.timestamp_unix_ms : null;
  const hasA = typeof ta === "number" && Number.isFinite(ta);
  const hasB = typeof tb === "number" && Number.isFinite(tb);
  if (hasA && hasB && ta !== tb) return tb - ta;
  const ida = asText(a?.id);
  const idb = asText(b?.id);
  if (ida !== idb) return idb > ida ? 1 : -1;
  return 0;
}

// mergeLogPages combines a cursor page with what is already shown: one line per
// id, newest first (the backend order), whether the page is newer or older.
export function mergeLogPages(current, incoming) {
  const out = [];
  const seenIds = new Set();
  const seenRows = new Set();
  const rows = [
    ...(Array.isArray(current) ? current : []),
    ...(Array.isArray(incoming) ? incoming : []),
  ];
  for (const item of rows) {
    const id = item && typeof item === "object" ? asText(item.id) : "";
    if (id) {
      if (seenIds.has(id)) continue;
      seenIds.add(id);
    } else if (item && typeof item === "object") {
      if (seenRows.has(item)) continue;
      seenRows.add(item);
    }
    out.push(item);
  }
  return out.sort(compareLogItems);
}

// lastLogCursor is the `before` cursor for the next page: the last line's id.
export function lastLogCursor(items) {
  if (!Array.isArray(items)) return "";
  for (let i = items.length - 1; i >= 0; i--) {
    const id = items[i] && typeof items[i] === "object" ? asText(items[i].id) : "";
    if (id) return id;
  }
  return "";
}

// applyLogPage merges one API page into the view state and decides whether an
// older page can still be requested.
export function applyLogPage(state, page, limit) {
  const current = state && Array.isArray(state.items) ? state.items : [];
  const parsed = parseLogsResponse(page);
  const items = mergeLogPages(current, parsed.items);
  const total = Math.max(parsed.total, items.length);
  const pageSize = normalizeLogLimit(limit);
  const hasMore = parsed.items.length >= pageSize && items.length < total;
  return { items, total, hasMore };
}
