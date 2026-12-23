import test from "node:test";
import assert from "node:assert/strict";

const A = await import(new URL("../src/lib/archive.js", import.meta.url));

test("archive settings form validates destination only when enabled", () => {
  assert.deepEqual(A.validateArchiveForm({ enabled: false, destination: "" }), { ok: true });
  assert.deepEqual(A.validateArchiveForm({ enabled: true, destination: "  " }), { ok: false, error: "required" });
  assert.deepEqual(A.validateArchiveForm({ enabled: true, destination: "relative/dir" }), { ok: false, error: "absolute" });
  for (const dest of ["D:\\archive", "d:/archive", "\\\\srv\\share\\audit", "/var/archive"]) {
    assert.deepEqual(A.validateArchiveForm({ enabled: true, destination: dest }), { ok: true }, dest);
  }
});

test("archive key status reflects key_error", () => {
  assert.deepEqual(A.keyStatus({ enabled: true, destination: "D:\\a" }), { ok: true, error: "" });
  assert.deepEqual(A.keyStatus({ key_error: "wrong master key" }), { ok: false, error: "wrong master key" });
  assert.deepEqual(A.keyStatus(null), { ok: true, error: "" });
});

const days = {
  items: [
    { day: "2026-01-02", segment: 1, rows: 3, bytes: 2048, status: "archived", reason: "", verified_at: null, path: "D:\\a\\2026-01-02.late-1.jsonl.gz" },
    { day: "2026-01-02", segment: 0, rows: 10, bytes: 1048576, status: "failed", reason: "hash mismatch", verified_at: "2026-01-03T00:00:00Z", path: "D:\\a\\2026-01-02.jsonl.gz" },
    { day: "2026-01-01", segment: 0, rows: 5, bytes: 100, status: "verified", reason: "", verified_at: "2026-01-02T00:00:00Z", path: "D:\\a\\2026-01-01.jsonl.gz" },
    { day: "2026-01-01", segment: 0, rows: 0, bytes: 0, status: "weird", reason: 7, verified_at: "", path: null },
  ],
  total: 9,
  limit: 50,
  offset: 0,
};

test("archive day list maps statuses, late segments and tolerates bad fields", () => {
  const out = A.mapArchiveDays(days);
  assert.equal(out.total, 9);
  assert.equal(out.rows.length, 4);
  assert.deepEqual(out.rows[0], {
    id: "2026-01-02#1",
    day: "2026-01-02",
    segment: 1,
    late: true,
    rows: 3,
    bytes: 2048,
    status: "archived",
    reason: "",
    verifiedAt: null,
    path: "D:\\a\\2026-01-02.late-1.jsonl.gz",
  });
  assert.equal(out.rows[1].status, "failed");
  assert.equal(out.rows[1].reason, "hash mismatch");
  assert.equal(out.rows[1].late, false);
  assert.equal(out.rows[2].verifiedAt, "2026-01-02T00:00:00Z");
  assert.equal(out.rows[3].status, "unknown");
  assert.equal(out.rows[3].reason, "");
  assert.equal(out.rows[3].verifiedAt, null);
  assert.equal(out.rows[3].path, "");
  assert.deepEqual(A.mapArchiveDays(null), { rows: [], total: 0 });
  assert.deepEqual(A.mapArchiveDays({ items: "x", total: "y" }), { rows: [], total: 0 });
});

test("archive paths encode the day and the pagination", () => {
  assert.equal(A.archiveDaysPath({ limit: 50, offset: 100 }), "/api/archive/days?limit=50&offset=100");
  assert.equal(A.archiveDaysPath({}), "/api/archive/days?limit=50&offset=0");
  assert.equal(A.archiveDaysPath({ limit: 9999, offset: -4 }), "/api/archive/days?limit=500&offset=0");
  assert.equal(A.archiveVerifyPath("2026-01-02"), "/api/archive/days/2026-01-02/verify");
});

test("verify result maps per-file outcome and overall ok", () => {
  const res = {
    day: "2026-01-02",
    ok: false,
    files: [
      { day: "2026-01-02", segment: 0, rows: 10, bytes: 5, status: "failed", reason: "x", path: "p0", ok: false, error: "sha256 mismatch" },
      { day: "2026-01-02", segment: 1, rows: 3, bytes: 6, status: "verified", reason: "", path: "p1", ok: true, error: "" },
    ],
  };
  const out = A.mapVerifyResult(res);
  assert.equal(out.ok, false);
  assert.equal(out.day, "2026-01-02");
  assert.equal(out.failed, 1);
  assert.deepEqual(out.files.map((f) => [f.segment, f.late, f.ok, f.error]), [
    [0, false, false, "sha256 mismatch"],
    [1, true, true, ""],
  ]);
  const good = A.mapVerifyResult({ day: "d", ok: true, files: [{ segment: 0, ok: true }] });
  assert.equal(good.ok, true);
  assert.equal(good.failed, 0);
  // ok must not be trusted when a file failed
  assert.equal(A.mapVerifyResult({ day: "d", ok: true, files: [{ segment: 0, ok: false, error: "e" }] }).ok, false);
  assert.deepEqual(A.mapVerifyResult(null), { day: "", ok: false, failed: 0, files: [] });
});

test("consult range allows at most 31 inclusive days in order", () => {
  assert.deepEqual(A.validateConsultRange("2026-01-01", "2026-01-31"), { ok: true, days: 31 });
  assert.deepEqual(A.validateConsultRange("2026-01-05", "2026-01-05"), { ok: true, days: 1 });
  assert.deepEqual(A.validateConsultRange("2026-01-01", "2026-02-01"), { ok: false, error: "tooLong" });
  assert.deepEqual(A.validateConsultRange("2026-01-05", "2026-01-04"), { ok: false, error: "reversed" });
  assert.deepEqual(A.validateConsultRange("", "2026-01-04"), { ok: false, error: "required" });
  assert.deepEqual(A.validateConsultRange("2026-01-01", ""), { ok: false, error: "required" });
  assert.deepEqual(A.validateConsultRange("2026-1-1", "2026-01-04"), { ok: false, error: "invalid" });
  assert.deepEqual(A.validateConsultRange("2026-02-30", "2026-03-01"), { ok: false, error: "invalid" });
  assert.deepEqual(A.validateConsultRange("2024-02-28", "2024-03-01"), { ok: true, days: 3 });
});

test("consult session state and URLs", () => {
  const resp = {
    session: "ab12/cd",
    archived: true,
    from_day: "2026-01-01",
    to_day: "2026-01-03",
    rows: 42,
    units: [{ day: "2026-01-01", segment: 0, rows: 40 }, { day: "2026-01-02", segment: 1, rows: 2 }],
    expires_at: "2026-01-09T10:30:00Z",
    idle_timeout_seconds: 1800,
  };
  assert.deepEqual(A.consultSession(resp), {
    session: "ab12/cd",
    fromDay: "2026-01-01",
    toDay: "2026-01-03",
    rows: 42,
    units: 2,
    expiresAt: "2026-01-09T10:30:00Z",
  });
  assert.equal(A.consultSession({ rows: 1 }), null);
  assert.equal(A.consultSession(null), null);
  assert.equal(A.consultEventsBase("ab12/cd"), "/api/archive/consult/ab12%2Fcd/events");
  assert.equal(A.consultSessionPath("ab12/cd"), "/api/archive/consult/ab12%2Fcd");
  assert.equal(A.isSessionGone({ status: 404 }), true);
  assert.equal(A.isSessionGone({ status: 500 }), false);
  assert.equal(A.isSessionGone(null), false);
});

test("public key download name is stable", () => {
  assert.match(A.PUBLIC_KEY_FILENAME, /^sqlaudit-archive-public-key\.[a-z]+$/);
});

test("verify result treats never-exported units as skipped, not failed", () => {
  const out = A.mapVerifyResult({
    day: "2026-01-02",
    ok: true,
    files: [
      { day: "2026-01-02", segment: 0, rows: 0, path: "", status: "failed", reason: "export failed", ok: false, skipped: "not exported" },
      { day: "2026-01-02", segment: 1, rows: 3, path: "p", status: "verified", ok: true },
    ],
  });
  assert.equal(out.ok, true);
  assert.equal(out.failed, 0);
  assert.deepEqual(out.files.map((f) => [f.segment, f.skipped, f.ok]), [
    [0, "not exported", false],
    [1, "", true],
  ]);
  assert.equal(A.mapVerifyResult({ day: "d", ok: false, files: [{ segment: 0, skipped: "not exported" }] }).ok, false);
});
