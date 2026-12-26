import test from "node:test";
import assert from "node:assert/strict";

const B = await import(new URL("../src/lib/backup.js", import.meta.url));
const { backupEn, backupEs } = await import(new URL("../src/lib/i18n.backup.js", import.meta.url));

test("backup constants and API paths match the contract", () => {
  assert.deepEqual(B.BACKUP_CADENCES, ["daily", "weekly"]);
  assert.deepEqual(B.BACKUP_WEEKDAYS, [0, 1, 2, 3, 4, 5, 6]);
  assert.equal(B.BACKUP_RETENTION_MIN, 1);
  assert.equal(B.BACKUP_RETENTION_MAX, 50);
  assert.equal(B.BACKUP_PASSPHRASE_ENV, "CONTROLD_BACKUP_PASSPHRASE");
  assert.deepEqual(B.BACKUP_FORM_DEFAULTS, {
    enabled: false,
    cadence: "daily",
    weekday: "",
    time_of_day: "02:00",
    destination: "",
    retention_count: 7,
  });
  assert.equal(B.backupSchedulePath(), "/api/backup-schedule");
  assert.equal(B.backupsPath(), "/api/backups");
  assert.equal(B.backupRunPath(), "/api/backups/run");
});

test("backup schedule maps the GET response and tolerates bad fields", () => {
  const res = {
    enabled: true,
    cadence: "weekly",
    weekday: 3,
    time_of_day: "02:30",
    destination: " D:\\SqlAuditBackups ",
    retention_count: 12,
    passphrase_configured: true,
    timezone: "America/Tegucigalpa",
    last_run_at: "2026-05-01T08:30:00Z",
    last_status: "ok",
    last_error: "",
    last_file: "sqlaudit-backup-20260501-023000.sqlbackup",
  };
  assert.deepEqual(B.mapBackupSchedule(res), {
    enabled: true,
    cadence: "weekly",
    weekday: 3,
    time_of_day: "02:30",
    destination: "D:\\SqlAuditBackups",
    retention_count: 12,
    passphrase_configured: true,
    timezone: "America/Tegucigalpa",
    last_run_at: "2026-05-01T08:30:00Z",
    last_status: "ok",
    last_error: "",
    last_file: "sqlaudit-backup-20260501-023000.sqlbackup",
  });

  const defaults = B.mapBackupSchedule(null);
  assert.deepEqual(defaults, {
    enabled: false,
    cadence: "daily",
    weekday: null,
    time_of_day: "02:00",
    destination: "",
    retention_count: 7,
    passphrase_configured: false,
    timezone: "",
    last_run_at: null,
    last_status: "",
    last_error: "",
    last_file: "",
  });

  const loose = B.mapBackupSchedule({
    enabled: "yes",
    cadence: "hourly",
    weekday: "3",
    time_of_day: "25:00",
    destination: 42,
    retention_count: 99,
    passphrase_configured: 1,
    last_run_at: "",
    last_status: "weird",
    last_error: null,
    last_file: 7,
  });
  assert.equal(loose.enabled, false);
  assert.equal(loose.cadence, "daily");
  assert.equal(loose.weekday, null);
  assert.equal(loose.time_of_day, "02:00");
  assert.equal(loose.destination, "");
  assert.equal(loose.retention_count, 7);
  assert.equal(loose.passphrase_configured, false);
  assert.equal(loose.last_run_at, null);
  assert.equal(loose.last_status, "");
  assert.equal(loose.last_error, "");
  assert.equal(loose.last_file, "");

  // Daily schedules never keep a weekday.
  assert.equal(B.mapBackupSchedule({ ...res, cadence: "daily" }).weekday, null);
  // ISO weekdays are accepted from a JSON number or numeric string.
  assert.equal(B.mapBackupSchedule({ cadence: "weekly", weekday: "6" }).weekday, 6);
  assert.equal(B.mapBackupSchedule({ cadence: "weekly", weekday: 7 }).weekday, null);
});

test("backup form defaults come from the response", () => {
  assert.deepEqual(B.backupFormFrom(null), B.BACKUP_FORM_DEFAULTS);
  const form = B.backupFormFrom({
    enabled: true,
    cadence: "weekly",
    weekday: 1,
    time_of_day: "23:15",
    destination: "/var/backups",
    retention_count: 30,
  });
  assert.deepEqual(form, {
    enabled: true,
    cadence: "weekly",
    weekday: "1",
    time_of_day: "23:15",
    destination: "/var/backups",
    retention_count: 30,
  });
  // Daily cadence clears the weekday field even if the response carries one.
  assert.equal(B.backupFormFrom({ cadence: "daily", weekday: 4 }).weekday, "");
});

test("backup form validation mirrors the server rules", () => {
  const base = {
    enabled: true,
    cadence: "weekly",
    weekday: "3",
    time_of_day: "02:30",
    destination: "D:\\SqlAuditBackups",
    retention_count: 7,
  };
  assert.deepEqual(B.validateBackupForm(base), { ok: true, errors: {} });

  for (const destination of ["D:\\backups", "d:/backups", "\\\\srv\\share\\backups", "/var/backups"]) {
    assert.deepEqual(B.validateBackupForm({ ...base, destination }), { ok: true, errors: {} }, destination);
  }
  assert.deepEqual(B.validateBackupForm({ ...base, destination: "  " }).errors, {
    destination: "backup.err.destinationRequired",
  });
  assert.deepEqual(B.validateBackupForm({ ...base, destination: "relative\\dir" }).errors, {
    destination: "backup.err.destinationAbsolute",
  });
  assert.deepEqual(B.validateBackupForm({ ...base, cadence: "hourly" }).errors, {
    cadence: "backup.err.cadence",
  });
  assert.deepEqual(B.validateBackupForm({ ...base, weekday: "" }).errors, {
    weekday: "backup.err.weekdayRequired",
  });
  assert.deepEqual(B.validateBackupForm({ ...base, weekday: null }).errors, {
    weekday: "backup.err.weekdayRequired",
  });
  assert.deepEqual(B.validateBackupForm({ ...base, weekday: "7" }).errors, {
    weekday: "backup.err.weekdayRequired",
  });
  assert.deepEqual(B.validateBackupForm({ ...base, weekday: "1.5" }).errors, {
    weekday: "backup.err.weekdayRequired",
  });
  // Daily cadence needs no weekday.
  assert.deepEqual(B.validateBackupForm({ ...base, cadence: "daily", weekday: "" }), { ok: true, errors: {} });

  for (const time of ["00:00", "23:59", "02:30"]) {
    assert.deepEqual(B.validateBackupForm({ ...base, time_of_day: time }), { ok: true, errors: {} }, time);
  }
  for (const time of ["", "2:30", "24:00", "12:60", "12:3"]) {
    assert.deepEqual(B.validateBackupForm({ ...base, time_of_day: time }).errors, {
      time_of_day: "backup.err.time",
    }, time);
  }

  for (const retention_count of [1, 7, 50, "12"]) {
    assert.deepEqual(B.validateBackupForm({ ...base, retention_count }), { ok: true, errors: {} }, String(retention_count));
  }
  for (const retention_count of [0, 51, -1, 1.5, "", null, "abc"]) {
    assert.deepEqual(B.validateBackupForm({ ...base, retention_count }).errors, {
      retention_count: "backup.err.retention",
    }, String(retention_count));
  }

  const all = B.validateBackupForm({
    enabled: true,
    cadence: "weekly",
    weekday: "",
    time_of_day: "25:00",
    destination: "",
    retention_count: 0,
  });
  assert.equal(all.ok, false);
  assert.deepEqual(all.errors, {
    destination: "backup.err.destinationRequired",
    weekday: "backup.err.weekdayRequired",
    time_of_day: "backup.err.time",
    retention_count: "backup.err.retention",
  });
  assert.deepEqual(B.validateBackupForm(null), {
    ok: false,
    errors: {
      destination: "backup.err.destinationRequired",
      cadence: "backup.err.cadence",
      time_of_day: "backup.err.time",
      retention_count: "backup.err.retention",
    },
  });
});

test("backup payload trims the form and sends weekday only when weekly", () => {
  assert.deepEqual(B.backupPayload({
    enabled: true,
    cadence: "weekly",
    weekday: "3",
    time_of_day: " 02:30 ",
    destination: " D:\\SqlAuditBackups ",
    retention_count: "8",
  }), {
    enabled: true,
    cadence: "weekly",
    weekday: 3,
    time_of_day: "02:30",
    destination: "D:\\SqlAuditBackups",
    retention_count: 8,
  });
  assert.deepEqual(B.backupPayload({
    enabled: false,
    cadence: "daily",
    weekday: "3",
    time_of_day: "02:30",
    destination: "/var/backups",
    retention_count: 7,
  }), {
    enabled: false,
    cadence: "daily",
    weekday: null,
    time_of_day: "02:30",
    destination: "/var/backups",
    retention_count: 7,
  });
  assert.deepEqual(B.backupPayload({ cadence: "daily", weekday: "", time_of_day: "", destination: "", retention_count: "" }), {
    enabled: false,
    cadence: "daily",
    weekday: null,
    time_of_day: "",
    destination: "",
    retention_count: 0,
  });
});

test("backup list maps the GET response and tolerates bad fields", () => {
  const res = {
    directory: "D:\\SqlAuditBackups",
    backups: [
      { name: "sqlaudit-backup-20260501-023000.sqlbackup", size_bytes: 1572864, created_at: "2026-05-01T08:30:00Z" },
      { name: "sqlaudit-backup-20260430-023000.sqlbackup", size_bytes: 512, created_at: "2026-04-30T08:30:00Z" },
    ],
  };
  assert.deepEqual(B.mapBackups(res), res);
  assert.deepEqual(B.mapBackups(null), { directory: "", backups: [] });
  assert.deepEqual(B.mapBackups({ directory: 7, backups: "x" }), { directory: "", backups: [] });
  assert.deepEqual(B.mapBackupRow({ name: 1, size_bytes: "9", created_at: null }), {
    name: "",
    size_bytes: 0,
    created_at: "",
  });
  assert.deepEqual(B.mapBackups({ backups: [null, { name: "a.sqlbackup", size_bytes: -3 }] }), {
    directory: "",
    backups: [
      { name: "", size_bytes: 0, created_at: "" },
      { name: "a.sqlbackup", size_bytes: 0, created_at: "" },
    ],
  });
});

test("backup formatting covers bytes and zoned local timestamps", () => {
  assert.equal(B.formatBackupBytes(0), "0 B");
  assert.equal(B.formatBackupBytes(512), "512 B");
  assert.equal(B.formatBackupBytes(1024), "1 KB");
  assert.equal(B.formatBackupBytes(1536), "1.5 KB");
  assert.equal(B.formatBackupBytes(1572864), "1.5 MB");
  assert.equal(B.formatBackupBytes(-5), "0 B");
  assert.equal(B.formatBackupBytes("x"), "0 B");
  assert.equal(B.formatBackupBytes(1536, "es-ES"), "1,5 KB");

  assert.equal(B.formatBackupLocal("2026-01-02T03:04:05Z", "UTC", "en-US"), "01/02/2026, 03:04:05");
  assert.equal(B.formatBackupLocal("2026-01-02T03:04:05Z", "UTC", "es-ES"), "02/01/2026, 03:04:05");
  assert.equal(B.formatBackupLocal("2026-01-02T03:04:05Z", "America/Tegucigalpa", "en-US"), "01/01/2026, 21:04:05");
  assert.equal(B.formatBackupLocal("", "UTC"), "—");
  assert.equal(B.formatBackupLocal("not a date", "UTC"), "not a date");
  assert.equal(B.formatBackupLocal("2026-01-02T03:04:05Z", "No/Zone"), "2026-01-02T03:04:05Z");
});

test("backup status labels map ok, error and unknown", () => {
  assert.equal(B.backupStatusKey("ok"), "backup.status.ok");
  assert.equal(B.backupStatusKey("error"), "backup.status.error");
  assert.equal(B.backupStatusKey(""), "backup.status.never");
  assert.equal(B.backupStatusKey("weird"), "backup.status.never");
  assert.equal(B.backupStatusKey(null), "backup.status.never");
});

test("backup translation tables keep ES and EN key parity", () => {
  const enKeys = Object.keys(backupEn).sort();
  const esKeys = Object.keys(backupEs).sort();
  assert.deepEqual(esKeys, enKeys);
  for (const key of enKeys) {
    assert.equal(typeof backupEn[key], "string", "en missing " + key);
    assert.ok(backupEn[key].length > 0, "en empty " + key);
    assert.equal(typeof backupEs[key], "string", "es missing " + key);
    assert.ok(backupEs[key].length > 0, "es empty " + key);
  }
  for (const key of [
    "backup.title",
    "backup.passphraseMissing",
    "backup.passphraseOk",
    "backup.weekday.0",
    "backup.weekday.6",
    "backup.err.destinationRequired",
    "backup.err.retention",
    "backup.runNow",
    "backup.runDone",
    "backup.status.ok",
  ]) {
    assert.equal(typeof backupEn[key], "string", "en missing " + key);
    assert.equal(typeof backupEs[key], "string", "es missing " + key);
  }
  assert.equal(backupEs["backup.title"], "Copias de seguridad");
  assert.equal(backupEn["backup.title"], "Backups");
  assert.equal(backupEs["backup.weekday.0"], "domingo");
  assert.equal(backupEn["backup.weekday.0"], "Sunday");
  assert.ok(backupEs["backup.passphraseMissing"].includes("CONTROLD_BACKUP_PASSPHRASE"));
  assert.ok(backupEn["backup.passphraseMissing"].includes("CONTROLD_BACKUP_PASSPHRASE"));
});
