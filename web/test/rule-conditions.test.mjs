import test from "node:test";
import assert from "node:assert/strict";

const { ruleConditions, conditionDescriptors } = await import(new URL("../src/lib/ruleConditions.js", import.meta.url));
const { formStateFromRule, ruleUpdateBodyFromForm } = await import(new URL("../src/lib/alarmRuleForm.js", import.meta.url));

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
};

test("a rule's conditions are kept for preview and omitted from the update so the server keeps them", () => {
  const state = formStateFromRule(rule);
  assert.deepEqual(state.conditions, {
    after_failures: rule.after_failures,
    outside_schedule: rule.outside_schedule,
    first_seen: rule.first_seen,
    rows_over: 10000,
  });
  const body = ruleUpdateBodyFromForm(state);
  for (const name of Object.keys(state.conditions)) assert.equal(name in body, false, name);
  assert.deepEqual(ruleConditions({ filter: {} }), {});
});

test("conditions are described for the list, the editor and the incident", () => {
  assert.deepEqual(conditionDescriptors(rule), [
    { id: "condition.afterFailures", vars: { count: 5, minutes: 5 } },
    { id: "condition.outsideSchedule", days: ["mon"], vars: { from: "08:00", to: "18:00" } },
    { id: "condition.firstSeen", vars: { days: 7 } },
    { id: "condition.rowsOver", vars: { rows: 10000 } },
  ]);
  assert.deepEqual(conditionDescriptors(null), []);
});
