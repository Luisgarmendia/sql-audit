import test from "node:test";
import assert from "node:assert/strict";

// Prove the helpers use the passed zone and not the host zone.
process.env.TZ = "Asia/Kolkata";
// format.js pulls in i18n and the platform zone stores.
globalThis.$state = (value) => value;

const {
  MAINTENANCE_NOTE_MAX,
  maintenanceWindowsPath,
  maintenanceWindowPath,
  windowState,
  windowFormFrom,
  maintenanceWindowPayload,
} = await import(new URL("../src/lib/maintenanceWindows.js", import.meta.url));

const HN = "America/Tegucigalpa";
const NY = "America/New_York";
const UTC = "UTC";

test("maintenance paths and note limit match the API", () => {
  assert.equal(MAINTENANCE_NOTE_MAX, 2000);
  assert.equal(maintenanceWindowsPath(), "/api/maintenance-windows");
  assert.equal(maintenanceWindowPath("w/1"), "/api/maintenance-windows/w%2F1");
});

test("window state is half-open [starts_at, ends_at) with active, upcoming and past", () => {
  const win = { starts_at: "2026-05-01T10:00:00Z", ends_at: "2026-05-01T12:00:00Z", active: false };
  assert.equal(windowState(win, Date.parse("2026-05-01T09:59:59Z")), "upcoming");
  assert.equal(windowState(win, Date.parse("2026-05-01T10:00:00Z")), "active");
  assert.equal(windowState(win, Date.parse("2026-05-01T11:59:59Z")), "active");
  assert.equal(windowState(win, Date.parse("2026-05-01T12:00:00Z")), "past");
  assert.equal(windowState({ starts_at: "bad", ends_at: "bad", active: true }, 0), "active");
});

test("a stored window displays its instants in the platform zone for editing", () => {
  const win = {
    id: "w1",
    instance_id: "i1",
    starts_at: "2026-05-01T16:00:00Z",
    ends_at: "2026-05-01T17:30:00Z",
    note: "Ventana",
  };
  assert.deepEqual(windowFormFrom(win, HN), {
    instance_id: "i1",
    starts_local: "2026-05-01T10:00",
    ends_local: "2026-05-01T11:30",
    note: "Ventana",
  });
  assert.deepEqual(windowFormFrom({ instance_id: null, starts_at: "2026-03-08T06:30:00Z", ends_at: "2026-03-08T07:30:00Z" }, NY), {
    instance_id: "",
    starts_local: "2026-03-08T01:30",
    ends_local: "2026-03-08T03:30",
    note: "",
  });
});

test("datetime-local values are interpreted in the platform zone and converted to RFC3339 UTC, including DST", () => {
  // Tegucigalpa is UTC-6 all year.
  assert.deepEqual(
    maintenanceWindowPayload(
      { instance_id: "", starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:30", note: " Ventana " },
      HN
    ),
    {
      ok: true,
      errors: {},
      body: {
        instance_id: null,
        starts_at: "2026-05-01T16:00:00Z",
        ends_at: "2026-05-01T17:30:00Z",
        note: "Ventana",
      },
    }
  );
  // New York spring forward on 2026-03-08: 01:30 is EST (-5), 03:30 is EDT (-4).
  const dst = maintenanceWindowPayload(
    { instance_id: "i1", starts_local: "2026-03-08T01:30", ends_local: "2026-03-08T03:30", note: "" },
    NY
  );
  assert.equal(dst.ok, true);
  assert.deepEqual(dst.body, {
    instance_id: "i1",
    starts_at: "2026-03-08T06:30:00Z",
    ends_at: "2026-03-08T07:30:00Z",
    note: "",
  });
  // New York fall back on 2026-11-01: repeated 01:30 means the first (EDT -4).
  assert.equal(
    maintenanceWindowPayload(
      { instance_id: "", starts_local: "2026-11-01T01:30", ends_local: "2026-11-01T02:30" },
      NY
    ).body.starts_at,
    "2026-11-01T05:30:00Z"
  );
  const utc = maintenanceWindowPayload(
    { instance_id: "", starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:00" },
    UTC
  );
  assert.equal(utc.body.starts_at, "2026-05-01T10:00:00Z");
  assert.equal(utc.body.instance_id, null);
});

test("maintenance validation requires both bounds, ends after starts and a bounded note", () => {
  const base = { instance_id: "", starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:00", note: "" };
  assert.equal(maintenanceWindowPayload({ ...base, starts_local: "" }, HN).errors.starts_local, "maintenance.err.startRequired");
  assert.equal(maintenanceWindowPayload({ ...base, ends_local: "" }, HN).errors.ends_local, "maintenance.err.endRequired");
  assert.equal(maintenanceWindowPayload({ ...base, ends_local: "junk" }, HN).errors.ends_local, "maintenance.err.endInvalid");
  assert.equal(maintenanceWindowPayload({ ...base, starts_local: "2026-05-01T11:00", ends_local: "2026-05-01T11:00" }, HN).errors.ends_local, "maintenance.err.order");
  assert.equal(maintenanceWindowPayload({ ...base, starts_local: "2026-05-01T12:00", ends_local: "2026-05-01T11:00" }, HN).errors.ends_local, "maintenance.err.order");
  assert.equal(maintenanceWindowPayload({ ...base, note: "x".repeat(2001) }, HN).errors.note, "maintenance.err.noteLong");
  assert.equal(maintenanceWindowPayload({ ...base, note: "x".repeat(2000) }, HN).ok, true);
  assert.equal(
    maintenanceWindowPayload({ ...base, starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:00" }, HN).ok,
    true
  );
});
