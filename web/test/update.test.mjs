import test from "node:test";
import assert from "node:assert/strict";

const {
  fallbackInstallerFilename,
  parseContentDispositionFilename,
  showInstallerButton,
  updateDownloadErrorKey,
} = await import(new URL("../src/lib/update.js", import.meta.url));

test("installer filename comes from a quoted Content-Disposition", () => {
  assert.equal(
    parseContentDispositionFilename('attachment; filename="sqlaudit-platform-setup-0.1.22.exe"'),
    "sqlaudit-platform-setup-0.1.22.exe"
  );
  assert.equal(
    parseContentDispositionFilename('ATTACHMENT; FILENAME="SQL Audit Setup.exe"; size=42'),
    "SQL Audit Setup.exe"
  );
  assert.equal(
    parseContentDispositionFilename("attachment; filename='single.exe'"),
    "single.exe"
  );
});

test("installer filename comes from an unquoted Content-Disposition", () => {
  assert.equal(
    parseContentDispositionFilename("attachment; filename=sqlaudit-platform-setup-0.1.22.exe"),
    "sqlaudit-platform-setup-0.1.22.exe"
  );
  assert.equal(
    parseContentDispositionFilename("attachment;filename =  spaced.exe ; foo=bar"),
    "spaced.exe"
  );
});

test("a missing or unusable Content-Disposition uses the fallback", () => {
  const fallback = "sqlaudit-platform-setup-0.1.22.exe";
  for (const header of ["", "attachment", "inline; size=10", null, undefined, 42]) {
    assert.equal(parseContentDispositionFilename(header, fallback), fallback);
  }
  assert.equal(parseContentDispositionFilename("attachment"), "");
});

test("the extended filename* parameter wins and is percent-decoded", () => {
  assert.equal(
    parseContentDispositionFilename(
      "attachment; filename=\"old.exe\"; filename*=UTF-8''sqlaudit%20setup%2B1.exe"
    ),
    "sqlaudit setup+1.exe"
  );
  assert.equal(
    parseContentDispositionFilename('attachment; filename*=UTF-8\'\'%E2%9C%93.exe'),
    "✓.exe"
  );
  // Malformed percent-encoding must not lose the readable plain filename.
  assert.equal(
    parseContentDispositionFilename('attachment; filename="plain.exe"; filename*=UTF-8\'\'%zz.exe'),
    "plain.exe"
  );
});

test("the fallback installer name mirrors the release artifact", () => {
  assert.equal(fallbackInstallerFilename("0.1.22"), "sqlaudit-platform-setup-0.1.22.exe");
  assert.equal(fallbackInstallerFilename(" v0.1.22 "), "sqlaudit-platform-setup-v0.1.22.exe");
  assert.equal(fallbackInstallerFilename(""), "sqlaudit-platform-setup-latest.exe");
  assert.equal(fallbackInstallerFilename(null), "sqlaudit-platform-setup-latest.exe");
});

test("download failures map to localized error keys", () => {
  assert.equal(updateDownloadErrorKey({ status: 401 }), "update.errorSession");
  assert.equal(updateDownloadErrorKey({ status: 403 }), "update.errorForbidden");
  assert.equal(updateDownloadErrorKey({ status: 404 }), "update.errorUnavailable");
  assert.equal(updateDownloadErrorKey({ status: 409 }), "update.errorNoUpdate");
  assert.equal(updateDownloadErrorKey({ status: 502 }), "update.errorUpstream");
  assert.equal(updateDownloadErrorKey({ status: 500 }), "update.errorStatus");
  assert.equal(updateDownloadErrorKey(new TypeError("Failed to fetch")), "update.errorNetwork");
  assert.equal(updateDownloadErrorKey(new Error("boom")), "update.errorDownload");
  assert.equal(updateDownloadErrorKey(null), "update.errorDownload");
});

test("the installer action is visible only to admins with an available update", () => {
  const available = { update_available: true, latest_version: "0.1.22" };
  const current = { update_available: false, latest_version: "0.1.21" };

  assert.equal(showInstallerButton("admin", available), true);
  assert.equal(showInstallerButton("admin", current), false);
  assert.equal(showInstallerButton("admin", null), false);
  assert.equal(showInstallerButton("viewer", available), false);
  assert.equal(showInstallerButton("viewer", current), false);
  assert.equal(showInstallerButton(true, available), true);
  assert.equal(showInstallerButton(false, available), false);
});

const { checkUpdateStatus } = await import(new URL("../src/lib/update.js", import.meta.url));

test("update check posts to /api/update/check and returns the fresh status", async () => {
  const calls = [];
  const status = await checkUpdateStatus(async (path, opts) => {
    calls.push([path, opts?.method ?? "GET"]);
    return { latest_version: "0.1.30" };
  });
  assert.deepEqual(calls, [["/api/update/check", "POST"]]);
  assert.equal(status.latest_version, "0.1.30");
});

test("update check falls back to the cached GET for a viewer (403)", async () => {
  const calls = [];
  const status = await checkUpdateStatus(async (path, opts) => {
    calls.push([path, opts?.method ?? "GET"]);
    if (opts?.method === "POST") throw Object.assign(new Error("forbidden"), { status: 403 });
    return { latest_version: "0.1.29" };
  });
  assert.deepEqual(calls, [["/api/update/check", "POST"], ["/api/update", "GET"]]);
  assert.equal(status.latest_version, "0.1.29");
});

test("update check does not fall back on other failures", async () => {
  let calls = 0;
  await assert.rejects(
    checkUpdateStatus(async () => {
      calls++;
      throw Object.assign(new Error("boom"), { status: 500 });
    }),
    /boom/
  );
  assert.equal(calls, 1);
});
