import test from "node:test";
import assert from "node:assert/strict";

globalThis.$state = (value) => value;
const lib = new URL("../src/lib/", import.meta.url);
const suggests = await import(new URL("exclusionRule.js", lib));
const { eventConditions, readBack, limitText, warningText, needsConfirm, canSave, createPreview } = suggests;
const { setLocale } = await import(new URL("i18n.svelte.js", lib));

const event = {
  principal: "svc_*", database_name: "ventas", client_host: "10.0.0.5", application_name: null,
  action: "SELECT", object_name: "", raw: JSON.stringify({ host_name: "PC-01" }),
};

test("an event offers only the values it has, escaped to match literally", () => {
  assert.deepEqual(eventConditions(event).map((c) => [c.field, c.pattern, c.preselected]), [
    ["principal", "svc_[*]", true],
    ["database", "ventas", true],
    ["host_name", "PC-01", false],
    ["client_host", "10.0.0.5", false],
    ["action", "SELECT", false],
  ]);
  assert.deepEqual(eventConditions({ principal: "sa", raw: "not json" }).map((c) => c.field), ["principal"]);
  assert.deepEqual(eventConditions({ raw: { host_name: "[x]" } }).map((c) => c.pattern), ["[[]x]"]);
});

test("a rule reads back in plain words", () => {
  const rule = [{ field: "principal", pattern: "svc_[*]" }, { field: "database", pattern: "Y" }, { field: "host_name", pattern: "PC-*" }];
  setLocale("es");
  assert.equal(readBack(rule), "Usuario es svc_* y Base es Y y Máquina coincide con PC-*");
  setLocale("en");
  assert.equal(readBack(rule), "User is svc_* and Database is Y and Machine matches PC-*");
});

test("the limit error says used and available; other errors pass through", () => {
  setLocale("es");
  const server = "invalid exclusion: too many exclusion conditions for one SQL Server query: 1990 of 2000 are already used by the enabled rules, 10 available, this rule needs 20";
  const text = limitText(server);
  for (const part of ["1990 de 2000", "quedan 10", "necesita 20"]) assert.ok(text.includes(part), text);
  assert.equal(limitText("invalid exclusion: other"), "invalid exclusion: other");
});

test("warnings are put in plain words and ask for confirmation", () => {
  setLocale("es");
  assert.match(warningText({ code: "failed_logins", count: 4 }), /4 inicios de sesión fallidos/);
  assert.match(warningText({ code: "permission_changes", count: 2 }), /2 cambios de permisos/);
  assert.match(warningText({ code: "audit_changes", count: 1 }), /auditoría/);
  const admin = { code: "admin_account", count: 7, accounts: ["sa", "dba"] };
  assert.equal(warningText(admin), "Ocultaría todo lo que hace la cuenta administradora sa, dba (7 eventos de esa cuenta).");
  setLocale("en");
  assert.equal(warningText(admin), "It would hide everything the administrator account sa, dba does (7 events of that account).");
  setLocale("es");
  assert.match(warningText({ code: "matches_any_value", count: 9, fields: ["database"] }), /Base/);
  assert.equal(needsConfirm({ status: "ok", result: { warnings: [], alarm_rules: [] } }), false);
  assert.equal(needsConfirm({ status: "ok", result: { warnings: [{ code: "audit_changes" }] } }), true);
  assert.equal(needsConfirm({ status: "ok", result: { alarm_rules: [{ id: "a" }] } }), true);
  assert.equal(canSave({ status: "idle" }), false);
  assert.equal(canSave({ status: "loading" }, true), false);
  assert.equal(canSave({ status: "error" }), false);
  assert.equal(canSave({ status: "error" }, true), true);
  assert.equal(canSave({ status: "ok" }), true);
});

test("the overview path and suggestion helpers cover all seven fields", () => {
  assert.equal(suggests.SUGGESTION_FIELDS.length, 7);
  assert.deepEqual(suggests.SUGGESTION_FIELDS.slice().sort(), [
    "action", "application", "client_host", "database", "host_name", "object", "principal",
  ]);
  const path = new URL(suggests.overviewPath({ instance: "i1", range: "7d" }), "http://x");
  assert.equal(path.pathname, "/api/exclusions/overview");
  assert.equal(path.searchParams.get("instance_id"), "i1");
  assert.equal(path.searchParams.get("range"), "7d");
  const defaults = new URL(suggests.overviewPath({}), "http://x");
  assert.equal(defaults.searchParams.get("range"), "24h");
  assert.equal(defaults.searchParams.has("instance_id"), false);

  const suggestions = {
    total: 100,
    fields: {
      principal: [{ value: "rare", count: 2 }, { value: "User_Dev_02", count: 80 }],
      action: [{ value: "SELECT", count: 5 }],
      database: [{ value: "ventas", count: 12 }],
    },
  };
  assert.equal(suggests.suggestionFieldCount(suggestions, "principal"), 2);
  assert.equal(suggests.suggestionFieldCount(suggestions, "application"), 0);
  assert.equal(suggests.totalSuggestions(suggestions), 4);
  assert.deepEqual(suggests.filteredFieldValues(suggestions, "principal", "").map((x) => x.value), [
    "User_Dev_02",
    "rare",
  ]);
  assert.deepEqual(suggests.filteredFieldValues(suggestions, "principal", "RARE").map((x) => x.value), ["rare"]);
  assert.deepEqual(suggests.filteredFieldValues(suggestions, "application", ""), []);
});

test("a preview answer that arrives late is ignored", async () => {
  const answers = [];
  const seen = [];
  const preview = createPreview((body) => new Promise((ok, fail) => answers.push({ body, ok, fail })), (s) => seen.push(s), 0);
  const tick = () => new Promise((r) => setTimeout(r, 5));
  preview.update({ n: 1 });
  await tick();
  preview.update({ n: 2 });
  await tick();
  answers[1].ok({ matched: 2 });
  answers[0].ok({ matched: 1 });
  await tick();
  assert.deepEqual(seen.at(-1), { status: "ok", result: { matched: 2 } });
  preview.update({ n: 3 });
  await tick();
  preview.update(null);
  answers[2].fail(new Error("late"));
  await tick();
  assert.deepEqual(seen.at(-1), { status: "idle" });
});

test("a superseded preview request is aborted", async () => {
  const signals = [];
  const preview = createPreview((body, signal) => new Promise(() => signals.push(signal)), () => {}, 0);
  const tick = () => new Promise((r) => setTimeout(r, 5));
  preview.update({ n: 1 });
  await tick();
  preview.update({ n: 2 });
  await tick();
  preview.stop();
  assert.deepEqual(signals.map((s) => s.aborted), [true, true]);
});
