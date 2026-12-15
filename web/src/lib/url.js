import { CATEGORY_VALUES, OUTCOME_VALUES, RANGE_VALUES, VIEW_IDS } from "./constants.js";

export const DEFAULT_FILTERS = {
  q: "",
  range: "all",
  from: "",
  to: "",
  instance: "",
  database: "",
  category: "",
  outcome: "any",
};

export function parseUrlState(search) {
  const params = new URLSearchParams(search || "");
  let view = params.get("view") || "audit";
  if (view === "global") view = "audit";
  if (!VIEW_IDS.includes(view)) view = "audit";

  const rangeParam = params.get("range");
  const category = params.get("category");
  const outcome = params.get("outcome");
  const from = params.get("from") || "";
  const to = params.get("to") || "";
  const parsedPage = Number.parseInt(params.get("page") || "1", 10);

  let range;
  if (RANGE_VALUES.includes(rangeParam)) range = rangeParam;
  else if (from || to) range = "custom";
  else range = DEFAULT_FILTERS.range;

  return {
    view,
    filters: {
      q: params.get("q") || "",
      range,
      from,
      to,
      instance: params.get("instance") || "",
      database: params.get("database") || "",
      category: CATEGORY_VALUES.includes(category) ? category : "",
      outcome: OUTCOME_VALUES.includes(outcome) ? outcome : DEFAULT_FILTERS.outcome,
    },
    page: Number.isFinite(parsedPage) && parsedPage > 1 ? parsedPage : 1,
  };
}

export function buildQuery({ view, filters, page }) {
  const params = new URLSearchParams();
  if (view !== "audit") params.set("view", view);
  if (filters.q) params.set("q", filters.q);
  if (filters.range && filters.range !== "all") params.set("range", filters.range);
  if (filters.range === "custom") {
    if (filters.from) params.set("from", filters.from);
    if (filters.to) params.set("to", filters.to);
  }
  if (filters.instance) params.set("instance", filters.instance);
  if (filters.database) params.set("database", filters.database);
  if (filters.category) params.set("category", filters.category);
  if (filters.outcome && filters.outcome !== "any") params.set("outcome", filters.outcome);
  if (page > 1) params.set("page", String(page));
  const query = params.toString();
  return query ? "?" + query : "";
}
