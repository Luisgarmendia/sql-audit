// Pure helpers for the Agents → Integridad panel (reconciliation, seals,
// verification and JSON export). Contracts: docs/api/http.md § Integrity and
// reconciliation.

const DAY_MS = 24 * 60 * 60 * 1000;

function text(value) {
  return typeof value === "string" ? value : "";
}

function integer(value) {
  return typeof value === "number" && Number.isFinite(value) ? Math.trunc(value) : 0;
}

function rfc3339(ms) {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

// difference = stored - delivered: negative rows were delivered but are not
// stored yet (falta); positive rows are stored without a delivered count (sobra).
export function reconciliationStatus(difference) {
  if (typeof difference !== "number" || !Number.isFinite(difference) || difference === 0) return "ok";
  return difference < 0 ? "falta" : "sobra";
}

export function mapReconciliation(res) {
  const source = res && typeof res === "object" ? res : {};
  const rows = (Array.isArray(source.rows) ? source.rows : [])
    .filter((row) => row && typeof row === "object")
    .map((row) => {
      const delivered = integer(row.delivered);
      const stored = integer(row.stored);
      const difference =
        typeof row.difference === "number" && Number.isFinite(row.difference)
          ? Math.trunc(row.difference)
          : stored - delivered;
      return {
        fileName: text(row.file_name),
        delivered,
        stored,
        difference,
        status: reconciliationStatus(difference),
      };
    });
  const sum = source.summary && typeof source.summary === "object" ? source.summary : {};
  const sumFiles = typeof sum.files === "number" && Number.isFinite(sum.files) ? Math.trunc(sum.files) : rows.length;
  const sumDelivered =
    typeof sum.delivered === "number" && Number.isFinite(sum.delivered)
      ? Math.trunc(sum.delivered)
      : rows.reduce((total, row) => total + row.delivered, 0);
  const sumStored =
    typeof sum.stored === "number" && Number.isFinite(sum.stored)
      ? Math.trunc(sum.stored)
      : rows.reduce((total, row) => total + row.stored, 0);
  const ok = typeof sum.ok === "boolean" ? sum.ok : rows.every((row) => row.difference === 0);
  return {
    startedAt: text(source.started_at) || null,
    rows,
    summary: { files: sumFiles, delivered: sumDelivered, stored: sumStored, ok },
  };
}

// Verification covers the range sealed by the listed seals, or the last 24
// hours when the instance has no seals yet.
export function verifyRange(seals, now) {
  const list = Array.isArray(seals) ? seals : [];
  const starts = list
    .map((seal) => Date.parse(seal?.period_start))
    .filter((ms) => Number.isFinite(ms));
  const ends = list
    .map((seal) => Date.parse(seal?.period_end))
    .filter((ms) => Number.isFinite(ms));
  if (starts.length > 0 && ends.length > 0) {
    return { from: rfc3339(Math.min(...starts)), to: rfc3339(Math.max(...ends)) };
  }
  const end = typeof now === "number" && Number.isFinite(now) ? now : Date.now();
  return { from: rfc3339(end - DAY_MS), to: rfc3339(end) };
}

export function reconciliationPath(instanceId) {
  return "/api/integrity/reconciliation?" + new URLSearchParams({ instance_id: text(instanceId) });
}

export function sealsPath(instanceId) {
  return "/api/integrity/seals?" + new URLSearchParams({ instance_id: text(instanceId) });
}

export function sealsExportPath(instanceId) {
  return "/api/integrity/seals?" + new URLSearchParams({ instance_id: text(instanceId), format: "json" });
}

export function verifyPath(instanceId, seals, now) {
  const range = verifyRange(seals, now);
  return "/api/integrity/verify?" + new URLSearchParams({ instance_id: text(instanceId), ...range });
}

export function shortHash(hash) {
  const value = text(hash);
  if (value.length <= 16) return value;
  return value.slice(0, 8) + "…" + value.slice(-8);
}
