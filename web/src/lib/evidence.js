// Pure helpers for the signed evidence ZIP downloads (v0.1.52):
// incident detail (incident_id mode) and audit log range mode.
import { zoneInputToISO } from "./format.js";

// GET /api/evidence?incident_id=<id>
export function evidenceIncidentPath(incidentId) {
  const id = String(incidentId ?? "").trim();
  if (!id) throw new Error("incident id is required");
  return "/api/evidence?incident_id=" + encodeURIComponent(id);
}

// GET /api/evidence range mode. Only the parameters the endpoint accepts are
// sent: from/to plus instance_id, principal, client_host, category, action,
// object, database and include_batches=1.
export function evidenceRangePath(filters = {}, { from = "", to = "" } = {}) {
  const params = new URLSearchParams();
  if (from) params.set("from", from);
  if (to) params.set("to", to);
  if (filters.instance) params.set("instance_id", filters.instance);
  if (filters.principal) params.set("principal", filters.principal);
  if (filters.client_host) params.set("client_host", filters.client_host);
  if (filters.category) params.set("category", filters.category);
  if (filters.action) params.set("action", filters.action);
  if (filters.object) params.set("object", filters.object);
  if (filters.database) params.set("database", filters.database);
  if (filters.include_batches) params.set("include_batches", "1");
  return "/api/evidence?" + params.toString();
}

// Convert the dialog's datetime-local bounds from the platform zone to RFC3339
// UTC and require a complete, increasing range.
export function evidenceRangeFromInputs(fromLocal, toLocal, zone) {
  const from = zoneInputToISO(fromLocal || "", zone);
  const to = zoneInputToISO(toLocal || "", zone);
  let error = "";
  if (!from || !to) error = "evidence.err.range";
  else if (Date.parse(to) <= Date.parse(from)) error = "evidence.err.order";
  return { ok: !error, error, from, to };
}
