// Alarm rule filter helpers shared by the rule form and the rules table.
// The filter is a plain JSON object: text keys hold a string (case-insensitive
// exact match) or a single-operator object, and "success" holds a boolean.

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

export const FILTER_OPERATORS = ["eq", "contains", "prefix", "ne", "in"];

export const FILTER_KEYS = [...FILTER_TEXT_KEYS, "success"];

export const MAX_IN_VALUES = 20;

function isPlainObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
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
  if (op === "in") {
    const values = splitInList(row.value);
    if (values.length === 0) return "ruleForm.filterInEmpty";
    if (values.length > MAX_IN_VALUES) return "ruleForm.filterInTooMany";
    return "";
  }
  const value = typeof row.value === "string" ? row.value.trim() : "";
  if (op !== "eq" && !value) return "ruleForm.filterValueRequired";
  return "";
}

export function rowToFilterValue(row) {
  if (!row || !FILTER_KEYS.includes(row.key)) return undefined;
  if (row.key === "success") {
    if (row.value === "success") return true;
    if (row.value === "failed") return false;
    return undefined;
  }
  const op = FILTER_OPERATORS.includes(row.op) ? row.op : "eq";
  if (op === "in") {
    const values = splitInList(row.value);
    if (values.length === 0) return undefined;
    return { in: values };
  }
  const value = typeof row.value === "string" ? row.value.trim() : "";
  if (!value) return undefined;
  return op === "eq" ? value : { [op]: value };
}

// Merges the editable rows over preserved keys from a loaded rule, so legacy
// keys the form does not edit are sent back untouched.
export function composeAlarmFilter(rows, preserved = {}) {
  const filter = isPlainObject(preserved) ? { ...preserved } : {};
  for (const row of Array.isArray(rows) ? rows : []) {
    if (!row || !FILTER_KEYS.includes(row.key)) continue;
    const value = rowToFilterValue(row);
    if (value === undefined) delete filter[row.key];
    else filter[row.key] = value;
  }
  return filter;
}

// Splits a stored filter into editable rows plus keys to preserve verbatim.
// Values it cannot represent (unknown operators, wrong types) are preserved.
export function rowsFromFilter(filter, nextId = () => "") {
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
      rows.push(makeFilterRow(key, value, nextId()));
      continue;
    }
    if (isPlainObject(value)) {
      const entries = Object.entries(value);
      const [op, operand] = entries.length === 1 ? entries[0] : [];
      if (FILTER_OPERATORS.includes(op)) {
        if (op === "in") {
          if (Array.isArray(operand) && operand.every((item) => typeof item === "string")) {
            rows.push({ id: nextId(), key, op, value: operand.join(", ") });
          } else {
            preserved[key] = value;
          }
        } else if (typeof operand === "string") {
          rows.push({ id: nextId(), key, op, value: operand });
        } else {
          preserved[key] = value;
        }
        continue;
      }
    }
    preserved[key] = value;
  }
  return { rows, preserved };
}

// Compact one-line description used by the rules table.
export function filterSummaryParts(filter) {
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
    if (isPlainObject(value)) {
      const entries = Object.entries(value);
      if (entries.length === 1) {
        const [op, operand] = entries[0];
        if (op === "in" && Array.isArray(operand)) {
          parts.push(key + " in (" + operand.map((item) => String(item)).join(", ") + ")");
          continue;
        }
        if (typeof operand === "string") {
          const symbol =
            op === "eq" ? "=" : op === "ne" ? "!=" : op === "contains" ? "~" : op === "prefix" ? "^" : " " + op + " ";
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
