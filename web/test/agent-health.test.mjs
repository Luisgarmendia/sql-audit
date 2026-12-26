import test from "node:test";
import assert from "node:assert/strict";

const {
  healthStatus,
  reasonDescriptor,
  mainReason,
  dashboardHealth,
  agentsHealthBadge,
  filterAgentsByInstance,
  readingModeLabel,
  readingModeSeverity,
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

const {
  reasonSeverity,
  followedCoverage,
  agentServiceName,
  namedInstanceHint,
} = await import(new URL("../src/lib/agentHealth.js", import.meta.url));

test("offline and drift reasons are localized and keep the server detail", () => {
  const off = reasonDescriptor({ code: "agent_offline", message: "Agente sin reportar desde hace 12 min" }, []);
  assert.deepEqual(off, {
    key: "health.reason.agent_offline",
    vars: { minutes: 12 },
    bytes: null,
    text: "Agente sin reportar desde hace 12 min",
  });
  const offNoN = reasonDescriptor({ code: "agent_offline", message: "Agente sin reportar" }, []);
  assert.equal(offNoN.key, null);
  assert.equal(offNoN.text, "Agente sin reportar");

  const drift = reasonDescriptor({ code: "audit_drift", message: "Falta el grupo AUDIT_CHANGE_GROUP" }, []);
  assert.equal(drift.key, "health.reason.audit_drift");
  assert.equal(drift.detail, "Falta el grupo AUDIT_CHANGE_GROUP");
  const extra = reasonDescriptor({ code: "audit_drift_extra", message: "Grupo adicional X" }, []);
  assert.equal(extra.key, "health.reason.audit_drift_extra");
  assert.equal(extra.detail, "Grupo adicional X");
  const unk = reasonDescriptor({ code: "drift_unknown", message: "Sin permiso para verificar la configuración" }, []);
  assert.equal(unk.key, "health.reason.drift_unknown");
  assert.equal(unk.detail, undefined);
});

test("reason severity covers offline and drift codes", () => {
  assert.equal(reasonSeverity("agent_offline"), "critical");
  assert.equal(reasonSeverity("audit_drift"), "critical");
  assert.equal(reasonSeverity("audit_drift_extra"), "warn");
  assert.equal(reasonSeverity("drift_unknown"), "warn");
  assert.equal(reasonSeverity("lag"), "warn");
  assert.equal(reasonSeverity("audit_stopped"), "critical");
  assert.equal(reasonSeverity("no_data"), "unknown");
  assert.equal(reasonSeverity("future"), "unknown");
});

test("main reason prefers the most severe reason, keeping server order on ties", () => {
  const h = {
    status: "critical",
    reasons: [
      { code: "audit_drift_extra", message: "extra" },
      { code: "audit_drift", message: "falta" },
      { code: "agent_offline", message: "Agente sin reportar desde hace 9 min" },
    ],
  };
  assert.equal(mainReason(h).key, "health.reason.audit_drift");
  const warns = { reasons: [{ code: "drift_unknown", message: "a" }, { code: "audit_drift_extra", message: "b" }] };
  assert.equal(mainReason(warns).key, "health.reason.drift_unknown");
});

const cov = [
  { instance: "i", database: "evodb", schema: "dbo", table: "b", covered_by_spec: false },
  { instance: "i", database: "evodb", schema: "dbo", table: "a", covered_by_spec: true },
  { instance: "i", database: "adm", schema: "hr", table: "emp", covered_by_spec: false },
];

test("followed coverage lists uncovered tables first and filters by state and text", () => {
  const all = followedCoverage({ followed_coverage: cov }, {});
  assert.equal(all.total, 3);
  assert.equal(all.covered, 1);
  assert.equal(all.uncovered, 2);
  assert.deepEqual(all.rows.map((r) => r.name), ["adm.hr.emp", "evodb.dbo.b", "evodb.dbo.a"]);
  assert.deepEqual(all.rows.map((r) => r.covered), [false, false, true]);
  const unc = followedCoverage({ followed_coverage: cov }, { filter: "uncovered" });
  assert.equal(unc.rows.length, 2);
  assert.equal(unc.total, 3);
  const c = followedCoverage({ followed_coverage: cov }, { filter: "covered" });
  assert.deepEqual(c.rows.map((r) => r.name), ["evodb.dbo.a"]);
  const q = followedCoverage({ followed_coverage: cov }, { query: " EMP " });
  assert.deepEqual(q.rows.map((r) => r.name), ["adm.hr.emp"]);
  const bad = followedCoverage({ followed_coverage: cov }, { filter: "nope" });
  assert.equal(bad.rows.length, 3);
});

test("followed coverage tolerates missing data (hidden when empty or truncated)", () => {
  for (const h of [undefined, null, {}, { followed_coverage: null }, { followed_coverage: [] }]) {
    const out = followedCoverage(h, {});
    assert.deepEqual(out, { rows: [], total: 0, covered: 0, uncovered: 0, available: false });
  }
  assert.equal(followedCoverage({ followed_coverage: cov }, {}).available, true);
  assert.deepEqual(followedCoverage({ followed_coverage: [null, 5, { table: "x" }] }, {}).rows.map((r) => r.name), ["x"]);
});

test("agent service name mirrors the control plane suffix rule", () => {
  assert.equal(agentServiceName("sql-01"), "SqlAuditAgent$sql-01");
  assert.equal(agentServiceName("SQL-01"), "SqlAuditAgent$sql-01-aca38e79");
  assert.equal(agentServiceName("srv.corp.local"), "SqlAuditAgent$srv_corp_local-e1af09ad");
  assert.equal(agentServiceName("123456789012345678901234567890abc"), "SqlAuditAgent$12345678901234567890123-42505ab4");
  assert.equal(agentServiceName("ñandú-1"), "SqlAuditAgent$_and_-1-0091b119");
  assert.equal(agentServiceName(""), "");
  assert.equal(agentServiceName(undefined), "");
});

test("named instance hint requires an explicit port for HOST\\INSTANCE", () => {
  assert.deepEqual(namedInstanceHint("srv\\INST1", ""), { named: true, portMissing: true });
  assert.deepEqual(namedInstanceHint("srv\\INST1", "1450"), { named: true, portMissing: false });
  assert.deepEqual(namedInstanceHint("srv", ""), { named: false, portMissing: false });
  assert.deepEqual(namedInstanceHint(undefined, ""), { named: false, portMissing: false });
});

test("an outdated audit script is an informative reason with its own label", async () => {
  const { reasonDescriptor, reasonSeverity, mainReason } = await import(new URL("../src/lib/agentHealth.js", import.meta.url));
  assert.equal(reasonSeverity("audit_script_outdated"), "info");
  const described = reasonDescriptor({ code: "audit_script_outdated", message: "m" });
  assert.equal(described["key"], "health.reason.audit_script_outdated");
  const main = mainReason({ reasons: [{ code: "audit_script_outdated" }, { code: "audit_drift_extra", message: "x" }] });
  assert.equal(main["key"], "health.reason.audit_drift_extra");
});

test("resilience reasons have severity, localized titles and server detail", () => {
  assert.equal(reasonSeverity("exclusions_degraded"), "warn");
  assert.equal(reasonSeverity("coverage_at_risk"), "warn");
  assert.equal(reasonSeverity("coverage_exceeded"), "critical");

  const degraded = reasonDescriptor({ code: "exclusions_degraded", message: "3 reglas aplican; reintento en 10 min" }, []);
  assert.equal(degraded.key, "health.reason.exclusions_degraded");
  assert.equal(degraded.text, "3 reglas aplican; reintento en 10 min");
  assert.equal(degraded.detail, "3 reglas aplican; reintento en 10 min");

  const risk = reasonDescriptor({
    code: "coverage_at_risk",
    message: "Cobertura de auditoría: ~10.0 h; el agente está atrasado 6.0 h (riesgo de perder eventos antes de leerlos)",
  }, []);
  assert.equal(risk.key, "health.reason.coverage_at_risk");
  assert.match(risk.detail, /~10\.0 h/);

  const exceeded = reasonDescriptor({
    code: "coverage_exceeded",
    message: "Cobertura de auditoría: ~10.0 h; el agente está atrasado 12.0 h (los archivos de auditoría pueden estar rotando y perdiéndose)",
  }, []);
  assert.equal(exceeded.key, "health.reason.coverage_exceeded");
  assert.match(exceeded.detail, /perdiéndose/);

  const fallback = reasonDescriptor({ code: "coverage_exceeded", message: "" }, []);
  assert.equal(fallback.key, "health.reason.coverage_exceeded");
  assert.equal(fallback.detail, undefined);
});

test("resilience reasons keep their severity order and do not hide other reasons", () => {
  const h = {
    status: "critical",
    reasons: [
      { code: "exclusions_degraded", message: "reducidas" },
      { code: "coverage_at_risk", message: "riesgo" },
      { code: "coverage_exceeded", message: "excedida" },
    ],
  };
  assert.equal(mainReason(h).key, "health.reason.coverage_exceeded");
  assert.equal(mainReason(h).detail, "excedida");
  const out = dashboardHealth([{ id: "a1", instance_id: "i1", health: h }], "");
  assert.equal(out.rows[0].reason.key, "health.reason.coverage_exceeded");
  assert.equal(out.rows[0].status, "critical");
});

test("reading_degraded is a warn reason with a localized title and server detail", () => {
  assert.equal(reasonSeverity("reading_degraded"), "warn");
  const degraded = reasonDescriptor({
    code: "reading_degraded",
    message: "El agente lee la ruta de auditoría con un solo cursor en lugar de archivo por archivo",
    path: "D:\\a",
  }, []);
  assert.equal(degraded.key, "health.reason.reading_degraded");
  assert.equal(degraded.detail, "El agente lee la ruta de auditoría con un solo cursor en lugar de archivo por archivo");
  const noMessage = reasonDescriptor({ code: "reading_degraded", message: "" }, []);
  assert.equal(noMessage.key, "health.reason.reading_degraded");
  assert.equal(noMessage.detail, undefined);
  const h = { reasons: [{ code: "reading_degraded", message: "lectura degradada" }, { code: "audit_stopped", message: "detenida" }] };
  assert.equal(mainReason(h).key, "health.reason.audit_stopped");
});

test("reading mode helpers label known modes and hide an empty one", () => {
  assert.equal(readingModeLabel(""), "");
  assert.equal(readingModeLabel(undefined), "");
  assert.equal(readingModeLabel("per_file"), "health.readingMode.per_file");
  assert.equal(readingModeLabel("whole_pattern"), "health.readingMode.whole_pattern");
  assert.equal(readingModeLabel("full_scan_fallback"), "health.readingMode.full_scan_fallback");
  assert.equal(readingModeLabel("future_mode"), "");
  assert.equal(readingModeSeverity("per_file"), "ok");
  assert.equal(readingModeSeverity("whole_pattern"), "warn");
  assert.equal(readingModeSeverity("full_scan_fallback"), "warn");
  assert.equal(readingModeSeverity(""), "unknown");
  assert.equal(readingModeSeverity("future_mode"), "unknown");
});

test("audit_notice is a warn reason with a localized title and the server detail", () => {
  assert.equal(reasonSeverity("audit_notice"), "warn");
  const notice = reasonDescriptor({
    code: "audit_notice",
    message: "Algunos registros de auditoría no se pudieron leer",
    path: "D:\\a",
  }, []);
  assert.equal(notice.key, "health.reason.audit_notice");
  assert.equal(notice.text, "Algunos registros de auditoría no se pudieron leer");
  assert.equal(notice.detail, "Algunos registros de auditoría no se pudieron leer");
  const empty = reasonDescriptor({ code: "audit_notice", message: "" }, []);
  assert.equal(empty.key, "health.reason.audit_notice");
  assert.equal(empty.detail, undefined);
  const h = { reasons: [{ code: "audit_notice", message: "aviso" }, { code: "read_error", message: "error" }] };
  assert.equal(mainReason(h).key, "health.reason.read_error");
});
