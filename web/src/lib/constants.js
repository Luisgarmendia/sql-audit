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
  return CATEGORY_LABELS[value] || value || "—";
}

export const NAV_ITEMS = [
  { id: "audit", label: "Audit log" },
  { id: "instances", label: "Instances" },
  { id: "databases", label: "Databases" },
  { id: "agents", label: "Agents" },
];

export const VIEW_IDS = NAV_ITEMS.map((item) => item.id);

export const RANGES = [
  { value: "all", label: "All time" },
  { value: "15m", label: "Last 15 minutes" },
  { value: "1h", label: "Last hour" },
  { value: "24h", label: "Last 24 hours" },
  { value: "7d", label: "Last 7 days" },
];

export const RANGE_VALUES = RANGES.map((range) => range.value);

export const OUTCOMES = [
  { value: "any", label: "Any" },
  { value: "success", label: "Success" },
  { value: "failed", label: "Failed" },
];

export const OUTCOME_VALUES = OUTCOMES.map((outcome) => outcome.value);

export const PAGE_SIZE = 50;
export const AUTO_REFRESH_MS = 15000;
export const AGENT_ONLINE_WINDOW_MS = 2 * 60 * 1000;
