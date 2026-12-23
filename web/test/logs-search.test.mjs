import test from "node:test";
import assert from "node:assert/strict";

const { buildLogsQuery, highlightParts, searchIgnored, MAX_LOG_SEARCH } = await import(
  new URL("../src/lib/logs.js", import.meta.url)
);

test("search is trimmed, encoded and combined with the other filters", () => {
  assert.equal(
    buildLogsQuery({ instanceId: "i1", level: "error", search: "  100% _x\\ ", limit: 50, before: "c" }),
    "/api/logs?instance_id=i1&level=error&q=100%25+_x%5C&limit=50&before=c"
  );
  assert.equal(buildLogsQuery({ search: "   " }), "/api/logs?limit=100");
  assert.equal(MAX_LOG_SEARCH, 200);
});

test("a server that does not echo the search ignored it", () => {
  assert.equal(searchIgnored({ items: [], total: 3 }, "boom"), true);
  assert.equal(searchIgnored({ items: [], total: 0, q: "boom" }, " boom "), false);
  assert.equal(searchIgnored({ items: [] }, "  "), false);
});

test("highlighting marks every literal match, ignoring case", () => {
  const marked = (text, query) =>
    highlightParts(text, query).map((part) => (part.match ? "[" + part.text + "]" : part.text)).join("");
  assert.equal(marked("Boom then BOOM", "boom"), "[Boom] then [BOOM]");
  assert.equal(marked("CONEXIÓN perdida", " conexión "), "[CONEXIÓN] perdida");
  assert.equal(marked("usage 100% (a.b)", "100% (a."), "usage [100% (a.]b)");
  assert.equal(marked("İstanbul 😀 x", "x"), "İstanbul 😀 [x]");
  assert.equal(marked("plain", ""), "plain");
  assert.equal(marked("plain", "zzz"), "plain");
  assert.deepEqual(highlightParts("", "a"), []);
});
