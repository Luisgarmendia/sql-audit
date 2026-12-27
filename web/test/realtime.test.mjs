import test from "node:test";
import assert from "node:assert/strict";

const R = await import(new URL("../src/lib/realtime.js", import.meta.url));

test("every stream event maps to the state and views it refreshes", () => {
  assert.deepEqual(R.invalidationForEvent({ type: "audit.events" }).targets, [
    "overview",
    "dashboard",
    "audit",
  ]);
  for (const type of ["incident.opened", "incident.updated", "incident.acknowledged", "incident.closed"]) {
    assert.deepEqual(R.invalidationForEvent({ type }).targets, ["overview", "incidents", "alarms"]);
  }
  for (const type of ["backup.started", "backup.finished", "backup.failed"]) {
    assert.deepEqual(R.invalidationForEvent({ type }).targets, ["backups", "schedule"]);
  }
  assert.deepEqual(R.invalidationForEvent({ type: "agent.status" }).targets, [
    "overview",
    "agents",
    "dashboard",
  ]);
  for (const type of ["integrity.seal_created", "integrity.seal_failed"]) {
    assert.deepEqual(R.invalidationForEvent({ type }).targets, ["integrity", "dashboard"]);
  }
  assert.deepEqual(R.invalidationForEvent({ type: "archive.updated" }).targets, ["archive", "dashboard"]);
  assert.deepEqual(R.invalidationForEvent({ type: "report.generated" }).targets, ["reports"]);
  assert.deepEqual(R.invalidationForEvent({ type: "resync" }).targets, ["all"]);
  assert.equal(R.invalidationForEvent({ type: "unknown.event" }), null);
});

test("settings.changed refreshes the matching settings, storage and health targets", () => {
  const cases = {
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
  for (const [scope, targets] of Object.entries(cases)) {
    const plan = R.invalidationForEvent({ type: "settings.changed", data: { scope } });
    assert.deepEqual(plan.targets, targets, scope);
  }
});

test("security.changed refreshes security views and rechecks auth when own session or token is revoked", () => {
  const plan = R.invalidationForEvent({
    type: "security.changed",
    data: { scope: "session", action: "revoked" },
  });
  assert.deepEqual(plan.targets, ["tokens", "sessions", "audit", "settings"]);
  assert.equal(plan.authRecheck, true);

  const tokenDeleted = R.invalidationForEvent({
    type: "security.changed",
    data: { scope: "token", action: "deleted" },
  });
  assert.equal(tokenDeleted.authRecheck, true);

  const created = R.invalidationForEvent({
    type: "security.changed",
    data: { scope: "token", action: "created" },
  });
  assert.equal(created.authRecheck, false);

  const mfa = R.invalidationForEvent({
    type: "security.changed",
    data: { scope: "mfa", action: "updated" },
  });
  assert.equal(mfa.authRecheck, false);
});

test("toast model selects relevant events, destinations and kinds", () => {
  const opened = R.toastForEvent(
    {
      id: 4,
      type: "incident.opened",
      data: { incident_id: "inc1", rule_id: "r1", rule_name: "Fuerza bruta", status: "open" },
    },
    1000
  );
  assert.equal(opened.kind, "alert");
  assert.equal(opened.titleKey, "toast.incidentOpened");
  assert.equal(opened.messageKey, "toast.incidentOpenedMsg");
  assert.equal(opened.view, "alarms");
  assert.equal(opened.vars.rule, "Fuerza bruta");
  assert.equal(opened.dedupeKey, "incident:incident.opened:r1");
  assert.equal(opened.expiresAt, 1000 + R.TOAST_TTL_MS_ERROR);

  const closed = R.toastForEvent({ type: "incident.closed", data: { rule_id: "r1", status: "resolved" } }, 1000);
  assert.equal(closed.kind, "ok");
  assert.equal(closed.view, "alarms");

  const backupFailed = R.toastForEvent(
    { type: "backup.failed", data: { status: "error", file: "controls.db", error: "disk full" } },
    1000
  );
  assert.equal(backupFailed.kind, "alert");
  assert.equal(backupFailed.view, "settings");
  assert.equal(backupFailed.tab, "backup");
  assert.equal(backupFailed.dedupeKey, "backup:backup.failed");
  assert.equal(backupFailed.vars.file, "controls.db");

  const backupDone = R.toastForEvent({ type: "backup.finished", data: { file: "controls.db" } }, 1000);
  assert.equal(backupDone.kind, "ok");
  assert.equal(backupDone.view, "settings");

  const offline = R.toastForEvent(
    { type: "agent.status", data: { agent_id: "a1", instance_id: "i1", status: "offline" } },
    1000
  );
  assert.equal(offline.kind, "alert");
  assert.equal(offline.view, "agents");
  assert.equal(offline.vars.instance, "i1");
  assert.equal(R.toastForEvent({ type: "agent.status", data: { status: "online" } }, 1000), null);

  const integrity = R.toastForEvent(
    { type: "integrity.seal_failed", data: { instance_id: "i1", hour: "2026-01-01T10:00:00Z", error: "boom" } },
    1000
  );
  assert.equal(integrity.view, "integrity");
  assert.equal(integrity.kind, "alert");

  const archive = R.toastForEvent({ type: "archive.updated", data: { date: "2026-01-01" } }, 1000);
  assert.equal(archive.view, "settings");
  assert.equal(archive.tab, "archive");
  assert.equal(archive.kind, "info");

  const report = R.toastForEvent({ type: "report.generated", data: { report_id: "rep1", format: "pdf" } }, 1000);
  assert.equal(report.view, "reports");
  assert.equal(report.kind, "info");

  assert.equal(R.toastForEvent({ type: "audit.events", data: { count: 1 } }, 1000), null);
  assert.equal(R.toastForEvent({ type: "settings.changed", data: { scope: "general" } }, 1000), null);
});

test("toast merging coalesces bursts, caps the list and prunes expired items", () => {
  const make = (id, key, now, kind = "alert") => ({
    id,
    kind,
    titleKey: "toast.incidentOpened",
    messageKey: "toast.incidentOpenedMsg",
    vars: { rule: key, status: "open" },
    view: "alarms",
    dedupeKey: key,
    count: 1,
    createdAt: now,
    updatedAt: now,
    expiresAt: now + R.TOAST_TTL_MS_ERROR,
  });
  let toasts = [];
  toasts = R.mergeToast(toasts, make("t1", "incident:opened:r1", 1000), { now: 1000 });
  toasts = R.mergeToast(toasts, make("t2", "incident:opened:r1", 2000), { now: 2000 });
  assert.equal(toasts.length, 1);
  assert.equal(toasts[0].id, "t1");
  assert.equal(toasts[0].count, 2);
  assert.equal(toasts[0].updatedAt, 2000);
  assert.equal(toasts[0].expiresAt, 2000 + R.TOAST_TTL_MS_ERROR);

  for (const n of [2, 3, 4]) {
    toasts = R.mergeToast(toasts, make("t" + (n + 1), "incident:opened:r" + n, 3000 + n), { now: 3000 + n });
  }
  assert.equal(toasts.length, 4);
  assert.equal(toasts[0].dedupeKey, "incident:opened:r4");
  assert.deepEqual(
    R.pruneToasts(toasts, 2000 + R.TOAST_TTL_MS_ERROR + 1).map((toast) => toast.dedupeKey),
    ["incident:opened:r4", "incident:opened:r3", "incident:opened:r2"]
  );
  assert.equal(R.nextToastExpiry([]), null);
  assert.equal(
    R.nextToastExpiry([make("a", "a", 1000), make("b", "b", 2000)]),
    1000 + R.TOAST_TTL_MS_ERROR
  );
});

test("refresh scheduler debounces per key and queues work that arrives in flight", async () => {
  const timers = [];
  let nextId = 0;
  const scheduler = R.createRefreshScheduler({
    delayMs: 300,
    setTimer: (fn, ms) => {
      const id = ++nextId;
      timers.push({ id, fn, ms, cleared: false });
      return id;
    },
    clearTimer: (id) => {
      const timer = timers.find((item) => item.id === id);
      if (timer) timer.cleared = true;
    },
  });
  const runs = [];
  let resolveFirst;
  scheduler.schedule("audit", () => runs.push("run1"));
  scheduler.schedule("audit", () => {
    runs.push("run2");
    return new Promise((resolve) => {
      resolveFirst = resolve;
    });
  });
  assert.equal(timers.length, 2);
  assert.equal(timers[0].cleared, true);
  assert.equal(timers[1].ms, 300);
  timers[1].fn();
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(runs, ["run2"]);

  scheduler.schedule("audit", () => runs.push("run3"));
  assert.equal(timers.length, 3);
  timers[2].fn();
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(runs, ["run2"], "work arriving in flight waits instead of overlapping");
  resolveFirst();
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(timers.length, 4);
  assert.equal(timers[3].ms, 300);
  timers[3].fn();
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(runs, ["run2", "run3"]);
  scheduler.clear();
});
