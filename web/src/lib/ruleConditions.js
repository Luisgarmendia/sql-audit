// Conditions a rule has on top of its filter. The editor edits all of them,
// previews the chosen ones and sends null on update to remove a cleared one.

export const DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

export const CONDITION_FIELDS = ["after_failures", "outside_schedule", "first_seen", "rows_over", "classified"];

const MAX_AFTER_FAILURES_MINUTES = 1440;
const MAX_LEARNING_DAYS = 365;
const MAX_ROWS_OVER = 1_000_000_000;
const TIME_OF_DAY = /^([01]\d|2[0-3]):[0-5]\d$/;

const text = (value) => (value === undefined || value === null ? "" : String(value));
const wholeIn = (value, min, max) => {
  const number = Number(value);
  return Number.isInteger(number) && number >= min && number <= max;
};

export function ruleConditions(rule) {
  const out = {};
  for (const field of CONDITION_FIELDS) {
    if (rule?.[field] !== undefined && rule[field] !== null) out[field] = rule[field];
  }
  return out;
}

// One { id, vars, days? } per condition; `id` is the i18n key.
export function conditionDescriptors(rule) {
  const {
    after_failures: failures,
    outside_schedule: schedule,
    first_seen: firstSeen,
    rows_over: rows,
    classified,
  } = ruleConditions(rule);
  const out = [];
  if (failures) {
    out.push({ id: "condition.afterFailures", vars: { count: failures.count, minutes: failures.window_seconds / 60 } });
  }
  if (schedule) {
    out.push({ id: "condition.outsideSchedule", days: schedule.days || [], vars: { from: schedule.from, to: schedule.to } });
  }
  if (firstSeen) out.push({ id: "condition.firstSeen", vars: { days: firstSeen.learning_days } });
  if (rows !== undefined) out.push({ id: "condition.rowsOver", vars: { rows } });
  if (classified === true) out.push({ id: "condition.classified", vars: {} });
  return out;
}

export function conditionTexts(rule, t, zone = "") {
  return conditionDescriptors(rule).map((item) => {
    if (!item.days) return t(item.id, item.vars);
    const text = t(item.id, { ...item.vars, days: item.days.map((day) => t("days." + day)).join(", ") });
    return zone ? text + " (" + zone + ")" : text;
  });
}

// Editable form values for every rule condition, plus whether the loaded rule
// already had that condition (so clearing it sends null and removing it).
export function conditionFormFromRule(rule) {
  const source = rule && typeof rule === "object" ? rule : {};
  const failures = source.after_failures && typeof source.after_failures === "object" ? source.after_failures : null;
  const schedule = source.outside_schedule && typeof source.outside_schedule === "object" ? source.outside_schedule : null;
  const firstSeen = source.first_seen && typeof source.first_seen === "object" ? source.first_seen : null;
  const rows = source.rows_over !== undefined && source.rows_over !== null ? source.rows_over : null;
  return {
    afterFailures: {
      present: failures !== null,
      count: failures ? text(failures.count) : "",
      minutes:
        failures && failures.window_seconds !== undefined && failures.window_seconds !== null
          ? text(Number(failures.window_seconds) / 60)
          : "",
    },
    outsideSchedule: {
      present: schedule !== null,
      days: Array.isArray(schedule?.days) ? DAYS.filter((day) => schedule.days.includes(day)) : [],
      from: schedule ? text(schedule.from) : "",
      to: schedule ? text(schedule.to) : "",
    },
    firstSeen: {
      present: firstSeen !== null,
      learningDays: firstSeen ? text(firstSeen.learning_days) : "",
    },
    rowsOver: {
      present: rows !== null,
      value: rows !== null ? text(rows) : "",
    },
    classified: {
      present: typeof source.classified === "boolean",
      initial: source.classified === true,
      checked: source.classified === true,
    },
  };
}

function blankFailures(failures) {
  return !text(failures?.count).trim() && !text(failures?.minutes).trim();
}

function blankSchedule(schedule) {
  return (
    !(Array.isArray(schedule?.days) && schedule.days.length > 0) &&
    !text(schedule?.from).trim() &&
    !text(schedule?.to).trim()
  );
}

function blankFirstSeen(firstSeen) {
  return !text(firstSeen?.learningDays).trim();
}

function blankRowsOver(rows) {
  return !text(rows?.value).trim();
}

// { condition field: i18n key } for every invalid condition. Blank conditions
// are absent and valid.
export function validateConditionForm(form) {
  const conditions = form && typeof form === "object" ? form : {};
  const errors = {};

  const failures = conditions.afterFailures || {};
  if (!blankFailures(failures)) {
    const count = text(failures.count).trim();
    const minutes = Number(text(failures.minutes).trim());
    const seconds = Math.round(minutes * 60);
    if (
      !wholeIn(count, 1, Number.MAX_SAFE_INTEGER) ||
      !Number.isFinite(minutes) ||
      minutes <= 0 ||
      seconds < 1 ||
      seconds > MAX_AFTER_FAILURES_MINUTES * 60
    ) {
      errors.after_failures = "rec.err.afterFailures";
    }
  }

  const schedule = conditions.outsideSchedule || {};
  if (!blankSchedule(schedule)) {
    const days = Array.isArray(schedule.days) ? schedule.days : [];
    const from = text(schedule.from).trim();
    const to = text(schedule.to).trim();
    const valid =
      days.length > 0 &&
      days.every((day) => DAYS.includes(day)) &&
      new Set(days).size === days.length &&
      TIME_OF_DAY.test(from) &&
      (TIME_OF_DAY.test(to) || to === "24:00") &&
      from !== to;
    if (!valid) errors.outside_schedule = "rec.err.schedule";
  }

  const firstSeen = conditions.firstSeen || {};
  if (!blankFirstSeen(firstSeen) && !wholeIn(text(firstSeen.learningDays).trim(), 1, MAX_LEARNING_DAYS)) {
    errors.first_seen = "rec.err.learningDays";
  }

  const rows = conditions.rowsOver || {};
  if (!blankRowsOver(rows) && !wholeIn(text(rows.value).trim(), 1, MAX_ROWS_OVER)) {
    errors.rows_over = "rec.err.rowsOver";
  }

  return errors;
}

function conditionValueBody(form) {
  const conditions = form && typeof form === "object" ? form : {};
  const out = {};

  const failures = conditions.afterFailures || {};
  if (!blankFailures(failures)) {
    out.after_failures = {
      count: Number(text(failures.count).trim()),
      window_seconds: Math.round(Number(text(failures.minutes).trim()) * 60),
    };
  }

  const schedule = conditions.outsideSchedule || {};
  if (!blankSchedule(schedule)) {
    out.outside_schedule = {
      days: DAYS.filter((day) => (Array.isArray(schedule.days) ? schedule.days : []).includes(day)),
      from: text(schedule.from).trim(),
      to: text(schedule.to).trim(),
    };
  }

  const firstSeen = conditions.firstSeen || {};
  if (!blankFirstSeen(firstSeen)) {
    out.first_seen = { learning_days: Number(text(firstSeen.learningDays).trim()) };
  }

  const rows = conditions.rowsOver || {};
  if (!blankRowsOver(rows)) out.rows_over = Number(text(rows.value).trim());

  const classified = conditions.classified || {};
  if (classified.checked) out.classified = true;
  else if (classified.present) out.classified = classified.initial ? null : false;

  return out;
}

// Conditions to preview or create with: only those currently chosen.
export function conditionPreviewFromForm(form) {
  const body = conditionValueBody(form);
  const out = {};
  for (const [name, value] of Object.entries(body)) {
    if (value !== null) out[name] = value;
  }
  return out;
}

// PUT condition fields: chosen values, null for a cleared loaded condition and
// omitted for a condition that was absent and stays absent.
export function conditionBodyFromForm(form) {
  const conditions = form && typeof form === "object" ? form : {};
  const out = conditionValueBody(conditions);
  const failures = conditions.afterFailures || {};
  if (!("after_failures" in out) && failures.present && blankFailures(failures)) out.after_failures = null;
  const schedule = conditions.outsideSchedule || {};
  if (!("outside_schedule" in out) && schedule.present && blankSchedule(schedule)) out.outside_schedule = null;
  const firstSeen = conditions.firstSeen || {};
  if (!("first_seen" in out) && firstSeen.present && blankFirstSeen(firstSeen)) out.first_seen = null;
  const rows = conditions.rowsOver || {};
  if (!("rows_over" in out) && rows.present && blankRowsOver(rows)) out.rows_over = null;
  return out;
}
