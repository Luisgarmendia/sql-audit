import test from "node:test";
import assert from "node:assert/strict";

globalThis.$state = (value) => value;
const {
  rowCountKey,
  rowCountFor,
  normalizeRowCounts,
  upsertRowCount,
  rowCountStatus,
  rowCountsPayload,
  rowCountsScriptPath,
  queryChip,
  queryResultView,
  queryResultRowsView,
} = await import(new URL("../src/lib/rowCounts.js", import.meta.url));
const { dictionaries } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));

test("row-count database keys, lookup and normalization keep only enabled items", () => {
  assert.equal(rowCountKey("i1", "App"), "i1\u0000App");
  const items = normalizeRowCounts({
    items: [
      { instance_id: "i1", database_name: "App", enabled: true, enabled_at: "t1", script_applied: false, last_batch_at: null },
      { instance_id: "i2", database_name: "Other", enabled: false },
    ],
  });
  assert.deepEqual(items, [
    { instance_id: "i1", database_name: "App", enabled: true, enabled_at: "t1", script_applied: false, last_batch_at: null },
    { instance_id: "i2", database_name: "Other", enabled: false, enabled_at: null, script_applied: false, last_batch_at: null },
  ]);
  assert.equal(rowCountFor(items, "i1", "App").script_applied, false);
  assert.equal(rowCountFor(items, "i1", "Nope"), null);
  assert.deepEqual(normalizeRowCounts(null), []);
});

test("upsert adds an enabled row, replaces it and removes a disabled one", () => {
  const pending = { instance_id: "i1", database_name: "App", enabled: true, script_applied: false };
  const list = upsertRowCount([], pending);
  assert.deepEqual(list, [pending]);
  const applied = { ...pending, script_applied: true, last_batch_at: "2026-05-01T10:00:00Z" };
  assert.deepEqual(upsertRowCount(list, applied), [applied]);
  assert.deepEqual(upsertRowCount(list, { ...pending, enabled: false }), []);
});

test("row-count status follows enabled and script_applied", () => {
  assert.equal(rowCountStatus(null), "off");
  assert.equal(rowCountStatus({ enabled: false }), "off");
  assert.equal(rowCountStatus({ enabled: true, script_applied: false }), "pending");
  assert.equal(rowCountStatus({ enabled: true, script_applied: true }), "applied");
});

test("row-counts PUT body and script path are exact", () => {
  const db = { instance_id: "i 1", database_name: "A&B" };
  assert.deepEqual(rowCountsPayload(db, true), { instance_id: "i 1", database_name: "A&B", enabled: true });
  assert.deepEqual(rowCountsPayload(db, false), { instance_id: "i 1", database_name: "A&B", enabled: false });
  assert.equal(
    rowCountsScriptPath(db, { download: true }),
    "/api/row-counts/script?instance_id=i+1&database_name=A%26B&download=1"
  );
  assert.equal(
    rowCountsScriptPath(db, { download: false }),
    "/api/row-counts/script?instance_id=i+1&database_name=A%26B"
  );
});

test("query chip only appears for linked access rows with a row count", () => {
  assert.equal(queryChip(null), null);
  assert.equal(queryChip({ action: "SELECT" }), null);
  assert.equal(queryChip({ query_unlinked: true, query_rows: 10, query_ms: 50 }), null);
  assert.deepEqual(queryChip({ query_rows: 5, query_unlinked: false }), { rows: 5, ms: null });
  assert.deepEqual(queryChip({ query_rows: 1284, query_ms: 1000 }), { rows: 1284, ms: 1000 });
  assert.equal(queryChip({ query_rows: null, query_ms: 1000 }), null);
});

test("query result view reads linked counts, ordered tables and unlinked state", () => {
  const linked = queryResultView({
    rows_returned: 7,
    rows_affected: 5,
    duration_ms: 1000,
    tables: ["dbo.A", "dbo.B", "dbo.A"],
    batch_id: "b1",
    batch_occurred_at: "2026-05-01T10:00:00Z",
  });
  assert.equal(linked.linked, true);
  assert.equal(linked.unlinked, "");
  assert.equal(linked.rowsReturned, 7);
  assert.equal(linked.rowsAffected, 5);
  assert.equal(linked.durationMs, 1000);
  assert.deepEqual(linked.tables, ["dbo.A", "dbo.B", "dbo.A"]);
  assert.equal(linked.batchId, "b1");
  assert.deepEqual(linked.linkedEvents, []);

  const unlinked = queryResultView({ unlinked: "ambiguous" });
  assert.equal(unlinked.linked, false);
  assert.equal(unlinked.unlinked, "ambiguous");
  assert.equal(queryResultView(null), null);
  assert.equal(queryResultView({}), null);

  const batch = queryResultView({ rows_returned: 1, rows_affected: 2, duration_ms: 3, tables: [], linked_events: [{ id: "a1" }] });
  assert.deepEqual(batch.linkedEvents, [{ id: "a1" }]);
  assert.deepEqual(batch.tables, []);
});

test("query result rows show the applicable returned/affected counts", () => {
  const view = (r, a) => queryResultView({ rows_returned: r, rows_affected: a, duration_ms: 1, tables: [] });
  assert.deepEqual(queryResultRowsView(view(7, 0)), { returned: 7, affected: null });
  assert.deepEqual(queryResultRowsView(view(0, 5)), { returned: null, affected: 5 });
  assert.deepEqual(queryResultRowsView(view(7, 5)), { returned: 7, affected: 5 });
  assert.deepEqual(queryResultRowsView(view(0, 0)), { returned: 0, affected: 0 });
  assert.deepEqual(queryResultRowsView(queryResultView({ unlinked: "missing" })), { returned: null, affected: null });
  assert.deepEqual(queryResultRowsView(null), { returned: null, affected: null });
});

test("row-counts, query-result and batch-filter strings exist in ES and EN", () => {
  const required = [
    "rowCounts.toggle",
    "rowCounts.pending",
    "rowCounts.scriptDownload",
    "rowCounts.costWarning",
    "rowCounts.pendingInstructions",
    "rowCounts.disableNote",
    "rowCounts.saveFailed",
    "event.queryResult.title",
    "event.queryResult.rowsReturned",
    "event.queryResult.rowsAffected",
    "event.queryResult.duration",
    "event.queryResult.tables",
    "event.queryResult.unlinked",
    "events.rowsChip",
    "events.queryChipTitle",
    "filters.includeBatches",
    "filters.includeBatchesNote",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of required) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["rowCounts.toggle"], "Registrar filas y duración");
  assert.equal(dictionaries.es["rowCounts.pending"], "falta ejecutar el script");
  assert.equal(dictionaries.es["rowCounts.scriptDownload"], "Descargar script para el DBA");
  assert.equal(dictionaries.es["event.queryResult.title"], "Resultado de la consulta");
  assert.equal(dictionaries.es["event.queryResult.tables"], "Tablas tocadas");
  assert.equal(dictionaries.es["event.queryResult.unlinked"], "No se pudo determinar a qué lote corresponde");
  assert.equal(dictionaries.es["events.rowsChip"], "{rows} filas");
  assert.equal(dictionaries.es["filters.includeBatches"], "incluir lotes (BATCH_COMPLETED)");
});
