// Pure helpers for Settings → Backups (/api/backup-schedule, /api/backups).
// Validation mirrors the server contract for the scheduled backup settings.
// No Svelte or i18n imports so they run under node --test.

export const BACKUP_CADENCES = ["daily", "weekly"];
export const BACKUP_WEEKDAYS = [0, 1, 2, 3, 4, 5, 6];
export const BACKUP_RETENTION_MIN = 1;
export const BACKUP_RETENTION_MAX = 50;
export const BACKUP_TIME_RE = /^([01]\d|2[0-3]):[0-5]\d$/;
export const BACKUP_PASSPHRASE_ENV = "CONTROLD_BACKUP_PASSPHRASE";
// Absolute local path, drive path or UNC share (same shape as the archive).
const DESTINATION_RE = /^([A-Za-z]:[\\/]|\\\\|\/)/;

export const BACKUP_FORM_DEFAULTS = {
  enabled: false,
  cadence: "daily",
  weekday: "",
  time_of_day: "02:00",
  destination: "",
  retention_count: 7,
};

export function backupSchedulePath() {
  return "/api/backup-schedule";
}

export function backupsPath() {
  return "/api/backups";
}

export function backupRunPath() {
  return "/api/backups/run";
}

function text(value) {
  return typeof value === "string" ? value : "";
}

function integer(value) {
  if (typeof value === "number" && Number.isFinite(value)) return Number.isInteger(value) ? value : null;
  if (typeof value === "string" && value.trim() !== "") {
    const n = Number(value.trim());
    return Number.isInteger(n) ? n : null;
  }
  return null;
}

// GET /api/backup-schedule response -> view state, tolerating missing or bad fields.
export function mapBackupSchedule(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const cadence = BACKUP_CADENCES.includes(src.cadence) ? src.cadence : "daily";
  const weekday = integer(src.weekday);
  const time = text(src.time_of_day).trim();
  const retention = integer(src.retention_count);
  const status = src.last_status === "ok" || src.last_status === "error" ? src.last_status : "";
  return {
    enabled: src.enabled === true,
    cadence,
    weekday: cadence === "weekly" && weekday !== null && weekday >= 0 && weekday <= 6 ? weekday : null,
    time_of_day: BACKUP_TIME_RE.test(time) ? time : BACKUP_FORM_DEFAULTS.time_of_day,
    destination: text(src.destination).trim(),
    retention_count:
      retention !== null && retention >= BACKUP_RETENTION_MIN && retention <= BACKUP_RETENTION_MAX
        ? retention
        : BACKUP_FORM_DEFAULTS.retention_count,
    passphrase_configured: src.passphrase_configured === true,
    timezone: text(src.timezone),
    last_run_at: text(src.last_run_at) || null,
    last_status: status,
    last_error: text(src.last_error),
    last_file: text(src.last_file),
  };
}

// Editable form state from the GET/PUT response (or defaults when missing).
export function backupFormFrom(schedule) {
  const s = mapBackupSchedule(schedule);
  return {
    enabled: s.enabled,
    cadence: s.cadence,
    weekday: s.weekday === null ? "" : String(s.weekday),
    time_of_day: s.time_of_day,
    destination: s.destination,
    retention_count: s.retention_count,
  };
}

// Returns { ok, errors: { field: i18nKey } } mirroring the server checks.
export function validateBackupForm(form = {}) {
  const f = form && typeof form === "object" ? form : {};
  const errors = {};
  const destination = text(f.destination).trim();
  if (destination === "") errors.destination = "backup.err.destinationRequired";
  else if (!DESTINATION_RE.test(destination)) errors.destination = "backup.err.destinationAbsolute";
  if (!BACKUP_CADENCES.includes(f.cadence)) errors.cadence = "backup.err.cadence";
  if (f.cadence === "weekly") {
    const present = f.weekday !== "" && f.weekday !== null && f.weekday !== undefined;
    const weekday = present ? Number(f.weekday) : Number.NaN;
    if (!present || !Number.isInteger(weekday) || weekday < 0 || weekday > 6) {
      errors.weekday = "backup.err.weekdayRequired";
    }
  }
  if (!BACKUP_TIME_RE.test(text(f.time_of_day).trim())) {
    errors.time_of_day = "backup.err.time";
  }
  const retentionPresent = f.retention_count !== "" && f.retention_count !== null && f.retention_count !== undefined;
  const retention = retentionPresent ? Number(String(f.retention_count).trim()) : Number.NaN;
  if (
    !retentionPresent ||
    !Number.isInteger(retention) ||
    retention < BACKUP_RETENTION_MIN ||
    retention > BACKUP_RETENTION_MAX
  ) {
    errors.retention_count = "backup.err.retention";
  }
  return { ok: Object.keys(errors).length === 0, errors };
}

// PUT /api/backup-schedule body: weekday is null for daily cadence.
export function backupPayload(form = {}) {
  const f = form && typeof form === "object" ? form : {};
  const cadence = f.cadence === "weekly" ? "weekly" : "daily";
  const weekday = cadence === "weekly" ? integer(f.weekday) : null;
  return {
    enabled: f.enabled === true,
    cadence,
    weekday: weekday !== null && weekday >= 0 && weekday <= 6 ? weekday : null,
    time_of_day: text(f.time_of_day).trim(),
    destination: text(f.destination).trim(),
    retention_count: Number(f.retention_count),
  };
}

export function mapBackupRow(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const size = src.size_bytes;
  return {
    name: text(src.name),
    size_bytes: typeof size === "number" && Number.isFinite(size) && size > 0 ? Math.floor(size) : 0,
    created_at: text(src.created_at),
  };
}

// GET /api/backups response -> directory + row list; missing arrays become [].
export function mapBackups(res) {
  const src = res && typeof res === "object" && !Array.isArray(res) ? res : {};
  return {
    directory: text(src.directory),
    backups: Array.isArray(src.backups) ? src.backups.map(mapBackupRow) : [],
  };
}

// Binary size with up to 2 decimals, rounded to the console locale.
export function formatBackupBytes(value, locale = "en-US") {
  const bytes = typeof value === "number" && Number.isFinite(value) ? Math.max(0, Math.floor(value)) : 0;
  if (bytes < 1024) {
    try {
      return bytes.toLocaleString(locale) + " B";
    } catch {
      return String(bytes) + " B";
    }
  }
  const units = ["KB", "MB", "GB", "TB"];
  let amount = bytes;
  let unit = -1;
  do {
    amount /= 1024;
    unit++;
  } while (amount >= 1024 && unit < units.length - 1);
  const digits = amount >= 100 ? 0 : amount >= 10 ? 1 : 2;
  try {
    return (
      amount.toLocaleString(locale, { minimumFractionDigits: 0, maximumFractionDigits: digits }) +
      " " +
      units[unit]
    );
  } catch {
    return amount.toFixed(digits) + " " + units[unit];
  }
}

// Instant as a date and time in `zone` (platform zone) or the host zone when empty.
export function formatBackupLocal(value, zone = "", locale = "en-US") {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return String(value);
  const options = {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  };
  if (zone) options.timeZone = zone;
  try {
    return new Intl.DateTimeFormat(locale, options).format(date);
  } catch {
    return String(value);
  }
}

export function backupStatusKey(status) {
  if (status === "ok") return "backup.status.ok";
  if (status === "error") return "backup.status.error";
  return "backup.status.never";
}
