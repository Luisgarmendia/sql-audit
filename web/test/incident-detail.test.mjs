import test from "node:test";
import assert from "node:assert/strict";

globalThis.$state = (value) => value;
const {
  groupChips,
  incidentDurationSeconds,
  fmtDuration,
  peakCount,
  auditLinkFilters,
  seriesChart,
  exclusionCandidates,
  incidentEventsPath,
  NOTE_MAX_LENGTH,
} = await import(new URL("../src/lib/incidentDetail.js", import.meta.url));
const { parseUrlState, buildQuery, DEFAULT_FILTERS } = await import(new URL("../src/lib/url.js", import.meta.url));

test("groupChips lists non-empty group values in stable field order", () => {
  assert.deepEqual(groupChips({ client_host: "10.0.0.1", principal: "DOM\\x", empty: "" }), [
    { field: "principal", value: "DOM\\x" },
    { field: "client_host", value: "10.0.0.1" },
  ]);
  assert.deepEqual(groupChips(null), []);
  assert.deepEqual(groupChips({}), []);
});

test("incidentDurationSeconds uses closed_at or now and never goes negative", () => {
  const opened = "2026-01-01T00:00:00Z";
  assert.equal(incidentDurationSeconds(opened, "2026-01-01T00:05:00Z", 0), 300);
  assert.equal(incidentDurationSeconds(opened, null, Date.parse("2026-01-01T01:00:00Z")), 3600);
  assert.equal(incidentDurationSeconds(opened, null, Date.parse("2025-12-31T00:00:00Z")), 0);
  assert.equal(incidentDurationSeconds("", null, 5), 0);
});

test("fmtDuration is compact", () => {
  assert.equal(fmtDuration(0), "0s");
  assert.equal(fmtDuration(45), "45s");
  assert.equal(fmtDuration(300), "5m");
  assert.equal(fmtDuration(3900), "1h 5m");
  assert.equal(fmtDuration(90000), "1d 1h");
});

test("peakCount returns the highest per-bucket count", () => {
  assert.equal(peakCount({ points: [{ at: "a", count: 2 }, { at: "b", count: 9 }, { at: "c", count: 4 }] }), 9);
  assert.equal(peakCount({ points: [] }), 0);
  assert.equal(peakCount(null), 0);
});

test("auditLinkFilters combines rule filter, group values and range", () => {
  const detail = {
    rule: { filter: { action: " LOGIN ", category: "security", success: false, instance: "i1", database: "db" } },
    group: { principal: "DOM\\x", client_host: "1.2.3.4" },
    range: { from: "2026-01-01T00:00:00Z", to: "2026-01-01T01:00:00Z" },
  };
  assert.deepEqual(auditLinkFilters(detail), {
    q: "LOGIN",
    category: "security",
    outcome: "failed",
    instance: "i1",
    database: "db",
    principal: "DOM\\x",
    client_host: "1.2.3.4",
    range: "custom",
    from: "2026-01-01T00:00:00Z",
    to: "2026-01-01T01:00:00Z",
  });
});

test("auditLinkFilters lets group instance, database and action refine the rule filter", () => {
  const f = auditLinkFilters({
    rule: { filter: { success: true } },
    group: { instance_id: "i9", database_name: "d9", action: "DROP" },
    range: { from: "f", to: "t" },
  });
  assert.equal(f.instance, "i9");
  assert.equal(f.database, "d9");
  assert.equal(f.q, "DROP");
  assert.equal(f.outcome, "success");
  assert.equal(f.principal, "");
});

test("seriesChart maps points to svg coordinates with a threshold line", () => {
  const chart = seriesChart(
    { threshold: 5, points: [{ at: "t0", count: 0 }, { at: "t1", count: 10 }, { at: "t2", count: 5 }] },
    200,
    100
  );
  assert.equal(chart.max, 10);
  assert.deepEqual(
    chart.points.map((p) => [p.x, p.y]),
    [[0, 100], [100, 0], [200, 50]]
  );
  assert.equal(chart.thresholdY, 50);
});

test("seriesChart scales to the threshold when it exceeds the peak and handles empty data", () => {
  const chart = seriesChart({ threshold: 20, points: [{ at: "t0", count: 5 }] }, 100, 100);
  assert.equal(chart.max, 20);
  assert.equal(chart.thresholdY, 0);
  assert.equal(chart.points[0].x, 0);
  assert.deepEqual(seriesChart({ threshold: 0, points: [] }, 100, 100).points, []);
  assert.deepEqual(seriesChart(null, 100, 100).points, []);
});

test("exclusionCandidates maps group fields to noise exclusion fields", () => {
  assert.deepEqual(
    exclusionCandidates({ principal: "p", client_host: "h", action: "a", database_name: "d", instance_id: "i" }),
    [
      { field: "principal", value: "p" },
      { field: "client_host", value: "h" },
      { field: "action", value: "a" },
      { field: "database", value: "d" },
    ]
  );
  assert.deepEqual(exclusionCandidates({ instance_id: "i" }), []);
});

test("incidentEventsPath builds paginated and csv urls", () => {
  assert.equal(incidentEventsPath("a/b", { limit: 50, offset: 100 }), "/api/incidents/a%2Fb/events?limit=50&offset=100");
  assert.equal(incidentEventsPath("x", { format: "csv" }), "/api/incidents/x/events?format=csv");
  assert.equal(NOTE_MAX_LENGTH, 2000);
});

test("deep link incident id is parsed and written for the alarms view only", () => {
  assert.equal(parseUrlState("?view=alarms&incident=inc-1").incident, "inc-1");
  assert.equal(parseUrlState("?view=audit&incident=inc-1").incident, "");
  assert.equal(parseUrlState("?view=alarms").incident, "");
  assert.equal(buildQuery({ view: "alarms", filters: DEFAULT_FILTERS, page: 1, incident: "inc-1" }), "?view=alarms&incident=inc-1");
  assert.equal(buildQuery({ view: "alarms", filters: DEFAULT_FILTERS, page: 1 }), "?view=alarms");
  assert.equal(buildQuery({ view: "audit", filters: DEFAULT_FILTERS, page: 1, incident: "inc-1" }), "?view=audit");
});

test("principal and client_host filters roundtrip through the audit url", () => {
  const filters = { ...DEFAULT_FILTERS, principal: "DOM\\x", client_host: "1.2.3.4" };
  const query = buildQuery({ view: "audit", filters, page: 1 });
  assert.deepEqual(parseUrlState(query).filters, filters);
  assert.equal(parseUrlState("?view=audit").filters.principal, "");
});

test("audit links ignore filter operators they cannot express", async () => {
  const { auditLinkFilters } = await import(new URL("../src/lib/incidentDetail.js", import.meta.url));
  const link = auditLinkFilters({ rule: { filter: { category: { in: ["ddl", "admin"] }, instance: { ne: "x" }, database: [{ eq: "a" }] } } });
  assert.equal(link.category, "");
  assert.equal(link.instance, "");
  assert.equal(link.database, "");
  assert.equal(auditLinkFilters({ rule: { filter: { category: "ddl" } } }).category, "ddl");
});
