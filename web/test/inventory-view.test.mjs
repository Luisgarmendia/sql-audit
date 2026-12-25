import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

globalThis.$state = (value) => value;

const {
  followedCountsByDatabase,
  followedCountsByInstance,
  followProcedureBody,
  followTableBody,
  groupDatabaseRows,
  hourlyExecutionBuckets,
  missingAuditCategories,
  procedureMetrics,
} = await import(new URL("../src/lib/inventoryView.js", import.meta.url));
const { dictionaries } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));

const inv = (instance_id, database_name, status = "read", extra = {}) => ({
  key: instance_id + "\u0000" + database_name,
  instance_id,
  database_name,
  status,
  ...extra,
});

test("groupDatabaseRows groups rows by instance and preserves the filtered row set", () => {
  const rows = [inv("i1", "ventas"), inv("i2", "vieja", "unknown"), inv("i1", "cerrada", "no_permission")];
  const groups = groupDatabaseRows(rows, [{ id: "i1", name: "SQL 01" }]);
  assert.deepEqual(groups.map((group) => [group.instance_id, group.name, group.rows.map((r) => r.database_name), group.read]), [
    ["i1", "SQL 01", ["ventas", "cerrada"], 1],
    ["i2", "i2", ["vieja"], 0],
  ]);
  assert.deepEqual(groupDatabaseRows([]), []);
  assert.deepEqual(groupDatabaseRows(rows, null).map((group) => [group.instance_id, group.name]), [["i1", "i1"], ["i2", "i2"]]);
});

test("followed object counts are kept per database and per instance", () => {
  const followed = [
    { instance_id: "i1", database_name: "ventas", object_type: "table" },
    { instance_id: "i1", database_name: "ventas", object_type: "procedure" },
    { instance_id: "i1", database_name: "cerrada", object_type: "procedure" },
    { instance_id: "i2", database_name: "vieja", object_type: "table" },
  ];
  const byDb = followedCountsByDatabase(followed);
  const byInstance = followedCountsByInstance(followed);
  assert.equal(byDb.get("i1\u0000ventas"), 2);
  assert.equal(byDb.get("i1\u0000cerrada"), 1);
  assert.equal(byDb.get("i1\u0000missing"), undefined);
  assert.equal(byInstance.get("i1"), 3);
  assert.equal(byInstance.get("i2"), 1);
  assert.equal(followedCountsByDatabase(null).size, 0);
});

test("missingAuditCategories names missing dml and ddl only when categories are known", () => {
  assert.deepEqual(missingAuditCategories({ categories: ["login", "ddl"] }), ["dml"]);
  assert.deepEqual(missingAuditCategories({ categories: ["login"] }), ["dml", "ddl"]);
  assert.deepEqual(missingAuditCategories({ categories: ["dml", "ddl"] }), []);
  assert.deepEqual(missingAuditCategories({}), []);
  assert.deepEqual(missingAuditCategories(null), []);
});

test("follow payloads send object_type and never send actions", () => {
  const db = { instance_id: "i1", database_name: "ventas" };
  assert.deepEqual(followTableBody(db, { schema_name: "dbo", table_name: "Clientes" }, " Mesa "), {
    instance_id: "i1",
    database_name: "ventas",
    schema_name: "dbo",
    table_name: "Clientes",
    object_type: "table",
    label: "Mesa",
  });
  assert.deepEqual(followTableBody(db, { schema_name: "dbo", table_name: "Clientes" }, ""), {
    instance_id: "i1",
    database_name: "ventas",
    schema_name: "dbo",
    table_name: "Clientes",
    object_type: "table",
  });
  assert.deepEqual(followProcedureBody(db, "dbo", " sp_CierraMes "), {
    instance_id: "i1",
    database_name: "ventas",
    schema_name: "dbo",
    table_name: "sp_CierraMes",
    object_type: "procedure",
  });
  assert.deepEqual(followProcedureBody(db, " ", "sp_Otro"), {
    instance_id: "i1",
    database_name: "ventas",
    schema_name: "dbo",
    table_name: "sp_Otro",
    object_type: "procedure",
  });
  for (const body of [
    followTableBody(db, { schema_name: "dbo", table_name: "Clientes" }, "Mesa"),
    followProcedureBody(db, "dbo", "sp_CierraMes"),
  ]) {
    assert.equal(Object.hasOwn(body, "actions"), false);
  }
});

test("procedure metrics count EXECUTE and hourly buckets place executions from oldest to newest", () => {
  const summary = {
    events: 5,
    last_event_at: "2026-05-01T10:02:00Z",
    by_action: [{ action: "SELECT", count: 1 }, { action: "EXECUTE", count: 4 }],
    by_principal: [{ principal: "usuario1", count: 3 }, { principal: "usuario2", count: 1 }],
  };
  assert.deepEqual(procedureMetrics(summary), {
    executions: 4,
    lastExecutionAt: "2026-05-01T10:02:00Z",
    accounts: 2,
  });
  assert.deepEqual(procedureMetrics(null), { executions: 0, lastExecutionAt: null, accounts: 0 });

  const now = Date.parse("2026-05-01T10:00:00Z");
  const buckets = hourlyExecutionBuckets(
    [
      { occurred_at: "2026-05-01T09:59:00Z" },
      { occurred_at: "2026-05-01T09:50:00Z" },
      { occurred_at: "2026-05-01T08:50:00Z" },
      { occurred_at: "2026-04-30T09:59:00Z" },
      { occurred_at: "not a date" },
    ],
    now
  );
  assert.equal(buckets.length, 24);
  assert.equal(buckets[23], 2);
  assert.equal(buckets[22], 1);
  assert.equal(buckets.reduce((sum, count) => sum + count, 0), 3);
  assert.equal(hourlyExecutionBuckets(null, now).reduce((sum, count) => sum + count, 0), 0);
});

test("new inventory strings exist in ES and EN and obsolete script keys are gone", () => {
  const required = [
    "databases.groupInfo",
    "databases.groupAria",
    "databases.detailTitle",
    "databases.detailMeta",
    "databases.auditedCategories",
    "databases.generalAuditNote",
    "databases.missingCategories",
    "databases.followedObjects",
    "tables.boxTitle",
    "tables.generalAuditBoxNote",
    "procedures.boxTitle",
    "procedures.empty",
    "procedures.executions24h",
    "procedures.lastExecution",
    "procedures.accounts",
    "procedures.hourlyCaption",
    "procedures.last24h",
    "procedures.now",
    "procedures.noExecutions24h",
    "procedures.latestExecutions",
    "procedures.thTime",
    "procedures.thAccount",
    "procedures.thApplication",
    "procedures.thResult",
    "procedures.success",
    "procedures.failed",
    "procedures.viewAllEvents",
    "procedures.followTitle",
    "procedures.formAria",
    "procedures.schemaLabel",
    "procedures.nameLabel",
    "procedures.namePlaceholder",
    "procedures.nameRequired",
    "procedures.follow",
    "procedures.saving",
    "procedures.followFailed",
    "procedures.unfollowFailed",
    "procedures.formNote",
    "procedures.loading",
    "procedures.loadFailed",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of required) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
    for (const gone of [
      "tables.actionsLabel",
      "tables.actionsRequired",
      "tables.scriptButton",
      "tables.scriptTitle",
      "tables.scriptBusy",
      "tables.scriptSaved",
      "tables.scriptNoFollowed",
      "tables.scriptFailed",
      "panel.pendingHint",
    ]) {
      assert.equal(Object.hasOwn(dictionaries[locale], gone), false, locale + " still has " + gone);
    }
  }
});

test("the web UI no longer calls the followed script endpoint or defines action checkboxes", () => {
  const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
  const constants = read("../src/lib/constants.js");
  const view = read("../src/lib/DatabasesView.svelte");
  const panel = read("../src/lib/TablePanel.svelte");
  const i18n = read("../src/lib/i18n.svelte.js");
  assert.ok(!constants.includes("FOLLOWED_ACTIONS"), "FOLLOWED_ACTIONS still exported");
  assert.ok(!view.includes("FOLLOWED_ACTIONS"), "DatabasesView still references FOLLOWED_ACTIONS");
  assert.ok(!view.includes("/api/followed-tables/script"), "DatabasesView still calls the script endpoint");
  assert.ok(!view.includes("apiDownload"), "DatabasesView still imports a download helper");
  assert.ok(!view.includes('type="checkbox"'), "DatabasesView still renders checkbox controls");
  assert.ok(!panel.includes("pendingHint"), "TablePanel still renders the script hint");
  assert.ok(!i18n.includes("tables.script"), "script i18n keys remain");
  assert.ok(!i18n.includes("panel.pendingHint"), "pending hint i18n key remains");
});
