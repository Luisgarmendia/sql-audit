// Pure realtime models: stream event -> refresh targets, toast descriptors
// and the debounced/in-flight refresh scheduler used by App.svelte.

export const TOAST_TTL_MS = 6000;
export const TOAST_TTL_MS_ERROR = 10000;
const TOAST_LIMIT = 4;
const BURST_WINDOW_MS = 5000;

const SETTINGS_TARGETS = {
  timezone: ["timezone", "settings"],
  backup: ["backups", "schedule", "settings"],
  archive: ["archive", "settings"],
  report: ["reports", "settings"],
  smtp: ["smtp", "settings"],
  ldap: ["ldap", "settings", "security"],
  health: ["health", "settings", "storage"],
  channels: ["channels", "settings"],
  delivery: ["delivery", "settings"],
  general: ["settings", "storage", "health"],
};

const INCIDENT_TYPES = new Set([
  "incident.opened",
  "incident.updated",
  "incident.acknowledged",
  "incident.closed",
]);
const BACKUP_TYPES = new Set(["backup.started", "backup.finished", "backup.failed"]);
const INTEGRITY_TYPES = new Set(["integrity.seal_created", "integrity.seal_failed"]);

const OFFLINE_AGENT_STATUSES = new Set([
  "offline",
  "disconnected",
  "revoked",
  "error",
  "unhealthy",
  "unknown",
]);

export function invalidationForEvent(event) {
  const type = event && typeof event.type === "string" ? event.type : "";
  const data =
    event && event.data && typeof event.data === "object" && !Array.isArray(event.data)
      ? event.data
      : {};

  if (type === "audit.events") {
    return { key: type, targets: ["overview", "dashboard", "audit"], debounceMs: 300 };
  }
  if (INCIDENT_TYPES.has(type)) {
    return { key: "incident", targets: ["overview", "incidents", "alarms"], debounceMs: 300 };
  }
  if (BACKUP_TYPES.has(type)) {
    return { key: "backup", targets: ["backups", "schedule"], debounceMs: 300 };
  }
  if (type === "agent.status") {
    return { key: type, targets: ["overview", "agents", "dashboard"], debounceMs: 300 };
  }
  if (INTEGRITY_TYPES.has(type)) {
    return { key: "integrity", targets: ["integrity", "dashboard"], debounceMs: 300 };
  }
  if (type === "archive.updated") {
    return { key: type, targets: ["archive", "dashboard"], debounceMs: 300 };
  }
  if (type === "report.generated") {
    return { key: type, targets: ["reports"], debounceMs: 300 };
  }
  if (type === "settings.changed") {
    const scope = typeof data.scope === "string" && SETTINGS_TARGETS[data.scope] ? data.scope : "general";
    return {
      key: "settings.changed:" + scope,
      targets: [...SETTINGS_TARGETS[scope]],
      debounceMs: 300,
      scope,
    };
  }
  if (type === "security.changed") {
    const scope = typeof data.scope === "string" ? data.scope : "";
    const action = typeof data.action === "string" ? data.action : "";
    const targets = ["tokens", "sessions", "audit", "settings"];
    if (scope === "ldap") targets.push("ldap");
    const revoked = action === "revoked" || action === "deleted";
    return {
      key: "security.changed:" + scope + ":" + action,
      targets,
      debounceMs: 300,
      scope,
      action,
      authRecheck: revoked && (scope === "session" || scope === "token"),
    };
  }
  if (type === "resync") {
    return { key: "resync", targets: ["all"], debounceMs: 300 };
  }
  return null;
}

function offlineStatus(value) {
  return OFFLINE_AGENT_STATUSES.has(String(value || "").toLowerCase());
}

export function toastForEvent(event, now = Date.now()) {
  const type = event && typeof event.type === "string" ? event.type : "";
  const data =
    event && event.data && typeof event.data === "object" && !Array.isArray(event.data)
      ? event.data
      : {};
  const eventId = event && event.id !== undefined && event.id !== null ? String(event.id) : "";
  let base = null;

  if (type === "incident.opened" || type === "incident.closed") {
    const rule = data.rule_name || data.rule_id || data.incident_id || "—";
    const opened = type === "incident.opened";
    base = {
      kind: opened ? "alert" : "ok",
      titleKey: opened ? "toast.incidentOpened" : "toast.incidentClosed",
      messageKey: opened ? "toast.incidentOpenedMsg" : "toast.incidentClosedMsg",
      vars: {
        rule,
        status: data.status || (opened ? "open" : "closed"),
        id: data.incident_id || "",
      },
      view: "alarms",
      dedupeKey: "incident:" + type + ":" + (data.rule_id || data.rule_name || data.incident_id || ""),
    };
  } else if (type === "backup.failed" || type === "backup.finished") {
    const failed = type === "backup.failed";
    base = {
      kind: failed ? "alert" : "ok",
      titleKey: failed ? "toast.backupFailed" : "toast.backupFinished",
      messageKey: failed ? "toast.backupFailedMsg" : "toast.backupFinishedMsg",
      vars: {
        file: data.file || "—",
        error: data.error || "—",
        last: data.last_run_at || "",
      },
      view: "settings",
      tab: "backup",
      dedupeKey: "backup:" + type,
    };
  } else if (type === "agent.status") {
    if (!offlineStatus(data.status)) return null;
    base = {
      kind: "alert",
      titleKey: "toast.agentOffline",
      messageKey: "toast.agentOfflineMsg",
      vars: {
        instance: data.instance_id || data.agent_id || "—",
        agent: data.agent_id || "",
        status: data.status || "offline",
      },
      view: "agents",
      dedupeKey: "agent.offline:" + (data.agent_id || data.instance_id || ""),
    };
  } else if (type === "integrity.seal_failed") {
    base = {
      kind: "alert",
      titleKey: "toast.integrityFailed",
      messageKey: "toast.integrityFailedMsg",
      vars: {
        instance: data.instance_id || "—",
        hour: data.hour || "—",
        error: data.error || "—",
      },
      view: "integrity",
      dedupeKey: "integrity:" + type + ":" + (data.instance_id || ""),
    };
  } else if (type === "archive.updated") {
    base = {
      kind: "info",
      titleKey: "toast.archiveUpdated",
      messageKey: "toast.archiveUpdatedMsg",
      vars: { date: data.date || "—" },
      view: "settings",
      tab: "archive",
      dedupeKey: "archive.updated:" + (data.date || ""),
    };
  } else if (type === "report.generated") {
    base = {
      kind: "info",
      titleKey: "toast.reportGenerated",
      messageKey: "toast.reportGeneratedMsg",
      vars: {
        report: data.report_id || data.schedule_id || "—",
        format: data.format || "—",
      },
      view: "reports",
      dedupeKey: "report.generated:" + (data.report_id || data.schedule_id || ""),
    };
  } else if (type === "resync") {
    base = {
      kind: "info",
      titleKey: "toast.resync",
      messageKey: "toast.resyncMsg",
      vars: { reason: data.reason || "resync" },
      view: "",
      dedupeKey: "resync:" + (data.reason || ""),
    };
  }

  if (!base) return null;
  const ttl = base.kind === "alert" || base.kind === "warn" ? TOAST_TTL_MS_ERROR : TOAST_TTL_MS;
  return {
    id: eventId || base.dedupeKey + ":" + now,
    kind: base.kind,
    titleKey: base.titleKey,
    messageKey: base.messageKey,
    vars: base.vars,
    view: base.view,
    tab: base.tab || "",
    dedupeKey: base.dedupeKey,
    count: 1,
    createdAt: now,
    updatedAt: now,
    expiresAt: now + ttl,
    eventType: type,
  };
}

export function pruneToasts(toasts, now = Date.now()) {
  if (!Array.isArray(toasts)) return [];
  return toasts.filter((toast) => toast && Number(toast.expiresAt) > now);
}

export function mergeToast(
  toasts,
  toast,
  { now = Date.now(), max = TOAST_LIMIT, burstWindowMs = BURST_WINDOW_MS } = {}
) {
  if (!toast) return pruneToasts(toasts, now).slice(0, max);
  const active = pruneToasts(toasts, now);
  const index = active.findIndex((item) => item && item.dedupeKey === toast.dedupeKey);
  const ttl = Math.max(0, (toast.expiresAt ?? now + TOAST_TTL_MS) - now);
  if (index >= 0) {
    const existing = active[index];
    const baseTime = existing.updatedAt ?? existing.createdAt ?? now;
    const burst = now - baseTime <= Math.max(burstWindowMs, ttl);
    const merged = {
      ...existing,
      ...toast,
      id: existing.id,
      count: burst ? (existing.count || 1) + (toast.count || 1) : toast.count || 1,
      createdAt: burst ? existing.createdAt ?? toast.createdAt ?? now : toast.createdAt ?? now,
      updatedAt: now,
      expiresAt: now + ttl,
    };
    active.splice(index, 1);
    active.unshift(merged);
    return active.slice(0, max);
  }
  return [toast, ...active].slice(0, max);
}

export function nextToastExpiry(toasts) {
  if (!Array.isArray(toasts) || toasts.length === 0) return null;
  let next = null;
  for (const toast of toasts) {
    const value = Number(toast && toast.expiresAt);
    if (!Number.isFinite(value)) continue;
    if (next === null || value < next) next = value;
  }
  return next;
}

export function createRefreshScheduler({
  delayMs = 300,
  setTimer = (fn, ms) => setTimeout(fn, ms),
  clearTimer = (id) => clearTimeout(id),
} = {}) {
  const timers = new Map();
  const running = new Set();
  const queued = new Map();

  function schedule(key, run, { delay = delayMs } = {}) {
    const existing = timers.get(key);
    if (existing !== undefined) clearTimer(existing);
    const timer = setTimer(() => {
      timers.delete(key);
      if (running.has(key)) {
        queued.set(key, { run, delay });
        return;
      }
      running.add(key);
      Promise.resolve()
        .then(run)
        .catch(() => {})
        .finally(() => {
          running.delete(key);
          const next = queued.get(key);
          if (next) {
            queued.delete(key);
            schedule(key, next.run, { delay: next.delay });
          }
        });
    }, delay);
    timers.set(key, timer);
  }

  function clear() {
    for (const timer of timers.values()) clearTimer(timer);
    timers.clear();
    queued.clear();
  }

  function isRunning(key) {
    return running.has(key);
  }

  return { schedule, clear, isRunning };
}
