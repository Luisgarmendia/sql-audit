// Alarm rule filter helpers shared by the rule form and the rules table.
// A text key holds a string (case-insensitive exact match), one operator
// object, or an array of 1 to 8 operator objects combined with AND; the
// "success" key holds a boolean.

export const FILTER_TEXT_KEYS = [
  "object",
  "application",
  "principal",
  "action",
  "category",
  "database",
  "instance",
  "client_host",
  "statement",
];

export const FILTER_OPERATORS = [
  "eq",
  "contains",
  "prefix",
  "suffix",
  "ne",
  "not_contains",
  "not_prefix",
  "not_suffix",
  "in",
  "not_in",
  "contains_any",
];

// Negations only match when the event field exists (non-empty after trim).
export const NEGATED_OPERATORS = ["ne", "not_contains", "not_prefix", "not_suffix", "not_in"];

export const FILTER_KEYS = [...FILTER_TEXT_KEYS, "success"];

export const MAX_IN_VALUES = 20;
export const MAX_CONDITIONS = 8;

const DEFAULT_OPERATOR_LABELS = {
  eq: "equals",
  contains: "contains",
  prefix: "starts with",
  suffix: "ends with",
  ne: "not equals",
  not_contains: "does not contain",
  not_prefix: "does not start with",
  not_suffix: "does not end with",
  in: "in",
  not_in: "not in",
  contains_any: "contains any of",
};

function defaultOperatorLabel(op) {
  return DEFAULT_OPERATOR_LABELS[op] || op;
}

function isPlainObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function isListOperator(op) {
  return op === "in" || op === "not_in" || op === "contains_any";
}

export function isNegatedOperator(op) {
  return NEGATED_OPERATORS.includes(op);
}

export function makeFilterRow(key, value = "", id = "") {
  return { id, key, op: "eq", value };
}

export function defaultFilterRows(nextId = () => "") {
  return [
    makeFilterRow("category", "", nextId()),
    makeFilterRow("action", "", nextId()),
    makeFilterRow("success", "any", nextId()),
    makeFilterRow("instance", "", nextId()),
  ];
}

export function splitInList(raw) {
  if (Array.isArray(raw)) {
    return raw
      .filter((item) => typeof item === "string" || typeof item === "number")
      .map((item) => String(item).trim())
      .filter(Boolean);
  }
  if (typeof raw !== "string") return [];
  return raw
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
}

// Returns an i18n key for the first problem in a row, or "" when it is valid.
// An empty eq value is valid: it means "no constraint" and is not sent.
export function validateFilterRow(row) {
  if (!row || !FILTER_KEYS.includes(row.key)) return "";
  if (row.key === "success") return "";
  const op = FILTER_OPERATORS.includes(row.op) ? row.op : "eq";
  if (isListOperator(op)) {
    const values = splitInList(row.value);
    if (values.length === 0) return "ruleForm.filterInEmpty";
    if (values.length > MAX_IN_VALUES) return "ruleForm.filterInTooMany";
    return "";
  }
  const value = typeof row.value === "string" ? row.value.trim() : "";
  if (op !== "eq" && !value) return "ruleForm.filterValueRequired";
  return "";
}

// Validates the rows as condition groups: at most MAX_CONDITIONS per key, no
// repeated operator inside one array and no empty operator value in an array.
export function validateFilterRows(rows) {
  const errors = {};
  const list = (Array.isArray(rows) ? rows : []).filter(Boolean);
  const groups = new Map();
  for (const row of list) {
    const code = validateFilterRow(row);
    if (code) errors[row.id] = code;
    if (!FILTER_TEXT_KEYS.includes(row.key)) continue;
    if (!groups.has(row.key)) groups.set(row.key, []);
    groups.get(row.key).push(row);
  }
  for (const group of groups.values()) {
    if (group.length > MAX_CONDITIONS) {
      for (const row of group.slice(MAX_CONDITIONS)) {
        if (!errors[row.id]) errors[row.id] = "ruleForm.filterTooManyConditions";
      }
      continue;
    }
    if (group.length === 1 && group[0].empty) {
      if (!errors[group[0].id]) errors[group[0].id] = "ruleForm.filterEmptyArray";
      continue;
    }
    const isArray = group.length > 1 || group.some((row) => row.array);
    const seen = new Set();
    for (const row of group) {
      const op = FILTER_OPERATORS.includes(row.op) ? row.op : "eq";
      if (seen.has(op) && !errors[row.id]) errors[row.id] = "ruleForm.filterDuplicateOperator";
      seen.add(op);
      const value = typeof row.value === "string" ? row.value.trim() : "";
      if (isArray && op === "eq" && !value && !errors[row.id]) {
        errors[row.id] = "ruleForm.filterValueRequired";
      }
    }
  }
  return errors;
}

// The operand a loaded row came with while it is unedited: the display text
// loses spaces and splits values that hold commas.
function storedOperand(row, op) {
  const stored = row.stored;
  return stored && stored.key === row.key && stored.op === op && stored.value === row.value ? stored : null;
}

// The fields that already have a condition, shown as rows or preserved.
export function usedFilterKeys(rows, preserved = {}) {
  return new Set([...(rows || []).map((row) => row.key), ...Object.keys(preserved || {})]);
}

export function rowToFilterValue(row) {
  if (!row || !FILTER_KEYS.includes(row.key)) return undefined;
  if (row.key === "success") {
    if (row.value === "success") return true;
    if (row.value === "failed") return false;
    return undefined;
  }
  const op = FILTER_OPERATORS.includes(row.op) ? row.op : "eq";
  const stored = storedOperand(row, op);
  if (stored) return op === "eq" ? stored.operand : { [op]: stored.operand };
  if (isListOperator(op)) {
    const values = splitInList(row.value);
    if (values.length === 0) return undefined;
    return { [op]: values };
  }
  const value = typeof row.value === "string" ? row.value.trim() : "";
  if (!value) return undefined;
  return op === "eq" ? value : { [op]: value };
}

// One condition as the operator object used inside an array value.
function conditionToFilterObject(row) {
  const op = FILTER_OPERATORS.includes(row.op) ? row.op : "eq";
  const stored = storedOperand(row, op);
  if (stored) return { [op]: stored.operand };
  if (isListOperator(op)) return { [op]: splitInList(row.value) };
  return { [op]: typeof row.value === "string" ? row.value.trim() : "" };
}

// Adds one more condition for the same key, right after its last condition.
export function addCondition(rows, id, nextId = () => "") {
  const list = Array.isArray(rows) ? rows : [];
  const row = list.find((candidate) => candidate && candidate.id === id);
  if (!row || !FILTER_TEXT_KEYS.includes(row.key)) return list;
  if (row.empty) {
    return list.map((candidate) =>
      candidate.id === id ? { ...candidate, empty: false } : candidate
    );
  }
  if (list.filter((candidate) => candidate && candidate.key === row.key).length >= MAX_CONDITIONS) {
    return list;
  }
  let insertAt = list.indexOf(row) + 1;
  list.forEach((candidate, index) => {
    if (candidate && candidate.key === row.key) insertAt = index + 1;
  });
  const condition = makeFilterRow(row.key, "", nextId());
  return [...list.slice(0, insertAt), condition, ...list.slice(insertAt)];
}

// Removes one condition row, keeping at least one row in the form.
export function removeCondition(rows, id) {
  const list = Array.isArray(rows) ? rows : [];
  if (list.length <= 1) return list;
  return list.filter((row) => row.id !== id);
}

// Merges the editable rows over preserved keys from a loaded rule, so legacy
// keys the form does not edit are sent back untouched. Several conditions for
// one key compose into the JSON array form combined with AND.
export function composeAlarmFilter(rows, preserved = {}) {
  const filter = isPlainObject(preserved) ? { ...preserved } : {};
  const list = (Array.isArray(rows) ? rows : []).filter(
    (row) => row && FILTER_KEYS.includes(row.key)
  );
  const done = new Set();
  for (const row of list) {
    if (done.has(row.key)) continue;
    done.add(row.key);
    const group = list.filter((candidate) => candidate.key === row.key);
    if (row.key === "success") {
      const value = rowToFilterValue(group[0]);
      if (value === undefined) delete filter.success;
      else filter.success = value;
      continue;
    }
    const isArray = group.length > 1 || group.some((candidate) => candidate.array);
    if (isArray) {
      filter[row.key] = group.every((candidate) => candidate.empty)
        ? []
        : group.map(conditionToFilterObject);
      continue;
    }
    const value = rowToFilterValue(group[0]);
    if (value === undefined) delete filter[row.key];
    else filter[row.key] = value;
  }
  return filter;
}

// One stored condition-object entry, or null when it is not representable.
function parseStoredCondition(item) {
  if (!isPlainObject(item)) return null;
  const entries = Object.entries(item);
  if (entries.length !== 1) return null;
  const [op, operand] = entries[0];
  if (!FILTER_OPERATORS.includes(op)) return null;
  if (isListOperator(op)) {
    if (!Array.isArray(operand) || !operand.every((value) => typeof value === "string")) {
      return null;
    }
    return { op, value: operand.join(", "), operand };
  }
  if (typeof operand !== "string") return null;
  return { op, value: operand, operand };
}

// Splits a stored filter into editable rows plus keys to preserve verbatim.
// Values it cannot represent (unknown operators, wrong types) are preserved.
export function rowsFromFilter(filter, nextId = () => "") {
  const loaded = (key, { op, value, operand }) => ({
    id: nextId(),
    key,
    op,
    value,
    stored: { key, op, value, operand },
  });
  const source = isPlainObject(filter) ? filter : {};
  const rows = [];
  const preserved = {};
  for (const [key, value] of Object.entries(source)) {
    if (key === "success") {
      if (typeof value === "boolean") {
        rows.push(makeFilterRow("success", value ? "success" : "failed", nextId()));
      } else {
        preserved[key] = value;
      }
      continue;
    }
    if (!FILTER_TEXT_KEYS.includes(key)) {
      preserved[key] = value;
      continue;
    }
    if (typeof value === "string") {
      rows.push(loaded(key, { op: "eq", value, operand: value }));
      continue;
    }
    if (Array.isArray(value)) {
      if (value.length === 0) {
        rows.push({ id: nextId(), key, op: "eq", value: "", array: true, empty: true });
        continue;
      }
      const conditions = value.map(parseStoredCondition);
      if (conditions.length === 0 || conditions.some((condition) => !condition)) {
        preserved[key] = value;
        continue;
      }
      for (const condition of conditions) {
        rows.push({ ...loaded(key, condition), array: true });
      }
      continue;
    }
    if (isPlainObject(value)) {
      const condition = parseStoredCondition(value);
      if (condition) {
        rows.push(loaded(key, condition));
      } else {
        preserved[key] = value;
      }
      continue;
    }
    preserved[key] = value;
  }
  return { rows, preserved };
}

function describeCondition(item, opLabel) {
  if (!isPlainObject(item)) return "";
  const entries = Object.entries(item);
  if (entries.length !== 1) return "";
  const [op, operand] = entries[0];
  if (!FILTER_OPERATORS.includes(op)) return "";
  if (isListOperator(op)) {
    if (!Array.isArray(operand)) return "";
    return opLabel(op) + " (" + operand.map((value) => String(value)).join(", ") + ")";
  }
  if (typeof operand !== "string") return "";
  return opLabel(op) + " " + operand;
}

// Compact one-line description used by the rules table. Arrays of conditions
// are joined with andLabel and described with opLabel.
export function filterSummaryParts(filter, opLabel = defaultOperatorLabel, andLabel = "and") {
  if (!isPlainObject(filter)) return [];
  const parts = [];
  for (const [key, value] of Object.entries(filter)) {
    if (key === "success" && typeof value === "boolean") {
      parts.push("outcome=" + (value ? "success" : "failed"));
      continue;
    }
    if (typeof value === "string") {
      if (value) parts.push(key + "=" + value);
      continue;
    }
    if (Array.isArray(value)) {
      const described = value.map((item) => describeCondition(item, opLabel));
      if (described.length > 0 && described.every(Boolean)) {
        parts.push(key + " " + described.join(" " + andLabel + " "));
        continue;
      }
    }
    if (isPlainObject(value)) {
      const entries = Object.entries(value);
      if (entries.length === 1) {
        const [op, operand] = entries[0];
        if (isListOperator(op) && Array.isArray(operand)) {
          const label = op === "in" ? "in" : op === "not_in" ? "not in" : opLabel(op);
          parts.push(key + " " + label + " (" + operand.map((item) => String(item)).join(", ") + ")");
          continue;
        }
        if (typeof operand === "string") {
          const symbol =
            op === "eq"
              ? "="
              : op === "ne"
                ? "!="
                : op === "contains"
                  ? "~"
                  : op === "prefix"
                    ? "^"
                    : op === "suffix"
                      ? "$"
                      : op === "not_contains"
                        ? "!~"
                        : op === "not_prefix"
                          ? "!^"
                          : op === "not_suffix"
                            ? "!$"
                            : " " + op + " ";
          parts.push(key + symbol + operand);
          continue;
        }
      }
    }
    try {
      const json = JSON.stringify(value);
      parts.push(json === undefined ? key : key + "=" + json);
    } catch {
      parts.push(key);
    }
  }
  return parts;
}
