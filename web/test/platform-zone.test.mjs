import test from "node:test";
import assert from "node:assert/strict";

// A host zone far from every platform zone used here. node --test runs each
// file in its own process, so this does not leak into other tests.
process.env.TZ = "Asia/Kolkata";

// i18n, auth and the platform zone hold reactive state.
globalThis.$state = (value) => value;
const load = (path) => import(new URL(path, import.meta.url));
const { filterZones, loadPlatformZone, offsetLabel, platformZone, savePlatformZone } = await load(
  "../src/lib/platformZone.svelte.js"
);
const format = await load("../src/lib/format.js");
const { reportZone, reportPath } = await load("../src/lib/reports.js");
const { setLocale, t } = await load("../src/lib/i18n.svelte.js");

const HN = "America/Tegucigalpa";
const NY = "America/New_York";

function reply(status, body) {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
}

// Each call takes the next queued answer; requests are recorded.
let answers = [];
let requests = [];
globalThis.fetch = async (path, init) => {
  requests.push({ path, method: init.method, body: init.body });
  return answers.shift();
};

function use(zone) {
  platformZone.zone = zone;
  platformZone.status = zone ? "ready" : "unsupported";
}

test("the host zone differs from the platform zones", () => {
  assert.equal(new Date("2024-05-01T00:00:00Z").getTimezoneOffset(), -330);
});

test("the platform zone is read from the server", async () => {
  requests = [];
  platformZone.zone = "";
  platformZone.status = "loading";
  answers = [reply(200, { timezone: HN, periods: [] })];
  await loadPlatformZone();
  assert.deepEqual({ ...platformZone }, { zone: HN, status: "ready" });
  assert.equal(requests[0].path, "/api/settings/timezone");
  assert.equal(requests[0].method, "GET");

  // A later refresh picks up a change; a failed one keeps what is known.
  answers = [reply(200, { timezone: NY })];
  await loadPlatformZone();
  assert.equal(platformZone.zone, NY);
  answers = [reply(500, { error: "boom" })];
  await loadPlatformZone();
  assert.deepEqual({ ...platformZone }, { zone: NY, status: "ready" });
});

test("an older server or a failed first read leaves no zone", async () => {
  platformZone.zone = "";
  platformZone.status = "loading";
  answers = [reply(500, { error: "boom" })];
  await loadPlatformZone();
  assert.deepEqual({ ...platformZone }, { zone: "", status: "unknown" });
  answers = [reply(404, { error: "not found" })];
  await loadPlatformZone();
  assert.deepEqual({ ...platformZone }, { zone: "", status: "unsupported" });
});

test("saving stores the zone, and a rejected or stale answer does not", async () => {
  use(HN);
  requests = [];
  answers = [reply(200, { timezone: NY })];
  await savePlatformZone(NY);
  assert.deepEqual(requests[0], { path: "/api/settings/timezone", method: "PUT", body: '{"timezone":"' + NY + '"}' });
  assert.equal(platformZone.zone, NY);

  answers = [reply(400, { error: "timezone must be a valid IANA time zone" })];
  await assert.rejects(savePlatformZone("No/Zone"), { message: "timezone must be a valid IANA time zone" });
  assert.equal(platformZone.zone, NY);

  // A refresh sent before the save must not bring the old zone back.
  let release;
  const slow = new Promise((resolve) => (release = resolve));
  answers = [slow, reply(200, { timezone: HN })];
  const refresh = loadPlatformZone();
  await savePlatformZone(HN);
  release(reply(200, { timezone: NY }));
  await refresh;
  assert.equal(platformZone.zone, HN);
});

test("times are shown in the platform zone, not the browser's", () => {
  setLocale("en");
  use(HN);
  const at = "2024-05-10T03:00:05.123Z";
  assert.equal(format.fmtDateTime(at), "05/09/2024, 21:00:05");
  assert.equal(format.fmtClock(at), "21:00:05");
  assert.equal(format.fmtExact(at), "05/09/2024, 21:00:05 (" + HN + ")");
  // A change of zone applies to the next render, with DST.
  use(NY);
  assert.equal(format.fmtClock("2024-03-10T06:59:00Z"), "01:59:00");
  assert.equal(format.fmtClock("2024-03-10T07:00:00Z"), "03:00:00");
  assert.equal(format.fmtDateTime("2024-01-10T03:00:00Z"), "01/09/2024, 22:00:00");
  assert.equal(format.fmtDateTime(""), "\u2014");
  assert.equal(format.fmtExact("junk"), "junk");
  assert.equal(format.fmtClock(""), "\u2014");
});

test("a relative time older than a month is dated in the platform zone", () => {
  setLocale("en");
  use(HN);
  const now = Date.parse("2024-07-01T00:00:00Z");
  assert.equal(format.fmtRelative("2024-05-10T03:00:00Z", now), "May 9, 2024");
  assert.equal(format.fmtRelative("2024-06-30T23:55:00Z", now), "5m ago");
});

test("without the setting times read as before", () => {
  setLocale("en");
  use("");
  const at = "2024-05-10T03:00:05Z";
  assert.equal(format.fmtDateTime(at), "05/10/2024, 03:00:05 UTC");
  assert.equal(format.fmtDateTime(at, format.fmtIso), "2024-05-10T03:00:05.000Z");
  assert.equal(format.fmtExact(at), "2024-05-10T03:00:05.000Z");
  assert.equal(format.fmtClock(at), "03:00:05");
  assert.equal(format.isoToInput(at), "2024-05-10T08:30");
  assert.equal(format.inputToISO("2024-05-10T08:30"), "2024-05-10T03:00:00Z");
});

test("after a failed first read every time is UTC, inputs included", () => {
  setLocale("en");
  platformZone.zone = "";
  platformZone.status = "unknown";
  assert.equal(format.displayZone(), "UTC");
  assert.equal(format.fmtClock("2024-05-10T03:00:05Z"), "03:00:05");
  assert.equal(format.inputToISO("2024-05-10T08:30"), "2024-05-10T08:30:00Z");
});

test("date inputs are read in the platform zone", () => {
  use(HN);
  assert.equal(format.isoToInput("2024-05-10T03:00:00Z"), "2024-05-09T21:00");
  assert.equal(format.inputToISO("2024-05-09T21:00"), "2024-05-10T03:00:00Z");
  use(NY);
  assert.equal(format.inputToISO("2024-03-10T02:30"), "2024-03-10T07:30:00Z");
  assert.equal(format.inputToISO(""), "");
});

test("dashboard buckets are labelled in the given zone", () => {
  setLocale("en");
  const hour = "2024-05-02T03:00:00Z";
  assert.equal(format.bucketTickLabel(hour, 3600, 24, HN), "21:00");
  assert.equal(format.bucketTickLabel(hour, 3600, 400, HN), "05/01 21h");
  assert.equal(format.bucketFullLabel(hour, 3600, undefined, HN), "05/01/2024 21:00\u201322:00");
  // A UTC day bucket is named after the local day holding most of it, and its
  // label states the local bounds.
  const day = "2024-05-02T00:00:00Z";
  assert.equal(format.bucketTickLabel(day, 86400, 7, HN), "May 2");
  assert.equal(format.bucketFullLabel(day, 86400, undefined, HN), "05/01/2024 18:00 \u2013 05/02/2024 18:00");
  assert.equal(format.bucketFullLabel(day, 86400, undefined, "UTC"), "05/02/2024");
});

// Buckets as the server sends them: UTC, end exclusive, bucket_seconds nominal.
const SPRING_DAY = { t: "2024-03-10T05:00:00Z", end: "2024-03-11T04:00:00Z" }; // 23 h
const AUTUMN_DAY = { t: "2024-11-03T04:00:00Z", end: "2024-11-04T05:00:00Z" }; // 25 h
const SPRING_SLOT = { t: "2024-03-10T05:00:00Z", end: "2024-03-10T10:00:00Z" }; // 00-06 local, 5 h

test("the drill-down window of a bucket ends where the server says", () => {
  for (const [bucket, seconds] of [[SPRING_DAY, 86400], [AUTUMN_DAY, 86400], [SPRING_SLOT, 21600]]) {
    assert.deepEqual(format.bucketBounds(bucket, seconds), { from: bucket.t, to: bucket.end });
  }
  // An older server sends no end.
  assert.deepEqual(format.bucketBounds({ t: SPRING_DAY.t }, 86400), {
    from: "2024-03-10T05:00:00Z",
    to: "2024-03-11T05:00:00Z",
  });
});

test("bucket labels follow the real end and the local day across DST", () => {
  setLocale("en");
  const full = (bucket, seconds, zone = NY) => format.bucketFullLabel(bucket.t, seconds, bucket.end, zone);
  assert.equal(full(SPRING_DAY, 86400), "03/10/2024");
  assert.equal(full(AUTUMN_DAY, 86400), "11/03/2024");
  assert.equal(full(SPRING_SLOT, 21600), "03/10/2024 00:00\u201306:00");
  // Midnight is skipped there, so the day starts at 01:00.
  const skipped = { t: "2024-09-08T04:00:00Z", end: "2024-09-09T03:00:00Z" };
  assert.equal(full(skipped, 86400, "America/Santiago"), "09/08/2024");
  // The last bucket of the all range can hold fewer days than the nominal width.
  const short = { t: "2024-03-09T05:00:00Z", end: "2024-03-11T04:00:00Z" };
  assert.equal(full(short, 3 * 86400), "03/09/2024 \u2013 03/10/2024");
  assert.equal(format.bucketTickLabel(SPRING_DAY.t, 86400, 30, NY), "Mar 10");
  assert.equal(format.bucketTickLabel(AUTUMN_DAY.t, 86400, 30, NY), "Nov 3");
  assert.equal(format.bucketTickLabel(SPRING_SLOT.t, 21600, 28, NY), "03/10 00h");
});

test("reports start from the setting and a URL zone wins", () => {
  assert.equal(reportZone("", NY), NY);
  assert.equal(reportZone("Europe/Madrid", NY), "Europe/Madrid");
  assert.equal(reportZone("", ""), HN);
  assert.match(reportPath("instance", {}, { range: "today", timezone: reportZone("", NY) }), /timezone=America%2FNew_York/);
});

test("the zone list is searched by any part of the name", () => {
  const list = [{ name: HN }, { name: NY }, { name: "Europe/Madrid" }];
  assert.deepEqual(filterZones(list, "new yo"), [{ name: NY }]);
  assert.deepEqual(filterZones(list, "AMERICA/"), [{ name: HN }, { name: NY }]);
  assert.deepEqual(filterZones(list, ""), list);
  assert.deepEqual(filterZones(list, "zzz"), []);
  assert.equal(offsetLabel(-21600), "UTC-06:00");
  assert.equal(offsetLabel(19800), "UTC+05:30");
  assert.equal(offsetLabel(0), "UTC+00:00");
});

test("the zone section has ES and EN strings", () => {
  for (const key of ["title", "help", "search", "list", "now", "saved", "saveFailed", "loadFailed", "noMatches"]) {
    setLocale("es");
    const es = t("zone." + key);
    setLocale("en");
    assert.notEqual(t("zone." + key), "zone." + key);
    assert.notEqual(es, t("zone." + key), key);
  }
});
