// Cross-instance event timeline (`GET /api/timeline`): URL query, scope
// validation and platform-zone day grouping.

export const TIMELINE_RANGES = ["1h", "24h", "7d", "30d", "all"];
export const TIMELINE_LIMIT = 200;

// Returns an i18n key when neither an account nor a client IP is set.
export function validateTimelineFilters(filters = {}) {
  const principal = String(filters?.principal ?? "").trim();
  const clientHost = String(filters?.client_host ?? "").trim();
  return principal || clientHost ? "" : "timeline.needScope";
}

export function buildTimelinePath(filters = {}, { limit = TIMELINE_LIMIT, offset = 0 } = {}) {
  const params = new URLSearchParams();
  const principal = String(filters.principal ?? "").trim();
  const clientHost = String(filters.client_host ?? "").trim();
  if (principal) params.set("principal", principal);
  if (clientHost) params.set("client_host", clientHost);
  if (filters.instance) params.set("instance", filters.instance);
  const range = TIMELINE_RANGES.includes(filters.range) ? filters.range : "24h";
  params.set("range", range);
  params.set("limit", String(limit));
  params.set("offset", String(offset));
  return "/api/timeline?" + params.toString();
}

// Calendar day (YYYY-MM-DD) of an instant in a zone; UTC fallback for a bad zone.
export function timelineDayKey(value, zone = "UTC") {
  const ms = Date.parse(value);
  if (Number.isNaN(ms)) return "";
  let parts;
  try {
    parts = new Intl.DateTimeFormat("en-US", {
      timeZone: zone || "UTC",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    }).formatToParts(new Date(ms));
  } catch {
    parts = new Intl.DateTimeFormat("en-US", {
      timeZone: "UTC",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    }).formatToParts(new Date(ms));
  }
  const part = (type) => parts.find((item) => item.type === type)?.value || "";
  return part("year") + "-" + part("month") + "-" + part("day");
}

// Consecutive events of the same day form one group, keeping their order.
export function groupTimelineDays(items, zone = "UTC") {
  const groups = [];
  for (const item of Array.isArray(items) ? items : []) {
    const day = timelineDayKey(item?.occurred_at, zone) || "";
    const last = groups.at(-1);
    if (last && last.day === day) last.items.push(item);
    else groups.push({ day, items: [item] });
  }
  return groups;
}

export function timelineDayLabel(day, locale = "es-ES") {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(day)) return day;
  try {
    return new Intl.DateTimeFormat(locale, {
      timeZone: "UTC",
      weekday: "short",
      year: "numeric",
      month: "short",
      day: "numeric",
    }).format(new Date(day + "T12:00:00Z"));
  } catch {
    return day;
  }
}
