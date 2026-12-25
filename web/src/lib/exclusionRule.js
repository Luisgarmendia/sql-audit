// Combined exclusion rules: every condition of a rule must match.
import { exactPattern } from "./exclusionPattern.js";
import { fmtNumber } from "./format.js";
import { t } from "./i18n.svelte.js";

export const RULE_FIELDS = ["principal", "database", "host_name", "client_host", "application", "action", "object"];

export const SUGGESTION_FIELDS = ["principal", "action", "application", "database", "client_host", "host_name", "object"];

// GET /api/exclusions/overview path; the API names the instance filter instance_id.
export function overviewPath({ instance = "", range = "24h" } = {}) {
  const params = new URLSearchParams();
  params.set("range", range || "24h");
  if (instance) params.set("instance_id", instance);
  return "/api/exclusions/overview?" + params.toString();
}

export function suggestionFieldCount(suggestions, field) {
  const values = suggestions?.fields?.[field];
  return Array.isArray(values) ? values.length : 0;
}

export function totalSuggestions(suggestions) {
  return SUGGESTION_FIELDS.reduce((total, field) => total + suggestionFieldCount(suggestions, field), 0);
}

// The selected field's values, most frequent first, optionally filtered by text.
export function filteredFieldValues(suggestions, field, query = "") {
  const values = suggestions?.fields?.[field];
  const rows = Array.isArray(values) ? values.slice() : [];
  const needle = String(query ?? "").trim().toLowerCase();
  return rows
    .sort((a, b) => (Number(b?.count) || 0) - (Number(a?.count) || 0))
    .filter((item) => !needle || String(item?.value ?? "").toLowerCase().includes(needle));
}

export const fieldName = (field) => t("excl.name." + field);

function hostName(raw) {
  try {
    return (typeof raw === "string" ? JSON.parse(raw) : raw)?.host_name;
  } catch {
    return undefined;
  }
}

// The values an event has, as conditions that match them literally.
export function eventConditions(event) {
  const values = {
    principal: event.principal,
    database: event.database_name,
    host_name: hostName(event.raw),
    client_host: event.client_host,
    application: event.application_name,
    action: event.action,
    object: event.object_name,
  };
  return RULE_FIELDS.filter((field) => typeof values[field] === "string" && values[field] !== "").map((field) => ({
    field,
    value: values[field],
    pattern: exactPattern(values[field]),
    preselected: field === "principal" || field === "database",
  }));
}

export function conditionText({ field, pattern }) {
  // Literal when no wildcard is left once the escaped tokens are taken out.
  const literal = !/[*?]/.test(pattern.replace(/\[[*?[]\]/g, ""));
  const value = literal ? pattern.replace(/\[([*?[])\]/g, "$1") : pattern;
  return fieldName(field) + " " + t(literal ? "excl.is" : "excl.matches") + " " + value;
}

export function readBack(conditions) {
  return conditions.map(conditionText).join(" " + t("excl.and") + " ");
}

const LIMIT = /(\d+) of (\d+) are already used by the enabled rules, (\d+) available, this rule needs (\d+)/;

// The server's limit error in plain words; any other message is returned as is.
export function limitText(message) {
  const m = LIMIT.exec(message);
  if (!m) return message;
  const [used, max, free, needs] = m.slice(1);
  return t("excl.limit", { used, max, free, needs });
}

export function warningText(warning) {
  const key = "excl.warn." + warning.code;
  const vars = {
    code: warning.code,
    count: fmtNumber(warning.count ?? 0),
    accounts: (warning.accounts ?? []).join(", "),
    fields: (warning.fields ?? []).map(fieldName).join(", "),
  };
  const text = t(key, vars);
  return text === key ? t("excl.warn.other", vars) : text;
}

// Saving needs an answered preview. A failed or partial one leaves the effect
// unknown, at least for older events: the user has to acknowledge it.
export function canSave(preview, understood = false) {
  if (preview.status === "error" || preview.result?.partial) return understood;
  return preview.status === "ok";
}

export function needsConfirm(preview) {
  return Boolean(preview.result?.warnings?.length || preview.result?.alarm_rules?.length);
}

// Exclusion editors on screen. Automatic reloads leave the list that holds one
// alone, so nothing typed or ticked disappears under the user.
export const openEditors = new Set();

// Debounced preview that only publishes the answer to the latest request.
export function createPreview(send, publish, delay = 350) {
  let seq = 0;
  let timer = null;
  let abort = null;
  const stop = () => {
    seq++;
    clearTimeout(timer);
    abort?.abort();
    abort = null;
  };
  return {
    stop,
    update(body) {
      stop();
      const mine = seq;
      if (!body) return publish({ status: "idle" });
      publish({ status: "loading" });
      timer = setTimeout(async () => {
        try {
          abort = new AbortController();
          const result = await send(body, abort.signal);
          if (mine === seq) publish({ status: "ok", result });
        } catch (error) {
          if (mine === seq) publish({ status: "error", error });
        }
      }, delay);
    },
  };
}
