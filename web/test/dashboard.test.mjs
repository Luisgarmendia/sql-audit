import test from "node:test";
import assert from "node:assert/strict";

const { deltaInfo, safeList } = await import(new URL("../src/lib/dashboard.js", import.meta.url));

test("delta is neutral without a comparable previous value", () => {
  assert.deepEqual(deltaInfo(12, null), { state: "neutral", pct: null });
  assert.deepEqual(deltaInfo(12, undefined), { state: "neutral", pct: null });
  assert.deepEqual(deltaInfo(12, 0), { state: "neutral", pct: null });
  assert.deepEqual(deltaInfo(0, 0), { state: "neutral", pct: null });
  assert.deepEqual(deltaInfo(12, Number.NaN), { state: "neutral", pct: null });
});

test("delta reports direction and rounded percentage", () => {
  assert.deepEqual(deltaInfo(12, 10), { state: "up", pct: 20 });
  assert.deepEqual(deltaInfo(8, 10), { state: "down", pct: 20 });
  assert.deepEqual(deltaInfo(10, 10), { state: "flat", pct: 0 });
  assert.deepEqual(deltaInfo(7, 3), { state: "up", pct: 133 });
});

test("delta treats a missing current value as zero", () => {
  assert.deepEqual(deltaInfo(undefined, 4), { state: "down", pct: 100 });
  assert.deepEqual(deltaInfo(null, 4), { state: "down", pct: 100 });
});

test("safeList keeps only object entries and tolerates missing data", () => {
  assert.deepEqual(safeList(undefined), []);
  assert.deepEqual(safeList(null), []);
  assert.deepEqual(safeList("nope"), []);
  assert.deepEqual(safeList([{ a: 1 }, null, 2, { b: 2 }]), [{ a: 1 }, { b: 2 }]);
});
