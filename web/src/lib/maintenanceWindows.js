// Pure helpers for maintenance windows (/api/maintenance-windows).
// Times are edited as datetime-local in the platform time zone and stored or
// sent as RFC3339 UTC.
import { isoToZoneInput, zoneInputToISO } from "./format.js";

export const MAINTENANCE_NOTE_MAX = 2000;

export function maintenanceWindowsPath() {
  return "/api/maintenance-windows";
}

export function maintenanceWindowPath(id) {
  return "/api/maintenance-windows/" + encodeURIComponent(id);
}

// Half-open [starts_at, ends_at): active, upcoming or past.
export function windowState(win, now = Date.now()) {
  const start = Date.parse(win?.starts_at || "");
  const end = Date.parse(win?.ends_at || "");
  if (Number.isNaN(start) || Number.isNaN(end)) return win?.active ? "active" : "past";
  if (now < start) return "upcoming";
  if (now < end) return "active";
  return "past";
}

// Editable form values for a stored window in the platform zone.
export function windowFormFrom(win, zone) {
  return {
    instance_id: win?.instance_id || "",
    starts_local: isoToZoneInput(win?.starts_at || "", zone),
    ends_local: isoToZoneInput(win?.ends_at || "", zone),
    note: win?.note || "",
  };
}

// Convert the form to the API body and validate like the server: both bounds
// required, ends after starts, note at most 2000 characters.
export function maintenanceWindowPayload(form = {}, zone) {
  const errors = {};
  const startsRaw = String(form.starts_local ?? "").trim();
  const endsRaw = String(form.ends_local ?? "").trim();
  const starts = zoneInputToISO(startsRaw, zone);
  const ends = zoneInputToISO(endsRaw, zone);
  if (!startsRaw) errors.starts_local = "maintenance.err.startRequired";
  else if (!starts) errors.starts_local = "maintenance.err.startInvalid";
  if (!endsRaw) errors.ends_local = "maintenance.err.endRequired";
  else if (!ends) errors.ends_local = "maintenance.err.endInvalid";
  if (!errors.starts_local && !errors.ends_local && Date.parse(ends) <= Date.parse(starts)) {
    errors.ends_local = "maintenance.err.order";
  }
  const note = String(form.note ?? "").trim();
  if ([...note].length > MAINTENANCE_NOTE_MAX) errors.note = "maintenance.err.noteLong";
  const instance = String(form.instance_id ?? "").trim();
  return {
    ok: Object.keys(errors).length === 0,
    errors,
    body: {
      instance_id: instance || null,
      starts_at: starts,
      ends_at: ends,
      note,
    },
  };
}
