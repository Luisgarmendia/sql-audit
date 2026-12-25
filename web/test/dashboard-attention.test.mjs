import test from "node:test";
import assert from "node:assert/strict";

// i18n holds reactive state.
globalThis.$state = (value) => value;

const {
  ATTENTION_CODES,
  attentionModel,
  attentionLabelKey,
  attentionDestination,
  invalidIntegrityInstances,
  attentionAllClear,
} = await import(new URL("../src/lib/attention.js", import.meta.url));
const { attentionEn, attentionEs } = await import(
  new URL("../src/lib/i18n.attention.js", import.meta.url)
);
const { dictionaries, setLocale, t } = await import(
  new URL("../src/lib/i18n.svelte.js", import.meta.url)
);

test("missing attention stays absent for an older control plane", () => {
  assert.equal(attentionModel(undefined), null);
  assert.equal(attentionModel(null), null);
  assert.equal(attentionModel([]), null);
  assert.equal(attentionModel("nope"), null);
});

test("attention is normalized with unknown severities and extra kinds kept safe", () => {
  const model = attentionModel({
    items: [
      {
        kind: "agent",
        code: "agent_offline",
        severity: "critical",
        instance_id: "i1",
        instance_name: "SQL 01",
        count: 2,
        last_at: "2026-05-01T11:55:00Z",
      },
      { kind: "future", code: "future_code", severity: "weird", instance_id: null, count: "x", last_at: 5 },
      null,
      7,
    ],
    integrity: {
      last_seal_at: "2026-05-01T11:15:00Z",
      missing_hours: 7,
      instances: [
        { instance_id: "i1", name: "SQL 01", valid: true, missing_hours: 0 },
        { instance_id: "i2", name: "SQL 02", valid: false, missing_hours: 7 },
        { instance_id: "i3", name: "SQL 03", valid: null, missing_hours: 2 },
        null,
      ],
    },
    deliveries: { failed: 4, last_failed_at: "2026-05-01T10:30:00Z" },
    baseline: { changes: 5, last_change_at: "2026-05-01T09:00:00Z" },
    maintenance_active: [
      null,
      {
        id: "m1",
        instance_id: null,
        instance_name: null,
        starts_at: "2026-05-01T11:00:00Z",
        ends_at: "2026-05-01T12:30:00Z",
        note: "global",
      },
    ],
  });
  assert.equal(model.items.length, 2);
  assert.deepEqual(model.items[0], {
    kind: "agent",
    code: "agent_offline",
    severity: "critical",
    instance_id: "i1",
    instance_name: "SQL 01",
    count: 2,
    last_at: "2026-05-01T11:55:00Z",
  });
  assert.deepEqual(model.items[1], {
    kind: "future",
    code: "future_code",
    severity: "info",
    instance_id: null,
    instance_name: null,
    count: 0,
    last_at: null,
  });
  assert.equal(model.integrity.last_seal_at, "2026-05-01T11:15:00Z");
  assert.equal(model.integrity.missing_hours, 7);
  assert.equal(model.integrity.instances.length, 3);
  assert.equal(model.integrity.instances[2].valid, null);
  assert.equal(model.deliveries.failed, 4);
  assert.equal(model.deliveries.last_failed_at, "2026-05-01T10:30:00Z");
  assert.equal(model.baseline.changes, 5);
  assert.equal(model.baseline.last_change_at, "2026-05-01T09:00:00Z");
  assert.equal(model.maintenance.length, 1);
  assert.equal(model.maintenance[0].id, "m1");
  assert.equal(model.maintenance[0].instance_id, null);
  assert.deepEqual(
    invalidIntegrityInstances(model.integrity).map((row) => row.name),
    ["SQL 02"]
  );
  assert.equal(attentionAllClear(model), false);
  assert.equal(
    attentionAllClear(attentionModel({ items: [], maintenance_active: [] })),
    true
  );
  assert.equal(
    attentionAllClear(
      attentionModel({ items: [], maintenance_active: [{ id: "m1", starts_at: "a", ends_at: "b" }] })
    ),
    false
  );
});

test("attention codes map to localized labels and only existing destinations", () => {
  for (const code of ATTENTION_CODES) {
    assert.equal(attentionLabelKey(code), "attention.code." + code);
    assert.ok(attentionEs["attention.code." + code], "es label " + code);
    assert.ok(attentionEn["attention.code." + code], "en label " + code);
  }
  assert.equal(attentionLabelKey("future_code"), "attention.code.unknown");
  assert.ok(attentionEs["attention.code.unknown"]);
  assert.ok(attentionEn["attention.code.unknown"]);

  assert.equal(attentionDestination({ kind: "agent" }), "agents");
  assert.equal(attentionDestination({ kind: "integrity" }), "integrity");
  assert.equal(attentionDestination({ kind: "delivery" }), "deliveries");
  assert.equal(attentionDestination({ kind: "maintenance" }), "maintenance");
  assert.equal(attentionDestination({ kind: "baseline" }), null);
  assert.equal(attentionDestination({ kind: "future" }), null);
  assert.equal(attentionDestination(null), null);
});

test("attention i18n keys exist in both es and en and interpolate", () => {
  const enKeys = Object.keys(attentionEn).sort();
  const esKeys = Object.keys(attentionEs).sort();
  assert.deepEqual(esKeys, enKeys);
  for (const key of enKeys) {
    assert.equal(typeof attentionEn[key], "string", "en missing " + key);
    assert.ok(attentionEn[key].length > 0, "en empty " + key);
    assert.equal(typeof attentionEs[key], "string", "es missing " + key);
    assert.ok(attentionEs[key].length > 0, "es empty " + key);
    assert.equal(typeof dictionaries.en[key], "string", "en dictionary missing " + key);
    assert.equal(typeof dictionaries.es[key], "string", "es dictionary missing " + key);
  }
  setLocale("es");
  assert.equal(t("attention.title"), "Requiere atención");
  assert.equal(t("attention.allClear"), "Todo en orden — nada requiere atención");
  assert.equal(t("attention.countAria", { count: 3 }), "cantidad: 3");
  setLocale("en");
  assert.equal(t("attention.title"), "Attention required");
  assert.equal(t("attention.allClear"), "All clear — nothing requires attention");
  assert.equal(t("attention.countAria", { count: 3 }), "count: 3");
  assert.equal(t("attention.code.unknown", { code: "future_code" }), "Attention alert (future_code)");
});
