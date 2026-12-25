import test from "node:test";
import assert from "node:assert/strict";

globalThis.$state = (value) => value;

const lib = new URL("../src/lib/", import.meta.url);
const { TIMELINE_LIMIT, buildTimelinePath, groupTimelineDays, timelineDayKey, validateTimelineFilters } =
  await import(new URL("timeline.js", lib));
const { DEFAULT_FILTERS, buildQuery, parseUrlState } = await import(new URL("url.js", lib));

const event = (id, occurred_at) => ({ id, occurred_at, action: "SELECT" });

test("timeline requires a principal or a client IP", () => {
  assert.equal(validateTimelineFilters({ principal: "", client_host: "" }), "timeline.needScope");
  assert.equal(validateTimelineFilters({ principal: "   ", client_host: "\t" }), "timeline.needScope");
  assert.equal(validateTimelineFilters({ principal: "alice", client_host: "" }), "");
  assert.equal(validateTimelineFilters({ principal: "", client_host: "1.2.3.4" }), "");
});

test("timeline path carries the scope, instance, range and paging", () => {
  const url = new URL(
    buildTimelinePath(
      { principal: "  alice  ", client_host: " 1.2.3.4 ", instance: "i1", range: "7d" },
      { limit: TIMELINE_LIMIT, offset: 400 }
    ),
    "http://x"
  );
  assert.equal(url.pathname, "/api/timeline");
  assert.equal(url.searchParams.get("principal"), "alice");
  assert.equal(url.searchParams.get("client_host"), "1.2.3.4");
  assert.equal(url.searchParams.get("instance"), "i1");
  assert.equal(url.searchParams.get("range"), "7d");
  assert.equal(url.searchParams.get("limit"), "200");
  assert.equal(url.searchParams.get("offset"), "400");

  const defaults = new URL(buildTimelinePath({ client_host: "1.2.3.4" }, {}), "http://x");
  assert.equal(defaults.searchParams.has("principal"), false);
  assert.equal(defaults.searchParams.get("range"), "24h");
  assert.equal(defaults.searchParams.get("limit"), String(TIMELINE_LIMIT));
  assert.equal(defaults.searchParams.get("offset"), "0");
});

test("timeline groups events by platform-zone day preserving chronological order", () => {
  const items = [
    event("e1", "2024-05-10T03:00:00Z"),
    event("e2", "2024-05-10T05:00:00Z"),
    event("e3", "2024-05-10T07:00:00Z"),
  ];
  assert.equal(timelineDayKey("2024-05-10T03:00:00Z", "America/Tegucigalpa"), "2024-05-09");
  assert.equal(timelineDayKey("2024-05-10T07:00:00Z", "America/Tegucigalpa"), "2024-05-10");
  const groups = groupTimelineDays(items, "America/Tegucigalpa");
  assert.deepEqual(
    groups.map((g) => [g.day, g.items.map((item) => item.id)]),
    [
      ["2024-05-09", ["e1", "e2"]],
      ["2024-05-10", ["e3"]],
    ]
  );
  assert.equal(timelineDayKey("not a date", "UTC"), "");
  assert.deepEqual(groupTimelineDays([], "UTC"), []);
});

test("timeline URL state defaults to 24h and roundtrips stable parameters", () => {
  assert.equal(parseUrlState("?view=timeline").filters.range, "24h");
  assert.equal(parseUrlState("?view=timeline&range=15m").filters.range, "24h");
  assert.equal(parseUrlState("?view=timeline&range=all").filters.range, "all");

  const filters = {
    ...DEFAULT_FILTERS,
    range: "7d",
    principal: "alice",
    client_host: "1.2.3.4",
    instance: "i1",
  };
  const query = buildQuery({ view: "timeline", filters, page: 2 });
  const parsed = parseUrlState(query);
  assert.equal(parsed.view, "timeline");
  assert.equal(parsed.page, 2);
  assert.equal(parsed.filters.range, "7d");
  assert.equal(parsed.filters.principal, "alice");
  assert.equal(parsed.filters.client_host, "1.2.3.4");
  assert.equal(parsed.filters.instance, "i1");
  assert.equal(buildQuery({ view: parsed.view, filters: parsed.filters, page: parsed.page }), query);

  const all = buildQuery({ view: "timeline", filters: { ...DEFAULT_FILTERS, range: "all" }, page: 1 });
  assert.match(all, /range=all/);
  assert.equal(parseUrlState(all).filters.range, "all");
});
