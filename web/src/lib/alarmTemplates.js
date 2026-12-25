// Pure helpers for the recommended alarms (GET /api/alarm-templates and their
// preview and activate actions).

import { DAYS } from "./ruleConditions.js";

export { DAYS };

const KNOWN_INPUTS = [
  "threshold",
  "window_seconds",
  "silence_minutes",
  "channel_ids",
  "accounts",
  "exclude_principals",
  "after_failures",
  "outside_schedule",
  "first_seen",
  "rows_over",
];

const MAX_LIST = 20;

// Server limits (alarm_conditions.go); an input's own min / max replace them.
const LIMITS = {
  after_failures: { minutes: 1440 },
  first_seen: { min: 1, max: 365 },
  rows_over: { min: 1, max: 1_000_000_000 },
};

const GROUPS = {
  access: ["brute", "spray", "sa", "bfok", "newhost", "ssms", "denied"],
  permissions: ["sysadmin", "login", "offhours", "ownership", "serverrole"],
  data: ["drop", "ddl", "restore", "massread", "classified"],
  server: ["xp", "audit", "config", "linked", "trustworthy", "clr", "baseline"],
};
const SEVERITY_RANK = { critical: 0, high: 1, medium: 2 };

// state: "all" | "active" | "inactive".
export function groupTemplates(templates, state = "all") {
  const list = (Array.isArray(templates) ? templates : []).filter(
    (item) => state === "all" || Boolean(item.active) === (state === "active")
  );
  const groupOf = (item) => Object.keys(GROUPS).find((id) => GROUPS[id].includes(item.key)) || "other";
  return [...Object.keys(GROUPS), "other"]
    .map((id) => ({
      id,
      items: list
        .filter((item) => groupOf(item) === id)
        .sort((a, b) => (SEVERITY_RANK[a.severity] ?? 3) - (SEVERITY_RANK[b.severity] ?? 3)),
    }))
    .filter((group) => group.items.length > 0);
}

function inputsOf(template) {
  return Array.isArray(template?.inputs) ? template.inputs : [];
}

export function inputNames(template) {
  return inputsOf(template).map((input) => input?.name);
}

export function unknownInputs(template) {
  return inputNames(template).filter((name) => !KNOWN_INPUTS.includes(name));
}

const text = (value) => (value === undefined || value === null ? "" : String(value));
const minutes = (seconds) => (seconds ? String(seconds / 60) : "");

export function formFromTemplate(template) {
  const schedule = template?.outside_schedule;
  return {
    threshold: text(template?.threshold),
    windowMin: minutes(template?.window_seconds),
    silence: 0,
    channelIds: [],
    accounts: "",
    exclude: "",
    failCount: text(template?.after_failures?.count),
    failWindowMin: minutes(template?.after_failures?.window_seconds),
    days: Array.isArray(schedule?.days) ? [...schedule.days] : [],
    from: text(schedule?.from),
    to: text(schedule?.to),
    learningDays: text(template?.first_seen?.learning_days),
    rowsOver: text(template?.rows_over),
  };
}

// Comma or line separated values, trimmed and without repeats.
export function listValues(raw) {
  return [...new Set(String(raw ?? "").split(/[,\n]/).map((value) => value.trim()).filter(Boolean))];
}

// A condition left completely empty (the server sent no default) is not sent.
function blank(form, name) {
  if (name === "after_failures") return !form.failCount && !form.failWindowMin;
  if (name === "outside_schedule") return form.days.length === 0 && !form.from && !form.to;
  if (name === "first_seen") return !text(form.learningDays).trim();
  return !text(form.rowsOver).trim();
}

const wholeIn = (value, min, max) => Number.isInteger(Number(value)) && Number(value) >= min && Number(value) <= max;
const timeOfDay = /^([01]\d|2[0-3]):[0-5]\d$/;

// { input name: i18n key } for every wrong field.
export function validateTemplateForm(form, template) {
  const errors = {};
  for (const input of inputsOf(template)) {
    const name = input.name;
    const limit = (side) => input[side] ?? LIMITS[name]?.[side];
    if (name === "threshold") {
      if (!wholeIn(form.threshold, 1, Number.MAX_SAFE_INTEGER)) errors[name] = "ruleForm.thresholdInvalid";
    } else if (name === "window_seconds") {
      if (!(Number(form.windowMin) > 0)) errors[name] = "ruleForm.windowInvalid";
    } else if (name === "silence_minutes") {
      if (text(form.silence) === "" || !wholeIn(form.silence, 0, Number.MAX_SAFE_INTEGER)) errors[name] = "ruleForm.silenceInvalid";
    } else if (name === "accounts" || name === "exclude_principals") {
      const count = listValues(name === "accounts" ? form.accounts : form.exclude).length;
      if (name === "accounts" && count === 0) errors[name] = "rec.err.accountsRequired";
      else if (count > MAX_LIST) errors[name] = "rec.err.tooMany";
    } else if (name === "after_failures") {
      const window = Number(form.failWindowMin);
      if (!blank(form, name) && !(wholeIn(form.failCount, 1, Number.MAX_SAFE_INTEGER) && window > 0 && window <= LIMITS[name].minutes)) {
        errors[name] = "rec.err.afterFailures";
      }
    } else if (name === "outside_schedule") {
      const valid =
        form.days.length > 0 &&
        timeOfDay.test(form.from) &&
        (timeOfDay.test(form.to) || form.to === "24:00") &&
        form.from !== form.to;
      if (!blank(form, name) && !valid) errors[name] = "rec.err.schedule";
    } else if (name === "first_seen") {
      if (!blank(form, name) && !wholeIn(form.learningDays, limit("min"), limit("max"))) errors[name] = "rec.err.learningDays";
    } else if (name === "rows_over") {
      if (!blank(form, name) && !wholeIn(form.rowsOver, limit("min"), limit("max"))) errors[name] = "rec.err.rowsOver";
    }
  }
  return errors;
}

// Body of preview and activate: only what the template's inputs list.
export function templateBody(form, template) {
  const names = inputNames(template);
  const body = {};
  const has = (name) => names.includes(name);
  if (has("threshold")) body.threshold = Number(form.threshold);
  if (has("window_seconds")) body.window_seconds = Math.round(Number(form.windowMin) * 60);
  if (has("silence_minutes")) body.silence_minutes = Number(form.silence);
  if (has("channel_ids")) body.channel_ids = [...new Set(form.channelIds)];
  if (has("accounts")) body.accounts = listValues(form.accounts);
  if (has("exclude_principals") && listValues(form.exclude).length) body.exclude_principals = listValues(form.exclude);
  if (has("after_failures") && !blank(form, "after_failures")) {
    body.after_failures = { count: Number(form.failCount), window_seconds: Math.round(Number(form.failWindowMin) * 60) };
  }
  if (has("outside_schedule") && !blank(form, "outside_schedule")) {
    body.outside_schedule = { days: DAYS.filter((day) => form.days.includes(day)), from: form.from, to: form.to };
  }
  if (has("first_seen") && !blank(form, "first_seen")) body.first_seen = { learning_days: Number(form.learningDays) };
  if (has("rows_over") && !blank(form, "rows_over")) body.rows_over = Number(form.rowsOver);
  return body;
}

// The input a server validation message talks about, or "". The conditions come
// first: their messages also mention "window_seconds".
export function serverErrorField(message) {
  const order = [
    "after_failures",
    "outside_schedule",
    "first_seen",
    "rows_over",
    "exclude_principals",
    "accounts",
    "channel_ids",
    "silence_minutes",
    "window_seconds",
    "threshold",
  ];
  return order.find((name) => String(message).includes(name)) || "";
}

// The preview counts the matching events of the whole range and the groups over
// the threshold in its last window.
export function firesALot(preview, threshold) {
  if (!preview) return false;
  return Number(preview.breaching_groups) >= 3 || Number(preview.matched) >= 10 * Math.max(1, Number(threshold) || 1);
}

export function coverageLines(template, instances = []) {
  const gaps = Array.isArray(template?.coverage_gaps) ? template.coverage_gaps : [];
  return gaps.map((gap) => ({
    instance: instances.find((item) => item.id === gap.instance_id)?.name || gap.instance_id,
    categories: gap.missing_categories || [],
    data: gap.missing_data || [],
    message: gap.message || "",
  }));
}
