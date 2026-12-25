import test from "node:test";
import assert from "node:assert/strict";

const {
  conditionBodyFromForm,
  conditionDescriptors,
  conditionFormFromRule,
  conditionPreviewFromForm,
  ruleConditions,
  validateConditionForm,
} = await import(new URL("../src/lib/ruleConditions.js", import.meta.url));
const { formStateFromRule, ruleBodyFromForm, ruleUpdateBodyFromForm } = await import(
  new URL("../src/lib/alarmRuleForm.js", import.meta.url)
);

const rule = {
  name: "r",
  filter: {},
  group_by: ["principal"],
  threshold: 1,
  window_seconds: 3600,
  after_failures: { count: 5, window_seconds: 300 },
  outside_schedule: { days: ["mon"], from: "08:00", to: "18:00" },
  first_seen: { learning_days: 7 },
  rows_over: 10000,
  classified: true,
};

test("a rule's conditions load into the editor, preview and update body", () => {
  const state = formStateFromRule(rule);
  assert.deepEqual(state.conditions.afterFailures, { present: true, count: "5", minutes: "5" });
  assert.deepEqual(state.conditions.outsideSchedule, {
    present: true,
    days: ["mon"],
    from: "08:00",
    to: "18:00",
  });
  assert.deepEqual(state.conditions.firstSeen, { present: true, learningDays: "7" });
  assert.deepEqual(state.conditions.rowsOver, { present: true, value: "10000" });
  assert.deepEqual(state.conditions.classified, { present: true, initial: true, checked: true });

  assert.deepEqual(ruleConditions(rule), {
    after_failures: rule.after_failures,
    outside_schedule: rule.outside_schedule,
    first_seen: rule.first_seen,
    rows_over: 10000,
    classified: true,
  });
  const preview = conditionPreviewFromForm(state.conditions);
  assert.deepEqual(preview, {
    after_failures: rule.after_failures,
    outside_schedule: rule.outside_schedule,
    first_seen: rule.first_seen,
    rows_over: 10000,
    classified: true,
  });
  const body = ruleUpdateBodyFromForm(state);
  for (const [name, value] of Object.entries(preview)) assert.deepEqual(body[name], value, name);
  assert.deepEqual(ruleConditions({ filter: {} }), {});
});

test("a cleared condition sends null to remove it, and absent conditions stay omitted", () => {
  const absent = formStateFromRule({ filter: {}, token: 1 });
  const absentBody = ruleUpdateBodyFromForm(absent);
  for (const name of ["after_failures", "outside_schedule", "first_seen", "rows_over", "classified"]) {
    assert.equal(name in absentBody, false, name);
  }
  assert.deepEqual(conditionPreviewFromForm(absent.conditions), {});
  assert.deepEqual(ruleBodyFromForm(absent), {
    name: "",
    filter: {},
    group_by: [],
    threshold: 5,
    window_seconds: 600,
    silence_minutes: 0,
    channel_ids: [],
  });

  const state = formStateFromRule(rule);
  state.conditions.afterFailures = { present: true, count: "", minutes: "" };
  state.conditions.outsideSchedule = { present: true, days: [], from: "", to: "" };
  state.conditions.firstSeen = { present: true, learningDays: "" };
  state.conditions.rowsOver = { present: true, value: "" };
  state.conditions.classified.checked = false;
  const cleared = ruleUpdateBodyFromForm(state);
  for (const name of ["after_failures", "outside_schedule", "first_seen", "rows_over", "classified"]) {
    assert.equal(cleared[name], null, name);
  }
  assert.deepEqual(conditionPreviewFromForm(state.conditions), {});
  assert.deepEqual(conditionBodyFromForm(state.conditions), {
    after_failures: null,
    outside_schedule: null,
    first_seen: null,
    rows_over: null,
    classified: null,
  });
});

test("chosen conditions are sent on create and an explicit false stays false", () => {
  const state = formStateFromRule({ filter: {}, classified: false });
  assert.deepEqual(state.conditions.classified, { present: true, initial: false, checked: false });
  assert.equal(ruleUpdateBodyFromForm(state).classified, false);
  assert.equal(conditionPreviewFromForm(state.conditions).classified, false);

  const fresh = formStateFromRule({ filter: {} });
  fresh.conditions.afterFailures = { present: false, count: "3", minutes: "5" };
  fresh.conditions.outsideSchedule = { present: false, days: ["fri"], from: "22:00", to: "06:00" };
  fresh.conditions.firstSeen = { present: false, learningDays: "14" };
  fresh.conditions.rowsOver = { present: false, value: "250" };
  fresh.conditions.classified = { present: false, initial: false, checked: true };
  const created = ruleBodyFromForm(fresh);
  assert.deepEqual(created.after_failures, { count: 3, window_seconds: 300 });
  assert.deepEqual(created.outside_schedule, { days: ["fri"], from: "22:00", to: "06:00" });
  assert.deepEqual(created.first_seen, { learning_days: 14 });
  assert.equal(created.rows_over, 250);
  assert.equal(created.classified, true);
});

test("condition descriptors include classified only when it is true", () => {
  assert.deepEqual(conditionDescriptors(rule), [
    { id: "condition.afterFailures", vars: { count: 5, minutes: 5 } },
    { id: "condition.outsideSchedule", days: ["mon"], vars: { from: "08:00", to: "18:00" } },
    { id: "condition.firstSeen", vars: { days: 7 } },
    { id: "condition.rowsOver", vars: { rows: 10000 } },
    { id: "condition.classified", vars: {} },
  ]);
  assert.deepEqual(conditionDescriptors({ filter: {}, classified: false }), []);
  assert.deepEqual(conditionDescriptors(null), []);
});

test("condition validation mirrors the server limits", () => {
  assert.deepEqual(validateConditionForm(conditionFormFromRule(rule)), {});
  assert.deepEqual(validateConditionForm(conditionFormFromRule({ filter: {} })), {});
  const edge = conditionFormFromRule(rule);
  edge.afterFailures = { present: true, count: "1", minutes: "1440" };
  edge.outsideSchedule = { present: true, days: ["sun"], from: "22:00", to: "24:00" };
  edge.firstSeen.learningDays = "365";
  edge.rowsOver.value = "1000000000";
  assert.deepEqual(validateConditionForm(edge), {});

  const bad = conditionFormFromRule(rule);
  bad.afterFailures = { present: true, count: "0", minutes: "1441" };
  bad.outsideSchedule = { present: true, days: [], from: "24:00", to: "24:00" };
  bad.firstSeen.learningDays = "366";
  bad.rowsOver.value = "1.5";
  assert.deepEqual(Object.keys(validateConditionForm(bad)).sort(), [
    "after_failures",
    "first_seen",
    "outside_schedule",
    "rows_over",
  ]);

  const sameTimes = conditionFormFromRule({ filter: {}, outside_schedule: { days: ["mon"], from: "08:00", to: "08:00" } });
  assert.deepEqual(Object.keys(validateConditionForm(sameTimes)), ["outside_schedule"]);
  const partial = conditionFormFromRule(rule);
  partial.afterFailures = { present: true, count: "", minutes: "" };
  assert.deepEqual(validateConditionForm(partial), {});
});
