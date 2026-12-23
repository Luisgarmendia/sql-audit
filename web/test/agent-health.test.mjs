import test from "node:test";
import assert from "node:assert/strict";

const {
  healthStatus,
  reasonDescriptor,
  mainReason,
  dashboardHealth,
  agentsHealthBadge,
  filterAgentsByInstance,
} = await import(new URL("../src/lib/agentHealth.js", import.meta.url));

const lagHealth = {
  status: "warn",
  reasons: [{ code: "lag", message: "atraso 42 min", path: "D:\\a" }],
  audits: [
    { path: "D:\\a", lag_seconds: 2520, disk_free_bytes: null },
    { path: "E:\\b", lag_seconds: 10, disk_free_bytes: 900 },
  ],
  reported_at: "2026-01-01T00:00:00Z",
};

test("healthStatus accepts the four statuses and falls back to unknown", () => {
  assert.equal(healthStatus({ health: { status: "ok" } }), "ok");
  assert.equal(healthStatus({ health: { status: "warn" } }), "warn");
  assert.equal(healthStatus({ health: { status: "critical" } }), "critical");
  assert.equal(healthStatus({ health: { status: "unknown" } }), "unknown");
  assert.equal(healthStatus({ health: { status: "weird" } }), "unknown");
  assert.equal(healthStatus({}), "unknown");
  assert.equal(healthStatus(null), "unknown");
});

test("reason descriptors localize known codes with measured values", () => {
  assert.deepEqual(reasonDescriptor(lagHealth.reasons[0], lagHealth.audits), {
    key: "health.reason.lag",
    vars: { minutes: 42 },
    bytes: null,
    text: "atraso 42 min",
  });
  const disk = { code: "disk_low", message: "disco", path: "E:\\b" };
  const d = reasonDescriptor(disk, lagHealth.audits);
  assert.equal(d.key, "health.reason.disk_low");
  assert.equal(d.bytes, 900);
  assert.equal(reasonDescriptor({ code: "audit_stopped", message: "x" }, []).key, "health.reason.audit_stopped");
  assert.equal(reasonDescriptor({ code: "no_data", message: "x" }, []).key, "health.reason.no_data");
});

test("unknown reason codes and missing measurements keep the server message", () => {
  assert.deepEqual(reasonDescriptor({ code: "future", message: "algo nuevo" }, []), {
    key: null,
    vars: {},
    bytes: null,
    text: "algo nuevo",
  });
  const noLag = reasonDescriptor({ code: "lag", message: "atraso", path: "Z" }, []);
  assert.equal(noLag.key, null);
  assert.equal(noLag.text, "atraso");
});

test("mainReason is the first reason or null", () => {
  assert.equal(mainReason(lagHealth).key, "health.reason.lag");
  assert.equal(mainReason({ status: "ok", reasons: [] }), null);
  assert.equal(mainReason(undefined), null);
});

const agents = [
  { id: "a1", instance_id: "i-ok", health: { status: "ok", reasons: [], audits: [], reported_at: "2026-01-01T00:00:00Z" } },
  { id: "a2", instance_id: "i-warn", health: lagHealth },
  { id: "a3", instance_id: "i-crit", health: { status: "critical", reasons: [{ code: "audit_stopped", message: "detenida" }], audits: [] } },
  { id: "a4", instance_id: "i-old", health: { status: "unknown", reasons: [{ code: "no_data", message: "sin datos de salud" }], audits: [], reported_at: null } },
  { id: "a5", instance_id: "", health: { status: "critical" } },
];

test("dashboard health lists one row per instance, worst first, with counts", () => {
  const out = dashboardHealth(agents, "");
  assert.deepEqual(out.rows.map((r) => r.instanceId), ["i-crit", "i-warn", "i-old", "i-ok"]);
  assert.deepEqual(out.rows.map((r) => r.status), ["critical", "warn", "unknown", "ok"]);
  assert.deepEqual(out.counts, { ok: 1, warn: 1, critical: 1, unknown: 1 });
  assert.equal(out.allOk, false);
  assert.equal(out.rows[1].reason.key, "health.reason.lag");
  assert.equal(out.rows[1].reportedAt, "2026-01-01T00:00:00Z");
  assert.equal(out.rows[3].reason, null);
});

test("dashboard health is compact when all are ok, and scopes by instance", () => {
  const okOnly = dashboardHealth([agents[0]], "");
  assert.equal(okOnly.allOk, true);
  assert.equal(dashboardHealth([], "").allOk, false);
  assert.equal(dashboardHealth(null, "").rows.length, 0);
  const scoped = dashboardHealth(agents, "i-warn");
  assert.deepEqual(scoped.rows.map((r) => r.instanceId), ["i-warn"]);
});

test("two agents of one instance show the worst status", () => {
  const out = dashboardHealth(
    [
      { id: "x", instance_id: "i", health: { status: "ok" } },
      { id: "y", instance_id: "i", health: { status: "critical", reasons: [{ code: "read_error", message: "m" }] } },
    ],
    ""
  );
  assert.equal(out.rows.length, 1);
  assert.equal(out.rows[0].status, "critical");
});

test("badge counts warn plus critical and tolerates missing overview data", () => {
  assert.equal(agentsHealthBadge({ agents_health: { warn: 2, critical: 1 } }), 3);
  assert.equal(agentsHealthBadge({ agents_health: { warn: 0, critical: 0 } }), 0);
  assert.equal(agentsHealthBadge({}), 0);
  assert.equal(agentsHealthBadge(null), 0);
  assert.equal(agentsHealthBadge({ agents_health: { warn: "x", critical: -3 } }), 0);
});

test("filterAgentsByInstance keeps everything without a filter", () => {
  assert.equal(filterAgentsByInstance(agents, "").length, 5);
  assert.deepEqual(filterAgentsByInstance(agents, "i-ok").map((a) => a.id), ["a1"]);
  assert.equal(filterAgentsByInstance(null, "x"), null);
});
