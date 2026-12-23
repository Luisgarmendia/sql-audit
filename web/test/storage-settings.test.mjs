import test from "node:test";
import assert from "node:assert/strict";

const { validateHotDays, indexStatus, lateRowsStatus, MAX_HOT_DAYS } = await import(
  new URL("../src/lib/storageSettings.js", import.meta.url)
);

test("hot days accept integers from 0 to 3650 and normalize strings and numbers", () => {
  assert.equal(MAX_HOT_DAYS, 3650);
  assert.deepEqual(validateHotDays("0"), { ok: true, value: 0 });
  assert.deepEqual(validateHotDays(" 30 "), { ok: true, value: 30 });
  assert.deepEqual(validateHotDays(3650), { ok: true, value: 3650 });
  assert.deepEqual(validateHotDays(1), { ok: true, value: 1 });
});

test("hot days reject empty, fractional, negative and out of range values with a reason", () => {
  assert.deepEqual(validateHotDays(""), { ok: false, error: "required" });
  assert.deepEqual(validateHotDays(null), { ok: false, error: "required" });
  assert.deepEqual(validateHotDays(undefined), { ok: false, error: "required" });
  assert.deepEqual(validateHotDays("abc"), { ok: false, error: "integer" });
  assert.deepEqual(validateHotDays("1.5"), { ok: false, error: "integer" });
  assert.deepEqual(validateHotDays(2.5), { ok: false, error: "integer" });
  assert.deepEqual(validateHotDays("1e2"), { ok: false, error: "integer" });
  assert.deepEqual(validateHotDays("-1"), { ok: false, error: "range" });
  assert.deepEqual(validateHotDays("3651"), { ok: false, error: "range" });
});

test("index status maps building, ready, unavailable and unknown states", () => {
  assert.deepEqual(indexStatus({ search_index_state: "building", search_index_percent: 42.6 }), {
    state: "building",
    key: "settings.indexBuilding",
    vars: { percent: 43 },
  });
  assert.deepEqual(indexStatus({ search_index_state: "building", search_index_percent: 250 }).vars, { percent: 100 });
  assert.deepEqual(indexStatus({ search_index_state: "building" }).vars, { percent: 0 });
  assert.deepEqual(indexStatus({ search_index_state: "ready", search_index_percent: 100 }), {
    state: "ready",
    key: "settings.indexReady",
    vars: {},
  });
  assert.equal(indexStatus({ search_index_state: "unavailable" }).key, "settings.indexUnavailable");
  assert.deepEqual(indexStatus({}), { state: "unknown", key: "settings.indexUnknown", vars: {} });
  assert.equal(indexStatus(null).state, "unknown");
  assert.equal(indexStatus({ search_index_state: "weird" }).state, "unknown");
});

test("late rows status shows a count only when events wait for a late segment", () => {
  assert.deepEqual(lateRowsStatus({ archive_late_rows: 12 }), { pending: true, rows: 12 });
  assert.deepEqual(lateRowsStatus({ archive_late_rows: 0 }), { pending: false, rows: 0 });
  assert.deepEqual(lateRowsStatus({}), { pending: false, rows: 0 });
  assert.deepEqual(lateRowsStatus({ archive_late_rows: -3 }), { pending: false, rows: 0 });
  assert.deepEqual(lateRowsStatus(null), { pending: false, rows: 0 });
});
