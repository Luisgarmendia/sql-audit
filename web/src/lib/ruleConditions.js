// Conditions a rule has on top of its filter. The server keeps a condition the
// update omits, so the editor only shows them and sends them to the preview.

export const CONDITION_FIELDS = ["after_failures", "outside_schedule", "first_seen", "rows_over"];

export function ruleConditions(rule) {
  const out = {};
  for (const field of CONDITION_FIELDS) {
    if (rule?.[field] !== undefined && rule[field] !== null) out[field] = rule[field];
  }
  return out;
}

// One { id, vars, days? } per condition; `id` is the i18n key.
export function conditionDescriptors(rule) {
  const { after_failures: failures, outside_schedule: schedule, first_seen: firstSeen, rows_over: rows } = ruleConditions(rule);
  const out = [];
  if (failures) {
    out.push({ id: "condition.afterFailures", vars: { count: failures.count, minutes: failures.window_seconds / 60 } });
  }
  if (schedule) {
    out.push({ id: "condition.outsideSchedule", days: schedule.days || [], vars: { from: schedule.from, to: schedule.to } });
  }
  if (firstSeen) out.push({ id: "condition.firstSeen", vars: { days: firstSeen.learning_days } });
  if (rows !== undefined) out.push({ id: "condition.rowsOver", vars: { rows } });
  return out;
}

export function conditionTexts(rule, t, zone = "") {
  return conditionDescriptors(rule).map((item) => {
    if (!item.days) return t(item.id, item.vars);
    const text = t(item.id, { ...item.vars, days: item.days.map((day) => t("days." + day)).join(", ") });
    return zone ? text + " (" + zone + ")" : text;
  });
}
