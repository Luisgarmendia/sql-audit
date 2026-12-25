// Pure helpers for the dashboard attention band and operational widgets.
// `attention` is additive in GET /api/dashboard; an older control plane omits it.

import { safeList } from "./dashboard.js";

export const ATTENTION_CODES = [
  "agent_offline",
  "audit_error",
  "coverage_at_risk",
  "coverage_exceeded",
  "exclusions_degraded",
  "integrity_invalid",
  "integrity_missing_hours",
  "deliveries_failed",
  "baseline_changes",
];

const SEVERITIES = ["critical", "warn", "info"];

function text(value) {
  return typeof value === "string" ? value : "";
}

function textOrNull(value) {
  return typeof value === "string" && value !== "" ? value : null;
}

function number(value) {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

function plainObject(value) {
  return value && typeof value === "object" && !Array.isArray(value) ? value : {};
}

export function normalizeAttentionItem(raw) {
  const source = plainObject(raw);
  return {
    kind: text(source.kind),
    code: text(source.code),
    severity: SEVERITIES.includes(source.severity) ? source.severity : "info",
    instance_id: textOrNull(source.instance_id),
    instance_name: textOrNull(source.instance_name),
    count: number(source.count),
    last_at: textOrNull(source.last_at),
  };
}

// Returns null only when the response has no attention object at all, so an
// older control plane keeps the dashboard exactly as it was.
export function attentionModel(attention) {
  if (!attention || typeof attention !== "object" || Array.isArray(attention)) return null;
  const integrityRaw = plainObject(attention.integrity);
  const deliveriesRaw = plainObject(attention.deliveries);
  const baselineRaw = plainObject(attention.baseline);
  return {
    items: safeList(attention.items).map(normalizeAttentionItem),
    integrity: {
      last_seal_at: textOrNull(integrityRaw.last_seal_at),
      missing_hours: number(integrityRaw.missing_hours),
      instances: safeList(integrityRaw.instances).map((raw) => {
        const row = plainObject(raw);
        return {
          instance_id: text(row.instance_id),
          name: text(row.name),
          last_seal_at: textOrNull(row.last_seal_at),
          missing_hours: number(row.missing_hours),
          valid: typeof row.valid === "boolean" ? row.valid : null,
        };
      }),
    },
    deliveries: {
      failed: number(deliveriesRaw.failed),
      last_failed_at: textOrNull(deliveriesRaw.last_failed_at),
    },
    baseline: {
      changes: number(baselineRaw.changes),
      last_change_at: textOrNull(baselineRaw.last_change_at),
    },
    maintenance: safeList(attention.maintenance_active).map((raw) => {
      const win = plainObject(raw);
      return {
        id: text(win.id),
        instance_id: textOrNull(win.instance_id),
        instance_name: textOrNull(win.instance_name),
        starts_at: textOrNull(win.starts_at),
        ends_at: textOrNull(win.ends_at),
        note: text(win.note),
      };
    }),
  };
}

export function attentionLabelKey(code) {
  return ATTENTION_CODES.includes(code) ? "attention.code." + code : "attention.code.unknown";
}

export function attentionDestination(item) {
  switch (item?.kind) {
    case "agent":
      return "agents";
    case "integrity":
      return "integrity";
    case "delivery":
      return "deliveries";
    case "maintenance":
      return "maintenance";
    case "baseline":
      return null;
    default:
      return null;
  }
}

export function invalidIntegrityInstances(integrity) {
  const rows = Array.isArray(integrity?.instances) ? integrity.instances : [];
  return rows.filter((row) => row && typeof row === "object" && row.valid === false);
}

export function attentionAllClear(model) {
  return Boolean(model) && model.items.length === 0 && model.maintenance.length === 0;
}
