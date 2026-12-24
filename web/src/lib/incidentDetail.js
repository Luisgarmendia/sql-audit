// Pure helpers for the alarm incident detail panel.

import { exactPattern } from "./exclusionPattern.js";

export const NOTE_MAX_LENGTH = 2000;

const GROUP_FIELD_ORDER = ["principal", "client_host", "instance_id", "database_name", "action"];

// Group object -> chips, known fields first in a stable order, empty values dropped.
export function groupChips(group) {
  if (!group || typeof group !== "object") return [];
  const keys = Object.keys(group).filter((k) => group[k] !== "" && group[k] != null);
  const known = GROUP_FIELD_ORDER.filter((k) => keys.includes(k));
  const rest = keys.filter((k) => !GROUP_FIELD_ORDER.includes(k)).sort();
  return [...known, ...rest].map((field) => ({ field, value: String(group[field]) }));
}

export function incidentDurationSeconds(openedAt, closedAt, nowMs) {
  const start = Date.parse(openedAt);
  if (Number.isNaN(start)) return 0;
  const end = closedAt ? Date.parse(closedAt) : nowMs;
  if (Number.isNaN(end)) return 0;
  return Math.max(0, Math.round((end - start) / 1000));
}

export function fmtDuration(seconds) {
  const s = Math.max(0, Math.floor(seconds || 0));
  if (s < 60) return s + "s";
  const m = Math.floor(s / 60);
  if (m < 60) return m + "m";
  const h = Math.floor(m / 60);
  if (h < 24) return m % 60 ? h + "h " + (m % 60) + "m" : h + "h";
  const d = Math.floor(h / 24);
  return h % 24 ? d + "d " + (h % 24) + "h" : d + "d";
}

export function peakCount(series) {
  const points = series?.points || [];
  return points.reduce((max, p) => Math.max(max, p.count || 0), 0);
}

// Audit-log filters (same shape as the URL filters) matching the incident's
// events: rule filter, group values and the evaluated range.
export function auditLinkFilters(detail) {
  const rule = detail?.rule?.filter || {};
  const group = detail?.group || {};
  const range = detail?.range || {};
  // Operator conditions have no audit-log filter.
  const plain = (value) => (typeof value === "string" ? value : "");
  const action = group.action || plain(rule.action).trim();
  return {
    q: action,
    category: plain(rule.category),
    outcome: typeof rule.success === "boolean" ? (rule.success ? "success" : "failed") : "any",
    instance: group.instance_id || plain(rule.instance),
    database: group.database_name || plain(rule.database),
    principal: group.principal || "",
    client_host: group.client_host || "",
    range: "custom",
    from: range.from || "",
    to: range.to || "",
  };
}

// Series -> svg coordinates in a width x height box (y grows downwards).
export function seriesChart(series, width, height) {
  const points = series?.points || [];
  const threshold = series?.threshold || 0;
  const max = Math.max(peakCount(series), threshold, 1);
  const yOf = (count) => height - (count / max) * height;
  return {
    max,
    thresholdY: yOf(threshold),
    points: points.map((p, i) => ({
      x: points.length > 1 ? (i / (points.length - 1)) * width : 0,
      y: yOf(p.count || 0),
      at: p.at,
      count: p.count || 0,
    })),
  };
}

// Group fields that can become a noise exclusion (noise field names).
export function exclusionCandidates(group) {
  const map = [
    ["principal", "principal"],
    ["client_host", "client_host"],
    ["action", "action"],
    ["database_name", "database"],
  ];
  return map.filter(([key]) => group?.[key]).map(([key, field]) => ({ field, value: String(group[key]) }));
}

// Every value known about an incident, as conditions for the rule editor: the
// group values preselected, the rest unticked.
export function incidentChoices(detail, breakdown, events = []) {
  const tops = breakdown?.tops ?? {};
  const seen = new Set();
  const choices = [];
  const offer = (field, value, preselected = false) => {
    const key = field + "\u0000" + value;
    if (!value || seen.has(key)) return;
    seen.add(key);
    choices.push({ field, value: String(value), pattern: exactPattern(value), preselected });
  };
  for (const c of exclusionCandidates(detail?.group)) offer(c.field, c.value, true);
  for (const [field, key] of [["principal", "principals"], ["database", "databases"], ["client_host", "client_hosts"], ["action", "actions"], ["object", "objects"]]) {
    for (const item of tops[key] ?? []) offer(field, item.value);
  }
  for (const event of events) offer("application", event.application_name);
  return choices;
}

// The instance an incident belongs to, or "" when it cannot be told.
export function incidentInstance(detail, events = []) {
  const filtered = detail?.rule?.filter?.instance;
  if (detail?.group?.instance_id) return detail.group.instance_id;
  if (typeof filtered === "string" && filtered) return filtered;
  const seen = new Set(events.map((e) => e.instance_id).filter(Boolean));
  return seen.size === 1 ? [...seen][0] : "";
}

export function incidentEventsPath(id, { limit, offset, format } = {}) {
  const params = new URLSearchParams();
  if (limit != null) params.set("limit", String(limit));
  if (offset != null) params.set("offset", String(offset));
  if (format) params.set("format", format);
  const qs = params.toString();
  return "/api/incidents/" + encodeURIComponent(id) + "/events" + (qs ? "?" + qs : "");
}
