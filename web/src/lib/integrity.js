// Pure helpers for the Integrity view and panel (instance selection, missing
// seal hours, seals summary, shortcuts, reconciliation, seals, verification
// and JSON export). Contracts: docs/api/http.md § Integrity and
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

// Known instance ids of the view: registered instances first, then any
// instance only seen through an agent (same order as the desktop picker).
export function integrityKnownIds(instances, agents) {
  const ids = [];
  const seen = new Set();
  const push = (value) => {
    const id = text(value).trim();
    if (!id || seen.has(id)) return;
    seen.add(id);
    ids.push(id);
  };
  for (const instance of Array.isArray(instances) ? instances : []) {
    push(instance?.id);
  }
  for (const agent of Array.isArray(agents) ? agents : []) {
    push(agent?.instance_id);
  }
  return ids;
}

export function integrityInstanceOptions(instances, agents, current) {
  const options = [];
  const seen = new Set();
  for (const instance of Array.isArray(instances) ? instances : []) {
    const id = text(instance?.id).trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const name = text(instance.name);
    options.push({ value: id, label: !name || name === id ? id : name + " (" + id + ")" });
  }
  for (const agent of Array.isArray(agents) ? agents : []) {
    const id = text(agent?.instance_id).trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    options.push({ value: id, label: id });
  }
  const currentId = text(current).trim();
  if (currentId && !seen.has(currentId)) {
    options.push({ value: currentId, label: currentId });
  }
  return options;
}

// Keeps the requested instance when it is known (or before the snapshot
// arrives), otherwise falls back to the first known instance.
export function resolveIntegrityInstance(selected, known) {
  const wanted = text(selected).trim();
  const list = (Array.isArray(known) ? known : [])
    .map((value) => text(value).trim())
    .filter(Boolean);
  if (wanted && (list.length === 0 || list.includes(wanted))) return wanted;
  return list[0] || null;
}

// Reads the selected instance's missing seal hours from the normalized
// dashboard attention block.
export function missingHoursForInstance(attention, instanceId) {
  const id = text(instanceId).trim();
  if (!id) return 0;
  const rows = Array.isArray(attention?.integrity?.instances) ? attention.integrity.instances : [];
  const row = rows.find((item) => item && text(item.instance_id).trim() === id);
  return row && typeof row.missing_hours === "number" && Number.isFinite(row.missing_hours)
    ? Math.trunc(row.missing_hours)
    : 0;
}

function periodEndRank(value) {
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : -Infinity;
}

// Summary line of the seals list: none loaded, zero seals, or the count with
// the latest period end (max by parsed time, ties by the string itself).
export function sealsSummaryState(seals) {
  if (!Array.isArray(seals)) return { state: "none", count: 0, last: null };
  if (seals.length === 0) return { state: "zero", count: 0, last: null };
  let last = null;
  let rank = -Infinity;
  for (const seal of seals) {
    const end = text(seal?.period_end);
    const endRank = periodEndRank(end);
    if (last === null || endRank > rank || (endRank === rank && end > last)) {
      last = end;
      rank = endRank;
    }
  }
  return { state: "many", count: seals.length, last };
}

// i instance · s seal · v verify · r refresh (desktop Integrity view).
export function integrityShortcut(event) {
  if (!event || event.ctrlKey || event.metaKey || event.altKey) return null;
  const key = typeof event.key === "string" ? event.key : "";
  if (key === "r") return "refresh";
  if (event.repeat) return null;
  if (key === "i") return "instance";
  if (key === "s") return "seal";
  if (key === "v") return "verify";
  return null;
}

// Instance requested by an entry point: an Agents row, a dashboard attention
// instance id or an instance object.
export function integrityTargetId(target) {
  if (typeof target === "string") return target.trim();
  if (!target || typeof target !== "object") return "";
  return text(target.instance_id || target.id).trim();
}
