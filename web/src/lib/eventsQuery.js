// Builds the events list URL for GET /api/events and, with another base path,
// for GET /api/archive/consult/{session}/events (same filters and shape).
// `bounds` are the resolved { from, to }; `paging` is { limit, offset }.

export function buildEventsPath(basePath, filters, { from = "", to = "", limit, offset } = {}) {
  const f = filters || {};
  const params = new URLSearchParams();
  if (f.instance) params.set("instance", f.instance);
  if (f.database) params.set("database", f.database);
  if (f.object) params.set("object", f.object);
  const label = (f.label || "").trim();
  if (label) params.set("label", label);
  if (f.category) params.set("category", f.category);
  if (f.principal) params.set("principal", f.principal);
  if (f.client_host) params.set("client_host", f.client_host);
  if (f.outcome === "success") params.set("success", "true");
  else if (f.outcome === "failed") params.set("success", "false");
  const q = (f.q || "").trim();
  if (q) params.set("q", q);
  const statementQ = (f.statement_q || "").trim();
  if (statementQ) params.set("statement_q", statementQ);
  if (f.include_batches) params.set("include_batches", "1");
  if (from) params.set("from", from);
  if (to) params.set("to", to);
  if (limit !== undefined) params.set("limit", String(limit));
  if (offset !== undefined) params.set("offset", String(offset));
  const qs = params.toString();
  return basePath + (qs ? "?" + qs : "");
}
