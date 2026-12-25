import test from "node:test";
import assert from "node:assert/strict";

const { formStateFromRule, ruleBodyFromForm, ruleUpdateBodyFromForm } = await import(
  new URL("../src/lib/alarmRuleForm.js", import.meta.url)
);

function ids() {
  let n = 0;
  return () => "row-" + ++n;
}

const storedRule = {
  id: "rule-1",
  name: "Brute force",
  filter: {
    category: "login",
    statement: [{ contains: "DELETE" }, { not_contains: "WHERE" }],
    database: { in: ["orders", "sales"] },
    legacy_key: { any: "thing" },
    success: false,
  },
  group_by: ["principal", "instance_id"],
  threshold: 7,
  window_seconds: 900,
  silence_minutes: 15,
  notify_channel: "slack",
  notify_target: "https://hooks.slack.com/x",
  enabled: false,
  channels: [
    { id: "ch-1", name: "Ops", type: "email" },
    { id: "ch-2", name: "Slack", type: "slack" },
  ],
  created_at: "2026-12-17T10:00:00Z",
};

test("a stored rule loads into form state with every editable field", () => {
  const state = formStateFromRule(storedRule, ids());
  assert.equal(state.name, "Brute force");
  assert.deepEqual(state.groupBy, ["principal", "instance_id"]);
  assert.equal(state.threshold, "7");
  assert.equal(state.windowMin, "15");
  assert.equal(state.silence, 15);
  assert.equal(state.channel, "slack");
  assert.equal(state.target, "https://hooks.slack.com/x");
  assert.deepEqual(state.channelIds, ["ch-1", "ch-2"]);
  assert.equal(state.enabled, false);
  assert.deepEqual(state.preserved, { legacy_key: { any: "thing" } });
  assert.deepEqual(
    state.rows.map(({ key, op, value }) => ({ key, op, value })),
    [
      { key: "category", op: "eq", value: "login" },
      { key: "statement", op: "contains", value: "DELETE" },
      { key: "statement", op: "not_contains", value: "WHERE" },
      { key: "database", op: "in", value: "orders, sales" },
      { key: "success", op: "eq", value: "failed" },
    ]
  );
});

test("a rule with missing fields loads safe defaults and keeps malformed filters", () => {
  const state = formStateFromRule(
    { filter: { object: { unknown: "x" }, principal: ["sa"] } },
    ids()
  );
  assert.equal(state.name, "");
  assert.deepEqual(state.groupBy, []);
  assert.equal(state.threshold, "5");
  assert.equal(state.windowMin, "10");
  assert.equal(state.silence, 0);
  assert.equal(state.channel, "log");
  assert.equal(state.target, "");
  assert.deepEqual(state.channelIds, []);
  assert.equal(state.enabled, true);
  assert.deepEqual(state.preserved, { object: { unknown: "x" }, principal: ["sa"] });
  assert.deepEqual(state.rows, []);
  assert.deepEqual(formStateFromRule(null, ids()).rows, []);
});

test("the update body sends the loaded form and enabled, preserving unknown keys", () => {
  const state = formStateFromRule(storedRule, ids());
  assert.deepEqual(ruleUpdateBodyFromForm(state), {
    name: "Brute force",
    filter: storedRule.filter,
    group_by: ["principal", "instance_id"],
    threshold: 7,
    window_seconds: 900,
    silence_minutes: 15,
    channel_ids: ["ch-1", "ch-2"],
    enabled: false,
  });
});

test("the create body keeps the POST shape without enabled or created_at", () => {
  const state = formStateFromRule(
    { ...storedRule, channels: [], notify_channel: "log", notify_target: "" },
    ids()
  );
  const body = ruleBodyFromForm(state);
  assert.equal("enabled" in body, false);
  assert.equal("created_at" in body, false);
  assert.equal("id" in body, false);
  assert.equal("notify_target" in body, false);
  assert.equal("notify_channel" in body, false);
  assert.deepEqual(body.channel_ids, []);
  assert.equal(ruleUpdateBodyFromForm(state).enabled, false);
});

test("object_name grouping loads and round-trips on edit", () => {
  const grouped = {
    ...storedRule,
    group_by: ["principal", "object_name", "instance_id"],
    classified: true,
  };
  const state = formStateFromRule(grouped, ids());
  assert.deepEqual(state.groupBy, ["principal", "object_name", "instance_id"]);
  assert.deepEqual(ruleUpdateBodyFromForm(state).group_by, grouped.group_by);
});

test("editing the newhost rule keeps its first_seen condition unchanged", () => {
  const newhost = {
    id: "newhost-rule",
    name: "First login from a host",
    filter: { category: "login", action: "LOGIN_SUCCEEDED" },
    group_by: ["principal", "client_host"],
    threshold: 1,
    window_seconds: 3600,
    silence_minutes: 0,
    first_seen: { learning_days: 7 },
    enabled: true,
    channels: [],
  };
  const state = formStateFromRule(newhost, ids());
  assert.deepEqual(state.conditions.firstSeen, { present: true, learningDays: "7" });
  assert.deepEqual(ruleUpdateBodyFromForm(state).first_seen, { learning_days: 7 });
});

test("bodies trim the name and the target and round the window in seconds", () => {
  const state = {
    name: "  spaced  ",
    rows: [],
    preserved: {},
    groupBy: [],
    threshold: "2",
    windowMin: "1.5",
    silence: "0",
    channel: "webhook",
    target: " https://hook.example/x ",
    channelIds: ["c1", "c1", "c2", ""],
    enabled: true,
  };
  assert.deepEqual(ruleBodyFromForm(state), {
    name: "spaced",
    filter: {},
    group_by: [],
    threshold: 2,
    window_seconds: 90,
    silence_minutes: 0,
    channel_ids: ["c1", "c2"],
  });
  assert.equal(ruleUpdateBodyFromForm(state).enabled, true);
});
