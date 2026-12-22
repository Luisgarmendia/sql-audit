import test from "node:test";
import assert from "node:assert/strict";

const {
  LOG_LEVELS,
  LOG_PAGE_SIZES,
  DEFAULT_LOG_LIMIT,
  MAX_LOG_LIMIT,
  normalizeLevel,
  normalizeLogLimit,
  buildLogsQuery,
  parseLogItem,
  parseLogsResponse,
  mergeLogPages,
  lastLogCursor,
  applyLogPage,
} = await import(new URL("../src/lib/logs.js", import.meta.url));

test("level filter accepts only known levels, case-insensitively", () => {
  assert.deepEqual(LOG_LEVELS, ["error", "warn", "info", "debug", "trace"]);
  assert.equal(normalizeLevel(" ERROR "), "error");
  assert.equal(normalizeLevel("Warn"), "warn");
  assert.equal(normalizeLevel("bogus"), "");
  assert.equal(normalizeLevel(""), "");
  assert.equal(normalizeLevel(undefined), "");
  assert.equal(normalizeLevel(42), "");
});

test("page size defaults to 100 and clamps to the API range", () => {
  assert.equal(DEFAULT_LOG_LIMIT, 100);
  assert.equal(MAX_LOG_LIMIT, 500);
  assert.deepEqual(LOG_PAGE_SIZES, [50, 100, 200, 500]);
  assert.equal(normalizeLogLimit(undefined), 100);
  assert.equal(normalizeLogLimit(0), 100);
  assert.equal(normalizeLogLimit(-5), 100);
  assert.equal(normalizeLogLimit("abc"), 100);
  assert.equal(normalizeLogLimit("50"), 50);
  assert.equal(normalizeLogLimit(500), 500);
  assert.equal(normalizeLogLimit(9999), 500);
  assert.equal(normalizeLogLimit(12.9), 12);
});

test("query building omits empty filters and keeps the cursor opaque", () => {
  assert.equal(buildLogsQuery(), "/api/logs?limit=100");
  assert.equal(buildLogsQuery({}), "/api/logs?limit=100");
  assert.equal(
    buildLogsQuery({
      instanceId: " inst-1 ",
      level: "WARN",
      limit: 50,
      before: " 0000000000001-aaaaaaaaaaaa ",
    }),
    "/api/logs?instance_id=inst-1&level=warn&limit=50&before=0000000000001-aaaaaaaaaaaa"
  );
  assert.equal(buildLogsQuery({ level: "bogus", limit: 9999, before: "  " }), "/api/logs?limit=500");
  assert.equal(buildLogsQuery({ instanceId: "a&b" }), "/api/logs?instance_id=a%26b&limit=100");
});

test("parsing keeps every item field and normalizes the level", () => {
  assert.deepEqual(
    parseLogItem({
      id: "0000000000001-aaaaaaaaaaaa",
      instance_id: "inst-1",
      timestamp: "2025-01-02T03:04:05.678Z",
      timestamp_unix_ms: 1735787045678,
      level: "WARN",
      target: "agent::sync",
      message: "line one\nline two",
    }),
    {
      id: "0000000000001-aaaaaaaaaaaa",
      instance_id: "inst-1",
      timestamp: "2025-01-02T03:04:05.678Z",
      timestamp_unix_ms: 1735787045678,
      level: "warn",
      target: "agent::sync",
      message: "line one\nline two",
    }
  );
});

test("parsing tolerates missing or malformed fields", () => {
  const empty = {
    id: "",
    instance_id: "",
    timestamp: "",
    timestamp_unix_ms: null,
    level: "unknown",
    target: "",
    message: "",
  };
  assert.deepEqual(parseLogItem({}), empty);
  assert.deepEqual(parseLogItem(null), empty);
  assert.deepEqual(parseLogItem("nope"), empty);

  assert.equal(parseLogItem({ timestamp_unix_ms: 1000 }).timestamp, new Date(1000).toISOString());
  assert.equal(parseLogItem({ timestamp_unix_ms: "1000" }).timestamp_unix_ms, 1000);
  assert.equal(parseLogItem({ timestamp: "2025-01-02T03:04:05Z" }).timestamp_unix_ms, Date.parse("2025-01-02T03:04:05Z"));
  assert.equal(parseLogItem({ timestamp: "not a date" }).timestamp, "not a date");
  assert.equal(parseLogItem({ timestamp: "not a date" }).timestamp_unix_ms, null);
  assert.equal(parseLogItem({ level: "CUSTOM" }).level, "custom");
  assert.equal(parseLogItem({ message: 42 }).message, "42");
  assert.equal(parseLogItem({ target: null }).target, "");
});

test("response parsing tolerates missing items and total", () => {
  assert.deepEqual(parseLogsResponse(null), { items: [], total: 0 });
  assert.deepEqual(parseLogsResponse({ items: "nope", total: 5 }), { items: [], total: 5 });

  const parsed = parseLogsResponse({ items: [{ id: "a" }, null], total: 2 });
  assert.equal(parsed.items.length, 2);
  assert.equal(parsed.items[0].id, "a");
  assert.equal(parsed.items[1].level, "unknown");
  assert.equal(parsed.total, 2);

  assert.equal(parseLogsResponse({ items: [{ id: "a" }] }).total, 1);
  assert.equal(parseLogsResponse({ items: [], total: -3 }).total, 0);
});

test("merging pages keeps one line per id, newest first", () => {
  const older = [
    { id: "0000000000002-bbbbbbbbbbbb", timestamp_unix_ms: 2000 },
    { id: "0000000000001-aaaaaaaaaaaa", timestamp_unix_ms: 1000 },
  ];
  const newer = [
    { id: "0000000000004-dddddddddddd", timestamp_unix_ms: 4000 },
    { id: "0000000000002-bbbbbbbbbbbb", timestamp_unix_ms: 2000 },
  ];
  const ids = (rows) => rows.map((row) => row.id);

  assert.deepEqual(ids(mergeLogPages(older, newer)), [
    "0000000000004-dddddddddddd",
    "0000000000002-bbbbbbbbbbbb",
    "0000000000001-aaaaaaaaaaaa",
  ]);
  assert.deepEqual(ids(mergeLogPages(newer, older)), ids(mergeLogPages(older, newer)));
  assert.deepEqual(mergeLogPages([], newer), newer);
  assert.deepEqual(mergeLogPages(newer, []), newer);
  assert.deepEqual(mergeLogPages(null, undefined), []);

  const sameTime = [
    { id: "0000000000002-aaaaaaaaaaaa", timestamp_unix_ms: 2000 },
    { id: "0000000000002-bbbbbbbbbbbb", timestamp_unix_ms: 2000 },
  ];
  assert.deepEqual(ids(mergeLogPages([], sameTime)), [
    "0000000000002-bbbbbbbbbbbb",
    "0000000000002-aaaaaaaaaaaa",
  ]);

  const noId = [{ message: "kept" }];
  assert.deepEqual(mergeLogPages(noId, noId), noId);
});

test("cursor is the id of the last line that has one", () => {
  assert.equal(lastLogCursor([]), "");
  assert.equal(lastLogCursor(null), "");
  assert.equal(lastLogCursor([{ id: "a" }, { id: "b" }]), "b");
  assert.equal(lastLogCursor([{ id: "a" }, {}]), "a");
});

test("applying a page merges the cursor paging state and reports more", () => {
  const page1 = {
    items: [
      { id: "3", timestamp_unix_ms: 3000 },
      { id: "2", timestamp_unix_ms: 2000 },
    ],
    total: 4,
  };
  let state = applyLogPage({ items: [] }, page1, 2);
  assert.deepEqual(state.items.map((item) => item.id), ["3", "2"]);
  assert.equal(state.total, 4);
  assert.equal(state.hasMore, true);
  assert.equal(lastLogCursor(state.items), "2");

  const page2 = { items: [{ id: "1", timestamp_unix_ms: 1000 }], total: 4 };
  state = applyLogPage(state, page2, 2);
  assert.deepEqual(state.items.map((item) => item.id), ["3", "2", "1"]);
  assert.equal(state.hasMore, false, "a short page means there is nothing older");

  const refresh = {
    items: [
      { id: "4", timestamp_unix_ms: 4000 },
      { id: "3", timestamp_unix_ms: 3000 },
    ],
    total: 4,
  };
  state = applyLogPage(state, refresh, 2);
  assert.deepEqual(state.items.map((item) => item.id), ["4", "3", "2", "1"]);
  assert.equal(state.hasMore, false, "all matching lines are already loaded");
});
