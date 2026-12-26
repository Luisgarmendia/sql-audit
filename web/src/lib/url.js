import { ALARM_STATUS_VALUES, CATEGORY_VALUES, DASHBOARD_RANGE_VALUES, NOISE_RANGE_VALUES, OUTCOME_VALUES, RANGE_VALUES, VIEW_IDS } from "./constants.js";
import { REPORT_RANGES } from "./reports.js";
import { TIMELINE_RANGES } from "./timeline.js";

export const DEFAULT_FILTERS = {
  q: "",
  range: "all",
  from: "",
  to: "",
  instance: "",
  database: "",
  object: "",
  label: "",
  statement_q: "",
  include_batches: false,
  category: "",
  outcome: "any",
  status: "active",
  rule: "",
  principal: "",
  client_host: "",
  preset: "",
  timezone: "",
  dba: "",
};

export function parseUrlState(search) {
  const params = new URLSearchParams(search || "");
  let view = params.get("view") || "dashboard";
  if (view === "global") view = "audit";
  if (!VIEW_IDS.includes(view)) view = "dashboard";

  const rangeParam = params.get("range");
  const category = params.get("category");
  const outcome = params.get("outcome");
  const status = params.get("status");
  const rule = params.get("rule") || "";
  const from = params.get("from") || "";
  const to = params.get("to") || "";
  const parsedPage = Number.parseInt(params.get("page") || "1", 10);

  let range;
  if (view === "integrity") {
    // Integrity is a non-range view: never carry a window in its URL.
    range = "all";
  } else if (view === "reports") {
    range = REPORT_RANGES.includes(rangeParam) ? rangeParam : "today";
  } else if (view === "timeline") {
    range = TIMELINE_RANGES.includes(rangeParam) ? rangeParam : "24h";
  } else if (RANGE_VALUES.includes(rangeParam)) range = rangeParam;
  else if (from || to) range = "custom";
  else range = DEFAULT_FILTERS.range;

  // The dashboard knows 24h / 7d / 30d / all; the noise view only 24h / 7d / 30d.
  // A missing or unsupported range falls back to 24h.
  if (view === "dashboard" && !DASHBOARD_RANGE_VALUES.includes(rangeParam)) range = "24h";
  if (view === "noise" && !NOISE_RANGE_VALUES.includes(rangeParam)) range = "24h";

  return {
    view,
    filters: {
      q: params.get("q") || "",
      range,
      from: view === "integrity" ? "" : from,
      to: view === "integrity" ? "" : to,
      instance: params.get("instance") || "",
      database: params.get("database") || "",
      object: params.get("object") || "",
      label: params.get("label") || "",
      statement_q: params.get("statement_q") || "",
      include_batches: params.get("include_batches") === "1",
      category: CATEGORY_VALUES.includes(category) ? category : "",
      outcome: OUTCOME_VALUES.includes(outcome) ? outcome : DEFAULT_FILTERS.outcome,
      status: ALARM_STATUS_VALUES.includes(status) ? status : DEFAULT_FILTERS.status,
      rule,
      principal: params.get("principal") || "",
      client_host: params.get("client_host") || "",
      preset: params.get("preset") || "",
      timezone: params.get("timezone") || "",
      dba: params.get("dba") || "",
    },
    incident: view === "alarms" ? params.get("incident") || "" : "",
    page: Number.isFinite(parsedPage) && parsedPage > 1 ? parsedPage : 1,
  };
}

export function buildQuery({ view, filters, page, incident = "" }) {
  const params = new URLSearchParams();
  if (view !== "dashboard") params.set("view", view);
  if (filters.q) params.set("q", filters.q);
  if (
    view !== "integrity" &&
    filters.range &&
    (filters.range !== "all" || view === "dashboard" || view === "timeline")
  ) {
    params.set("range", filters.range);
  }
  if (filters.range === "custom" && view !== "integrity") {
    if (filters.from) params.set("from", filters.from);
    if (filters.to) params.set("to", filters.to);
  }
  if (filters.instance) params.set("instance", filters.instance);
  if (filters.database) params.set("database", filters.database);
  if (filters.object) params.set("object", filters.object);
  if (filters.label) params.set("label", filters.label);
  if (filters.statement_q) params.set("statement_q", filters.statement_q);
  if (view === "audit" && filters.include_batches) params.set("include_batches", "1");
  if (filters.category) params.set("category", filters.category);
  if (filters.outcome && filters.outcome !== "any") params.set("outcome", filters.outcome);
  if (view === "alarms" && filters.status && filters.status !== DEFAULT_FILTERS.status) {
    params.set("status", filters.status);
  }
  if (view === "alarms" && filters.rule) params.set("rule", filters.rule);
  if (view === "alarms" && incident) params.set("incident", incident);
  if (view === "audit" && filters.principal) params.set("principal", filters.principal);
  if (view === "reports" && filters.principal) params.set("principal", filters.principal);
  if (view === "timeline" && filters.principal) params.set("principal", filters.principal);
  if (view === "reports" && filters.preset) params.set("preset", filters.preset);
  if (view === "reports" && filters.timezone) params.set("timezone", filters.timezone);
  if (view === "reports" && filters.dba) params.set("dba", filters.dba);
  if (view === "audit" && filters.client_host) params.set("client_host", filters.client_host);
  if (view === "timeline" && filters.client_host) params.set("client_host", filters.client_host);
  if (page > 1) params.set("page", String(page));
  const query = params.toString();
  return query ? "?" + query : "";
}
