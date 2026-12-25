import test from "node:test";
import assert from "node:assert/strict";

const {
  mapReconciliation,
  reconciliationStatus,
  sealsExportPath,
  sealsPath,
  shortHash,
  verifyPath,
  verifyRange,
} = await import(new URL("../src/lib/integrity.js", import.meta.url));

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
