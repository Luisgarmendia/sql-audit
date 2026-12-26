import test from "node:test";
import assert from "node:assert/strict";

const {
  integrityInstanceOptions,
  integrityKnownIds,
  integrityShortcut,
  integrityTargetId,
  mapReconciliation,
  missingHoursForInstance,
  reconciliationStatus,
  resolveIntegrityInstance,
  sealsExportPath,
  sealsPath,
  sealsSummaryState,
  shortHash,
  verifyPath,
  verifyRange,
} = await import(new URL("../src/lib/integrity.js", import.meta.url));
const { integrityEn, integrityEs } = await import(
  new URL("../src/lib/i18n.integrity.js", import.meta.url)
);

test("reconciliation rows expose ok, falta and sobra states", () => {
  assert.equal(reconciliationStatus(0), "ok");
  assert.equal(reconciliationStatus(-3), "falta");
  assert.equal(reconciliationStatus(2), "sobra");
  assert.equal(reconciliationStatus(Number.NaN), "ok");

  const mapped = mapReconciliation({
    instance_id: "i1",
    started_at: "2026-05-01T00:00:00Z",
    rows: [
      { file_name: "a.sqlaudit", delivered: 10, stored: 10, difference: 0 },
      { file_name: "b.sqlaudit", delivered: 10, stored: 7, difference: -3 },
      { file_name: "c.sqlaudit", delivered: 4, stored: 6, difference: 2 },
    ],
    summary: { files: 3, delivered: 24, stored: 23, ok: false },
  });
  assert.equal(mapped.startedAt, "2026-05-01T00:00:00Z");
  assert.deepEqual(mapped.rows.map((row) => row.status), ["ok", "falta", "sobra"]);
  assert.deepEqual(mapped.rows[1], {
    fileName: "b.sqlaudit",
    delivered: 10,
    stored: 7,
    difference: -3,
    status: "falta",
  });
  assert.deepEqual(mapped.summary, { files: 3, delivered: 24, stored: 23, ok: false });
});

test("reconciliation tolerates an empty response and fills missing summary values", () => {
  const empty = mapReconciliation({ rows: [], summary: { files: 0, delivered: 0, stored: 0, ok: true } });
  assert.deepEqual(empty, {
    startedAt: null,
    rows: [],
    summary: { files: 0, delivered: 0, stored: 0, ok: true },
  });
  const fallback = mapReconciliation({ rows: [{ file_name: "x", delivered: 2, stored: 2 }] });
  assert.deepEqual(fallback.summary, { files: 1, delivered: 2, stored: 2, ok: true });
});

test("verify range covers the listed seals or the last 24 hours", () => {
  const seals = [
    { period_start: "2026-05-01T02:00:00Z", period_end: "2026-05-01T03:00:00Z" },
    { period_start: "2026-05-01T00:00:00Z", period_end: "2026-05-01T01:00:00Z" },
  ];
  assert.deepEqual(verifyRange(seals, Date.parse("2026-05-02T12:00:00Z")), {
    from: "2026-05-01T00:00:00Z",
    to: "2026-05-01T03:00:00Z",
  });
  assert.deepEqual(verifyRange([], Date.parse("2026-05-02T12:00:00Z")), {
    from: "2026-05-01T12:00:00Z",
    to: "2026-05-02T12:00:00Z",
  });
  assert.deepEqual(verifyRange(null, Date.parse("2026-05-02T12:00:00Z")), {
    from: "2026-05-01T12:00:00Z",
    to: "2026-05-02T12:00:00Z",
  });
});

test("integrity paths encode the instance and verification bounds", () => {
  assert.equal(sealsPath("i1"), "/api/integrity/seals?instance_id=i1");
  assert.equal(sealsExportPath("i 1/2"), "/api/integrity/seals?instance_id=i+1%2F2&format=json");

  const path = verifyPath(
    "i1",
    [{ period_start: "2026-05-01T00:00:00Z", period_end: "2026-05-01T01:00:00Z" }],
    Date.parse("2026-05-02T12:00:00Z")
  );
  const url = new URL(path, "http://local");
  assert.equal(url.pathname, "/api/integrity/verify");
  assert.equal(url.searchParams.get("instance_id"), "i1");
  assert.equal(url.searchParams.get("from"), "2026-05-01T00:00:00Z");
  assert.equal(url.searchParams.get("to"), "2026-05-01T01:00:00Z");
});

test("short hashes keep the ends and leave short values untouched", () => {
  const hash = "a".repeat(32) + "b".repeat(32);
  assert.equal(shortHash(hash), "aaaaaaaa…bbbbbbbb");
  assert.equal(shortHash("1234"), "1234");
  assert.equal(shortHash(""), "");
  assert.equal(shortHash(null), "");
});

test("integrity instance options merge instances and agents and keep an unknown current", () => {
  const instances = [
    { id: "sql-01", name: "SQL 01" },
    { id: "sql-02", name: "sql-02" },
    { id: "sql-01", name: "Duplicated" },
  ];
  const agents = [
    { id: "a1", instance_id: "sql-02" },
    { id: "a2", instance_id: "sql-03" },
    { id: "a3", instance_id: "  " },
  ];
  assert.deepEqual(integrityKnownIds(instances, agents), ["sql-01", "sql-02", "sql-03"]);
  assert.deepEqual(integrityKnownIds(null, null), []);

  const options = integrityInstanceOptions(instances, agents, "missing");
  assert.deepEqual(options.map((option) => option.label), [
    "SQL 01 (sql-01)",
    "sql-02",
    "sql-03",
    "missing",
  ]);
  assert.deepEqual(options.map((option) => option.value), [
    "sql-01",
    "sql-02",
    "sql-03",
    "missing",
  ]);
  assert.equal(integrityInstanceOptions(instances, agents, "").length, 3);
  assert.deepEqual(integrityInstanceOptions(null, null, ""), []);
});

test("integrity instance selection keeps a known request or falls back to the first known", () => {
  const known = ["sql-01", "sql-02"];
  assert.equal(resolveIntegrityInstance(null, known), "sql-01");
  assert.equal(resolveIntegrityInstance("sql-02", known), "sql-02");
  assert.equal(resolveIntegrityInstance("sql-09", known), "sql-01");
  assert.equal(resolveIntegrityInstance("sql-09", []), "sql-09");
  assert.equal(resolveIntegrityInstance(null, []), null);
  assert.equal(resolveIntegrityInstance("   ", known), "sql-01");
});

test("missing seal hours come from the selected instance attention block", () => {
  const attention = {
    integrity: {
      missing_hours: 9,
      instances: [
        { instance_id: "sql-01", name: "SQL 01", missing_hours: 3, valid: false },
        { instance_id: "sql-02", name: "SQL 02", missing_hours: 0, valid: true },
      ],
    },
  };
  assert.equal(missingHoursForInstance(attention, "sql-01"), 3);
  assert.equal(missingHoursForInstance(attention, "sql-02"), 0);
  assert.equal(missingHoursForInstance(attention, "missing"), 0);
  assert.equal(missingHoursForInstance(null, "sql-01"), 0);
  assert.equal(missingHoursForInstance({}, "sql-01"), 0);
});

test("seals summary reports none, zero and the count with the latest seal end", () => {
  assert.deepEqual(sealsSummaryState(null), { state: "none", count: 0, last: null });
  assert.deepEqual(sealsSummaryState(undefined), { state: "none", count: 0, last: null });
  assert.deepEqual(sealsSummaryState([]), { state: "zero", count: 0, last: null });
  const seals = [
    { period_end: "2026-05-01T03:00:00Z" },
    { period_end: "2026-05-01T01:00:00Z" },
    { period_end: "2026-05-01T05:00:00Z" },
    { period_end: "2026-05-01T05:00:00Z" },
  ];
  assert.deepEqual(sealsSummaryState(seals), {
    state: "many",
    count: 4,
    last: "2026-05-01T05:00:00Z",
  });
});

test("integrity shortcuts map i/s/v/r and ignore modifiers and held keys", () => {
  assert.equal(integrityShortcut({ key: "i" }), "instance");
  assert.equal(integrityShortcut({ key: "s" }), "seal");
  assert.equal(integrityShortcut({ key: "v" }), "verify");
  assert.equal(integrityShortcut({ key: "r" }), "refresh");
  assert.equal(integrityShortcut({ key: "r", repeat: true }), "refresh");
  assert.equal(integrityShortcut({ key: "i", repeat: true }), null);
  assert.equal(integrityShortcut({ key: "s", repeat: true }), null);
  assert.equal(integrityShortcut({ key: "v", repeat: true }), null);
  for (const modifier of [{ ctrlKey: true }, { metaKey: true }, { altKey: true }]) {
    assert.equal(integrityShortcut({ key: "s", ...modifier }), null);
    assert.equal(integrityShortcut({ key: "r", ...modifier }), null);
  }
  assert.equal(integrityShortcut({ key: "j" }), null);
  assert.equal(integrityShortcut({ key: "I" }), null);
  assert.equal(integrityShortcut({}), null);
  assert.equal(integrityShortcut(null), null);
});

test("integrity entry targets accept an agent row, a notice instance id and ignore empty values", () => {
  assert.equal(integrityTargetId({ instance_id: "i1", id: "a1" }), "i1");
  assert.equal(integrityTargetId({ id: "i2" }), "i2");
  assert.equal(integrityTargetId(" i3 "), "i3");
  assert.equal(integrityTargetId(""), "");
  assert.equal(integrityTargetId(null), "");
  assert.equal(integrityTargetId({}), "");
});

test("integrity translation tables keep ES and EN key parity", () => {
  const enKeys = Object.keys(integrityEn).sort();
  const esKeys = Object.keys(integrityEs).sort();
  assert.deepEqual(esKeys, enKeys);
  for (const key of enKeys) {
    assert.equal(typeof integrityEn[key], "string", "en missing " + key);
    assert.ok(integrityEn[key].length > 0, "en empty " + key);
    assert.equal(typeof integrityEs[key], "string", "es missing " + key);
    assert.ok(integrityEs[key].length > 0, "es empty " + key);
  }
  for (const key of [
    "integrity.filterInstance",
    "integrity.noInstances",
    "integrity.emptyInstancesTitle",
    "integrity.emptyInstancesDetail",
    "integrity.missingHours",
    "integrity.sealsNone",
    "integrity.sealsZero",
    "integrity.sealsSummary",
    "integrity.refresh",
  ]) {
    assert.equal(typeof integrityEn[key], "string", "en missing " + key);
    assert.equal(typeof integrityEs[key], "string", "es missing " + key);
  }
});
