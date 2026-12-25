import test from "node:test";
import assert from "node:assert/strict";

const m = await import(new URL("../src/lib/alarmTemplates.js", import.meta.url));

const base = {
  key: "brute",
  name: { es: "Fuerza bruta", en: "Brute force" },
  explanation: { es: "x", en: "y" },
  severity: "high",
  threshold: 5,
  window_seconds: 600,
  inputs: [
    { name: "threshold" },
    { name: "window_seconds" },
    { name: "silence_minutes" },
    { name: "channel_ids" },
    { name: "exclude_principals" },
  ],
};
const withInputs = (extra, names) => ({ ...base, ...extra, inputs: [...base.inputs, ...names.map((name) => ({ name }))] });
const ids = (groups) => groups.flatMap((group) => group.items).map((item) => item["key"]);

test("templates are grouped by topic, most severe first, and filtered by state", () => {
  const list = [
    { "key": "linked", severity: "medium" },
    { "key": "spray", severity: "high", active: true },
    { "key": "bfok", severity: "critical" },
    { "key": "brute", severity: "high" },
    { "key": "future", severity: "medium" },
  ];
  const groups = m.groupTemplates(list);
  assert.deepEqual(groups.map((group) => group.id), ["access", "server", "other"]);
  assert.deepEqual(ids(groups), ["bfok", "spray", "brute", "linked", "future"]);
  assert.deepEqual(ids(m.groupTemplates(list, "active")), ["spray"]);
  assert.equal(ids(m.groupTemplates(list, "inactive")).length, 4);
});

test("an input this console does not know blocks only that template's form", () => {
  assert.deepEqual(m.unknownInputs(base), []);
  assert.deepEqual(m.unknownInputs(withInputs({}, ["brand_new", "rows_over", "first_seen"])), ["brand_new"]);
  assert.deepEqual(m.unknownInputs({}), []);
});

test("an untouched form sends the template values and nothing it does not take", () => {
  const form = m.formFromTemplate(base);
  assert.deepEqual(m.validateTemplateForm(form, base), {});
  assert.deepEqual(m.templateBody(form, base), {
    threshold: 5,
    window_seconds: 600,
    silence_minutes: 0,
    channel_ids: [],
  });
});

test("accounts, exclusions, conditions and row limits are sent when listed", () => {
  const template = withInputs(
    {
      after_failures: { count: 5, window_seconds: 300 },
      outside_schedule: { days: ["mon", "fri"], from: "08:00", to: "24:00" },
      first_seen: { learning_days: 7 },
      rows_over: 10000,
    },
    ["accounts", "after_failures", "outside_schedule", "first_seen", "rows_over"]
  );
  const form = m.formFromTemplate(template);
  form.accounts = " app_web , app_batch\nDOM\\svc ";
  form.exclude = "monitor, monitor,";
  form.channelIds = ["c1", "c1"];
  assert.deepEqual(m.templateBody(form, template), {
    threshold: 5,
    window_seconds: 600,
    silence_minutes: 0,
    channel_ids: ["c1"],
    accounts: ["app_web", "app_batch", "DOM\\svc"],
    exclude_principals: ["monitor"],
    after_failures: { count: 5, window_seconds: 300 },
    outside_schedule: { days: ["mon", "fri"], from: "08:00", to: "24:00" },
    first_seen: { learning_days: 7 },
    rows_over: 10000,
  });
});

test("missing defaults are left to the server", () => {
  const template = withInputs({}, ["first_seen", "rows_over", "after_failures", "outside_schedule"]);
  const form = m.formFromTemplate(template);
  assert.deepEqual(m.validateTemplateForm(form, template), {});
  const body = m.templateBody(form, template);
  for (const name of ["first_seen", "rows_over", "after_failures", "outside_schedule"]) {
    assert.equal(name in body, false, name);
  }
});

test("form validation names each wrong field", () => {
  const template = withInputs(
    { after_failures: { count: 5, window_seconds: 300 }, outside_schedule: { days: ["mon"], from: "08:00", to: "18:00" } },
    ["accounts", "after_failures", "outside_schedule", "first_seen", "rows_over"]
  );
  const form = m.formFromTemplate(template);
  Object.assign(form, { threshold: "0", windowMin: "x", silence: -1, failCount: "0", failWindowMin: "1441", days: [], learningDays: "366", rowsOver: "1.5" });
  assert.deepEqual(Object.keys(m.validateTemplateForm(form, template)).sort(), [
    "accounts", "after_failures", "first_seen", "outside_schedule", "rows_over", "silence_minutes", "threshold", "window_seconds",
  ]);
  Object.assign(form, m.formFromTemplate(template), { accounts: Array.from({ length: 21 }, (_, i) => "a" + i).join(",") });
  assert.deepEqual(Object.keys(m.validateTemplateForm(form, template)), ["accounts"]);
  Object.assign(form, { accounts: "a", from: "24:00" });
  assert.deepEqual(Object.keys(m.validateTemplateForm(form, template)), ["outside_schedule"]);
});

test("limits sent with an input replace the console's own", () => {
  const template = { ...base, rows_over: 10, inputs: [{ name: "rows_over", min: 100, max: 200 }] };
  const form = m.formFromTemplate(template);
  assert.deepEqual(Object.keys(m.validateTemplateForm(form, template)), ["rows_over"]);
  form.rowsOver = "150";
  assert.deepEqual(m.validateTemplateForm(form, template), {});
});

test("server errors point at the field they name", () => {
  assert.equal(m.serverErrorField("invalid alarm rule: accounts is required for template restore"), "accounts");
  assert.equal(m.serverErrorField("invalid alarm rule: after_failures window_seconds must be 1 to 86400"), "after_failures");
  assert.equal(m.serverErrorField("invalid alarm rule: outside_schedule days must not be empty"), "outside_schedule");
  assert.equal(m.serverErrorField("channel_ids must reference existing notification channels"), "channel_ids");
  assert.equal(m.serverErrorField("boom"), "");
});

test("raising the threshold is suggested only when it would fire a lot", () => {
  assert.equal(m.firesALot({ matched: 49, breaching_groups: 2 }, 5), false);
  assert.equal(m.firesALot({ matched: 50, breaching_groups: 0 }, 5), true);
  assert.equal(m.firesALot({ matched: 3, breaching_groups: 3 }, 1), true);
  assert.equal(m.firesALot(null, 5), false);
});

test("coverage gaps list missing categories and missing data per instance", () => {
  const template = {
    coverage_gaps: [
      { instance_id: "a", missing_categories: ["ddl", "dml"] },
      { instance_id: "b", missing_categories: [], missing_data: ["row_counts", "other"] },
      { instance_id: "c", missing_categories: [], missing_data: ["baseline"], message: "sin línea base" },
    ],
  };
  assert.deepEqual(m.coverageLines(template, [{ id: "a", name: "Prod" }, { id: "c", name: "Backup" }]), [
    { instance: "Prod", categories: ["ddl", "dml"], data: [], message: "" },
    { instance: "b", categories: [], data: ["row_counts", "other"], message: "" },
    { instance: "Backup", categories: [], data: ["baseline"], message: "sin línea base" },
  ]);
  assert.deepEqual(m.coverageLines({}, []), []);
});

test("the baseline and high-risk templates group with the existing sections", () => {
  const list = ["trustworthy", "clr", "baseline", "ownership", "serverrole"].map((key) => ({ key, severity: "high" }));
  const groups = m.groupTemplates(list);
  assert.deepEqual(groups.map((group) => group.id), ["permissions", "server"]);
  assert.deepEqual(ids(groups), ["ownership", "serverrole", "trustworthy", "clr", "baseline"]);
});

test("the classified template groups with data and needs no inputs", () => {
  const classified = {
    key: "classified",
    name: { es: "Acceso a datos clasificados", en: "Access to classified data" },
    explanation: { es: "x", en: "y" },
    severity: "high",
    threshold: 1,
    window_seconds: 3600,
    categories: ["dml"],
    classified: true,
    inputs: [],
  };
  const groups = m.groupTemplates([{ key: "drop", severity: "critical" }, classified]);
  assert.deepEqual(groups.map((group) => group.id), ["data"]);
  assert.deepEqual(ids(groups), ["drop", "classified"]);
  assert.deepEqual(m.unknownInputs(classified), []);
  const form = m.formFromTemplate(classified);
  assert.deepEqual(m.validateTemplateForm(form, classified), {});
  assert.deepEqual(m.templateBody(form, classified), {});
});

test("the default 23-template catalog groups the classified template with data", () => {
  const keys = [
    "brute", "spray", "sa", "xp", "sysadmin", "login", "audit", "drop", "ddl", "config",
    "restore", "linked", "denied", "ssms", "bfok", "offhours", "newhost", "trustworthy",
    "clr", "ownership", "serverrole", "baseline", "classified",
  ];
  assert.equal(keys.length, 23);
  const groups = m.groupTemplates(keys.map((key) => ({ key, severity: "medium" })));
  assert.ok(groups.find((group) => group.id === "data").items.some((item) => item.key === "classified"));
  assert.equal(ids(groups).length, 23);
});

test("baseline has no inputs and validates and activates without any field", () => {
  const baseline = {
    key: "baseline", name: { es: "Cambios", en: "Changes" }, explanation: { es: "x", en: "y" },
    severity: "critical", threshold: 1, window_seconds: 3600, categories: [], inputs: [],
  };
  const form = m.formFromTemplate(baseline);
  assert.deepEqual(m.unknownInputs(baseline), []);
  assert.deepEqual(m.validateTemplateForm(form, baseline), {});
  assert.deepEqual(m.templateBody(form, baseline), {});
});
