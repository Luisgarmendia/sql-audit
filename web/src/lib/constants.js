import { t } from "./i18n.svelte.js";

export const CATEGORIES = [
  { value: "login", label: "Login" },
  { value: "ddl", label: "DDL" },
  { value: "dml", label: "DML" },
  { value: "permission", label: "Permission" },
  { value: "admin", label: "Admin" },
];

export const CATEGORY_LABELS = Object.fromEntries(
  CATEGORIES.map((category) => [category.value, category.label])
);

export const CATEGORY_VALUES = CATEGORIES.map((category) => category.value);

export function categoryLabel(value) {
  if (CATEGORY_LABELS[value]) return t("category." + value);
  return value || "—";
}

export const NAV_ITEMS = [
  { id: "dashboard", label: "Dashboard" },
  { id: "audit", label: "Audit log" },
  { id: "timeline", label: "Timeline" },
  { id: "instances", label: "Instances" },
  { id: "databases", label: "Databases" },
  { id: "agents", label: "Agents" },
  { id: "logs", label: "Logs" },
  { id: "alarms", label: "Alarms" },
  { id: "noise", label: "Noise" },
  { id: "settings", label: "Settings" },
  { id: "reports", label: "Reports" },
  { id: "integrity", label: "Integrity" },
];

export const ALARM_STATUSES = [
  { value: "active", label: "open + ack" },
  { value: "open", label: "open" },
  { value: "ack", label: "ack" },
  { value: "resolved", label: "resolved" },
  { value: "all", label: "all" },
];

export const ALARM_STATUS_VALUES = ALARM_STATUSES.map((s) => s.value);

export const GROUP_BY_FIELDS = [
  { value: "principal", label: "principal" },
  { value: "instance_id", label: "instance" },
  { value: "database_name", label: "database" },
  { value: "client_host", label: "client host" },
  { value: "action", label: "action" },
  { value: "object_name", label: "object name" },
];

export const VIEW_IDS = NAV_ITEMS.map((item) => item.id);

export const RANGES = [
  { value: "all", label: "all time" },
  { value: "15m", label: "last 15m" },
  { value: "1h", label: "last 1h" },
  { value: "24h", label: "last 24h" },
  { value: "7d", label: "last 7d" },
  { value: "30d", label: "last 30d" },
  { value: "custom", label: "custom" },
];

export const RANGE_VALUES = RANGES.map((range) => range.value);

export const DASHBOARD_RANGES = [
  { value: "24h", label: "24h" },
  { value: "7d", label: "7d" },
  { value: "30d", label: "30d" },
  { value: "all", label: "All" },
];

export const DASHBOARD_RANGE_VALUES = DASHBOARD_RANGES.map((range) => range.value);

export const PREVIEW_RANGES = ["1h", "24h", "7d", "30d", "all"];

export const NOISE_RANGES = DASHBOARD_RANGES.filter((range) => range.value !== "all");

export const NOISE_RANGE_VALUES = NOISE_RANGES.map((range) => range.value);

export const OUTCOMES = [
  { value: "any", label: "any" },
  { value: "success", label: "success" },
  { value: "failed", label: "failed" },
];

export const OUTCOME_VALUES = OUTCOMES.map((outcome) => outcome.value);

export const PAGE_SIZE = 50;
export const AUTO_REFRESH_MS = 15000;
export const LIVE_REFRESH_MS = 60000;
export const AGENT_ONLINE_WINDOW_MS = 2 * 60 * 1000;
