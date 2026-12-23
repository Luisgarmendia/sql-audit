import test from "node:test";
import assert from "node:assert/strict";

const { filterDatabases, mergeDatabases, statusCounts } = await import(
  new URL("../src/lib/databaseList.js", import.meta.url)
);

const inv = (database_name, status, extra = {}) => ({
  instance_id: "i1", database_name, status, tables: 0, columns: 0, updated_at: "",
  reported_at: status === "unknown" ? null : "2026-05-01T10:00:00Z", ...extra,
});
const seen = (instance_id, database_name) => ({ instance_id, database_name, event_count: 3, last_event_at: "2026-05-01T09:00:00Z" });
const rows = mergeDatabases(
  [
    inv("ok", "read", { tables: 2, columns: 9, updated_at: "2026-05-01T10:00:00Z" }),
    inv("locked", "no_permission", { tables: 4, columns: 8, updated_at: "2026-03-01T10:00:00Z" }),
    inv("off", "offline"),
    inv("master", "system"),
    inv("bad", "error"),
  ],
  [seen("i1", "ok"), seen("i1", "gone"), seen("i2", "old")]
);
const row = (name) => rows.find((r) => r.database_name === name);

test("every database is listed with its state and event activity", () => {
  assert.deepEqual(rows.map((r) => [r.database_name, r.status]), [
    ["bad", "error"], ["gone", "not_listed"], ["locked", "no_permission"], ["master", "system"],
    ["off", "offline"], ["ok", "read"], ["old", "unknown"],
  ]);
  assert.equal(row("ok").event_count, 3);
});

test("old inventory of an unreadable database stays, marked stale", () => {
  assert.deepEqual([row("locked").hasInventory, row("locked").stale, row("locked").tables], [true, true, 4]);
  assert.deepEqual([row("off").hasInventory, row("off").stale], [false, false]);
  assert.equal(row("ok").stale, false);
});

test("counts separate read, not readable, system and not reported", () => {
  assert.deepEqual(statusCounts(rows), { read: 1, unreadable: 3, system: 1, unknown: 1 });
});

test("filter by state and search", () => {
  const names = (opts) => filterDatabases(rows, opts).map((r) => r.database_name);
  assert.deepEqual(names({ state: "unreadable" }), ["bad", "locked", "off"]);
  assert.deepEqual(names({ state: "system" }), ["master"]);
  assert.deepEqual(names({ state: "all", query: " OF " }), ["off"]);
  assert.equal(names({}).length, rows.length);
});

test("an older server shows no states", () => {
  const old = mergeDatabases(
    [{ instance_id: "i1", database_name: "ok", tables: 1, columns: 2, updated_at: "2026-05-01T10:00:00Z" }],
    [seen("i1", "gone")]
  );
  assert.deepEqual(old.map((r) => [r.database_name, r.status, r.hasInventory, r.stale]), [
    ["gone", "", false, false], ["ok", "", true, false],
  ]);
  assert.equal(statusCounts(old), null);
});
