import test from "node:test";
import assert from "node:assert/strict";

// A host zone far from every report zone used here. node --test runs each file
// in its own process, so this does not leak into other tests.
process.env.TZ = "Asia/Kolkata";

// i18n.svelte.js holds reactive state.
globalThis.$state = (value) => value;
const { bucketFullLabel, bucketTickLabel, isoToZoneInput, knownZone, zoneInputToISO } = await import(
  new URL("../src/lib/format.js", import.meta.url)
);
const { setLocale, t } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));

const HN = "America/Tegucigalpa";
const NY = "America/New_York";

test("the host zone differs from the report zones", () => {
  assert.equal(new Date("2024-05-01T00:00:00Z").getTimezoneOffset(), -330);
});

test("custom inputs show the instant in the report zone", () => {
  assert.equal(isoToZoneInput("2024-05-10T03:00:00Z", HN), "2024-05-09T21:00");
  // Changing the zone only re-displays the same instant.
  assert.equal(isoToZoneInput("2024-05-10T03:00:00Z", "UTC"), "2024-05-10T03:00");
  assert.equal(isoToZoneInput("2024-05-09T21:00:00-06:00", NY), "2024-05-09T23:00");
  assert.equal(isoToZoneInput("2024-05-10T06:00:00Z", HN), "2024-05-10T00:00");
  assert.equal(isoToZoneInput("", HN), "");
  assert.equal(isoToZoneInput("junk", HN), "");
});

test("typed custom values are read in the report zone", () => {
  assert.equal(zoneInputToISO("2024-05-09T21:00", HN), "2024-05-10T03:00:00Z");
  assert.equal(zoneInputToISO("2024-05-09T21:00:30", HN), "2024-05-10T03:00:30Z");
  assert.equal(zoneInputToISO("2024-05-09T21:00", "UTC"), "2024-05-09T21:00:00Z");
  assert.equal(zoneInputToISO("", HN), "");
  assert.equal(zoneInputToISO("junk", HN), "");
});

test("a time skipped by DST moves forward by the gap", () => {
  // New York jumps from 02:00 to 03:00 on 2024-03-10.
  assert.equal(zoneInputToISO("2024-03-10T01:59", NY), "2024-03-10T06:59:00Z");
  assert.equal(zoneInputToISO("2024-03-10T02:30", NY), "2024-03-10T07:30:00Z");
  assert.equal(zoneInputToISO("2024-03-10T03:00", NY), "2024-03-10T07:00:00Z");
});

test("a time repeated by DST means the first of the two", () => {
  // New York repeats 01:00-02:00 on 2024-11-03.
  assert.equal(zoneInputToISO("2024-11-03T01:30", NY), "2024-11-03T05:30:00Z");
  assert.equal(zoneInputToISO("2024-11-03T02:00", NY), "2024-11-03T07:00:00Z");
  // East of UTC too: Berlin repeats 02:00-03:00 on 2024-10-27.
  assert.equal(zoneInputToISO("2024-10-27T02:30", "Europe/Berlin"), "2024-10-27T00:30:00Z");
});

test("a zone the browser does not know reads and shows UTC", () => {
  assert.equal(knownZone(HN), HN);
  assert.equal(knownZone("No/Zone"), "UTC");
  assert.equal(isoToZoneInput("2024-05-10T03:00:00Z", "No/Zone"), "2024-05-10T03:00");
  assert.equal(zoneInputToISO("2024-05-10T03:00", "No/Zone"), "2024-05-10T03:00:00Z");
});

test("the zone of a report view is named in ES and EN", () => {
  setLocale("es");
  assert.equal(t("reports.zoneNote", { zone: HN }), "Horas en " + HN);
  setLocale("en");
  assert.equal(t("reports.zoneNote", { zone: HN }), "Times in " + HN);
});

// Buckets of the dashboard carry neither an end nor an offset. The expected
// strings are what the chart printed before the report zone support.
test("chart labels of buckets without end or offset are unchanged", () => {
  const start = "2024-05-01T23:00:00Z";
  setLocale("en");
  assert.equal(bucketFullLabel(start, 3600, undefined), "05/01/2024 23:00\u201300:00 UTC");
  assert.equal(bucketFullLabel(start, 86400, undefined), "05/01/2024");
  assert.equal(bucketFullLabel(start, 604800, undefined), "05/01/2024 \u2013 05/08/2024");
  assert.equal(bucketTickLabel(start, 3600, 24), "23:00");
  assert.equal(bucketTickLabel(start, 3600, 400), "05/01 23h");
  assert.equal(bucketTickLabel(start, 86400, 7), "May 1");
  setLocale("es");
  assert.equal(bucketFullLabel(start, 3600, undefined), "01/05/2024 23:00\u201300:00 UTC");
  assert.equal(bucketFullLabel(start, 604800, undefined), "01/05/2024 \u2013 08/05/2024");
  assert.equal(bucketTickLabel(start, 3600, 400), "1/5 23h");
  assert.equal(bucketTickLabel(start, 86400, 7), "1 may");
});
