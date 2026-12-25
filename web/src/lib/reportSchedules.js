// Pure helpers for the scheduled reports UI (/api/report-schedules).
// Validation mirrors the server contract in store/report_schedules.go.

export const SCHEDULE_KINDS = ["principal", "instance", "risk"];
export const SCHEDULE_RANGES = ["24h", "7d", "30d", "all"];
export const SCHEDULE_CADENCES = ["daily", "weekly"];
export const SCHEDULE_WEEKDAYS = [0, 1, 2, 3, 4, 5, 6];
export const SCHEDULE_FORMATS = ["csv", "pdf"];
export const SCHEDULE_NAME_MAX = 200;
export const SCHEDULE_CHANNELS_MAX = 50;
export const SCHEDULE_TIME_RE = /^([01]\d|2[0-3]):[0-5]\d$/;

export function scheduleListPath() {
  return "/api/report-schedules";
}

export function schedulePath(id) {
  return "/api/report-schedules/" + encodeURIComponent(id);
}

export function scheduleLatestPath(id) {
  return schedulePath(id) + "/latest";
}

// Editable form state from a stored schedule (or defaults for a new one).
export function scheduleFormFrom(schedule) {
  const s = schedule || {};
  return {
    name: s.name ?? "",
    kind: SCHEDULE_KINDS.includes(s.kind) ? s.kind : "instance",
    instance_id: s.instance_id ?? "",
    principal: s.principal ?? "",
    preset: s.preset ?? "",
    range: SCHEDULE_RANGES.includes(s.range) ? s.range : "24h",
    cadence: SCHEDULE_CADENCES.includes(s.cadence) ? s.cadence : "daily",
    weekday: s.weekday === null || s.weekday === undefined ? "" : String(s.weekday),
    time_of_day: s.time_of_day || "08:00",
    format: SCHEDULE_FORMATS.includes(s.format) ? s.format : "csv",
    channel_ids: Array.isArray(s.channel_ids) ? [...s.channel_ids] : [],
    enabled: s.enabled !== false,
  };
}

// Returns { ok, errors: { field: i18nKey } } mirroring the server checks.
export function validateScheduleForm(form = {}) {
  const errors = {};
  const name = String(form.name ?? "").trim();
  if (!name) errors.name = "schedules.err.nameRequired";
  else if ([...name].length > SCHEDULE_NAME_MAX) errors.name = "schedules.err.nameLong";
  if (!SCHEDULE_KINDS.includes(form.kind)) errors.kind = "schedules.err.kind";
  if (!SCHEDULE_RANGES.includes(form.range)) errors.range = "schedules.err.range";
  if (!SCHEDULE_CADENCES.includes(form.cadence)) errors.cadence = "schedules.err.cadence";
  if (form.cadence === "weekly") {
    const weekday = Number(form.weekday);
    const present = form.weekday !== "" && form.weekday !== null && form.weekday !== undefined;
    if (!present || !Number.isInteger(weekday) || weekday < 0 || weekday > 6) {
      errors.weekday = "schedules.err.weekdayRequired";
    }
  }
  if (!SCHEDULE_TIME_RE.test(String(form.time_of_day ?? "").trim())) {
    errors.time_of_day = "schedules.err.time";
  }
  if (!SCHEDULE_FORMATS.includes(form.format)) errors.format = "schedules.err.format";
  const ids = Array.isArray(form.channel_ids) ? form.channel_ids : [];
  if (ids.length > SCHEDULE_CHANNELS_MAX) errors.channel_ids = "schedules.err.channelsMax";
  else if (ids.some((id) => typeof id !== "string" || !id.trim())) {
    errors.channel_ids = "schedules.err.channelsEmpty";
  }
  return { ok: Object.keys(errors).length === 0, errors };
}

// POST/PUT body. Weekday is sent only for weekly cadence (null for daily);
// principal/preset are sent only for the kinds that use them.
export function schedulePayload(form = {}) {
  const cadence = form.cadence === "weekly" ? "weekly" : "daily";
  const ids = (Array.isArray(form.channel_ids) ? form.channel_ids : [])
    .map((id) => String(id).trim())
    .filter(Boolean);
  const body = {
    name: String(form.name ?? "").trim(),
    kind: form.kind,
    instance_id: String(form.instance_id ?? "").trim(),
    range: form.range,
    cadence,
    weekday: cadence === "weekly" ? Number(form.weekday) : null,
    time_of_day: String(form.time_of_day ?? "").trim(),
    format: form.format,
    channel_ids: [...new Set(ids)],
    enabled: form.enabled !== false,
  };
  if (form.kind === "principal") body.principal = String(form.principal ?? "").trim();
  if (form.kind === "risk") body.preset = String(form.preset ?? "").trim();
  return body;
}
