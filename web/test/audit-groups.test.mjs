import test from "node:test";
import assert from "node:assert/strict";

const {
  withGroupedMode,
  buildAuditEventsPath,
  childrenOf,
  childCount,
  hasGroupChildren,
  groupLinkWarning,
  findEventWithParent,
  findEventById,
  statementPreview,
  groupDetailInfo,
  parseScanCapped,
} = await import(new URL("../src/lib/auditGroups.js", import.meta.url));

test("scan_capped defaults to false and is true only when explicitly true", () => {
  assert.equal(parseScanCapped({ items: [], total: 0, scan_capped: true }), true);
  assert.equal(parseScanCapped({ items: [], total: 0, scan_capped: false }), false);
  assert.equal(parseScanCapped({ items: [], total: 0 }), false);
  assert.equal(parseScanCapped({ scan_capped: "true" }), false);
  assert.equal(parseScanCapped({ scan_capped: 1 }), false);
  assert.equal(parseScanCapped(null), false);
  assert.equal(parseScanCapped(undefined), false);
});

test("scan_capped absent responses stay compatible and true responses parse", () => {
  const withoutField = { items: [{ id: "e1" }], total: 1, limit: 50, offset: 0 };
  assert.equal("scan_capped" in withoutField, false);
  assert.equal(parseScanCapped(withoutField), false);
  assert.equal(parseScanCapped({ ...withoutField, scan_capped: true }), true);
});

test("audit events path defaults to grouped and switches to flat with grouped=0", () => {
  const grouped = new URL(buildAuditEventsPath("/api/events", { q: "drop", instance: "i1" }, { limit: 50, offset: 100 }), "http://x");
  assert.equal(grouped.pathname, "/api/events");
  assert.equal(grouped.searchParams.get("grouped"), "1");
  assert.equal(grouped.searchParams.get("q"), "drop");
  assert.equal(grouped.searchParams.get("instance"), "i1");
  assert.equal(grouped.searchParams.get("limit"), "50");
  assert.equal(grouped.searchParams.get("offset"), "100");

  const flat = new URL(
    buildAuditEventsPath("/api/events", { q: "drop" }, { from: "2026-01-01T00:00:00Z", to: "2026-01-02T00:00:00Z", limit: 50, offset: 0 }, false),
    "http://x"
  );
  assert.equal(flat.searchParams.get("grouped"), "0");
  assert.equal(flat.searchParams.get("q"), "drop");
  assert.equal(flat.searchParams.get("from"), "2026-01-01T00:00:00Z");
  assert.equal(flat.searchParams.get("to"), "2026-01-02T00:00:00Z");
  assert.equal(flat.searchParams.get("limit"), "50");
});

test("audit events path keeps the archive base and explicit grouped false", () => {
  const out = new URL(
    buildAuditEventsPath("/api/archive/consult/s1/events", { statement_q: "alter" }, { limit: 50, offset: 0 }, false),
    "http://x"
  );
  assert.equal(out.pathname, "/api/archive/consult/s1/events");
  assert.equal(out.searchParams.get("grouped"), "0");
  assert.equal(out.searchParams.get("statement_q"), "alter");
});

test("withGroupedMode preserves relative paths, encoding and hashes", () => {
  assert.equal(withGroupedMode("/api/events?q=a%20b&grouped=0#audit", true), "/api/events?q=a+b&grouped=1#audit");
  assert.equal(withGroupedMode("events?x=1#frag", false), "events?x=1&grouped=0#frag");
  assert.equal(withGroupedMode("/api/events#audit"), "/api/events?grouped=1#audit");
  assert.equal(withGroupedMode("/api/events", false), "/api/events?grouped=0");
  assert.equal(withGroupedMode("/api/events?a=1&a=2#h", true), "/api/events?a=1&a=2&grouped=1#h");
  assert.equal(withGroupedMode("/api/events?q=%C3%B1&x=a%26b#h", true), "/api/events?q=%C3%B1&x=a%26b&grouped=1#h");
  assert.equal(withGroupedMode("/api/events?grouped=0&grouped=1#h", true), "/api/events?grouped=1#h");
});

test("group children helpers read counts and bound children", () => {
  assert.deepEqual(childrenOf(null), []);
  assert.deepEqual(childrenOf({ children: [{ id: "a" }] }), [{ id: "a" }]);
  assert.equal(childCount({ children_total: 5, children: [{ id: "a" }] }), 5);
  assert.equal(childCount({ group_count: 2 }), 2);
  assert.equal(childCount({ children: [{ id: "a" }, { id: "b" }] }), 2);
  assert.equal(childCount({}), 0);
  assert.equal(hasGroupChildren({ children_total: 0 }), false);
  assert.equal(hasGroupChildren({ children_total: 1 }), true);
  assert.equal(hasGroupChildren({ children: [{ id: "a" }] }), true);
});

test("group link warnings surface ambiguous and missing parent/child links without flagging plain standalones", () => {
  assert.equal(groupLinkWarning({ group_link: "linked" }), "");
  assert.equal(groupLinkWarning({ group_link: "ambiguous", group_role: "standalone" }), "ambiguous");
  assert.equal(groupLinkWarning({ group_link: "ambiguous", group_role: "parent" }), "ambiguous");
  assert.equal(groupLinkWarning({ group_link: "missing", group_role: "parent" }), "missing");
  assert.equal(groupLinkWarning({ group_link: "missing", group_role: "child" }), "missing");
  assert.equal(groupLinkWarning({ group_link: "missing", group_role: "parent", children_total: 0 }), "missing");
  assert.equal(groupLinkWarning({ group_link: "missing", group_role: "standalone" }), "");
  assert.equal(groupLinkWarning({ group_link: "missing", group_role: "standalone", children_total: 2 }), "missing");
  assert.equal(groupLinkWarning(null), "");
});

test("findEventWithParent locates top-level and child events with their group", () => {
  const items = [
    { id: "b1", group_role: "parent", children: [{ id: "a1" }, { id: "a2" }] },
    { id: "l1", group_role: "standalone" },
  ];
  const top = findEventWithParent(items, "b1");
  assert.equal(top.event.id, "b1");
  assert.equal(top.parent, null);
  assert.equal(top.topIndex, 0);
  const child = findEventWithParent(items, "a2");
  assert.equal(child.event.id, "a2");
  assert.equal(child.parent.id, "b1");
  assert.equal(child.topIndex, 0);
  assert.equal(findEventById(items, "l1").id, "l1");
  assert.equal(findEventById(items, "missing"), null);
  assert.equal(findEventById(null, "x"), null);
});

test("statementPreview collapses whitespace and truncates long SQL", () => {
  assert.equal(statementPreview(null), "");
  assert.equal(statementPreview("  SELECT *\n  FROM dbo.T  "), "SELECT * FROM dbo.T");
  assert.equal(statementPreview("abcdefghij", 6), "abcde…");
  assert.equal(statementPreview("short", 20), "short");
});

test("groupDetailInfo prefers joined SQL and numbers child previews", () => {
  const event = {
    id: "a1",
    group: {
      group_id: "b1",
      group_role: "child",
      group_parent_id: "b1",
      group_link: "linked",
      group_count: 2,
      statement: "SELECT 1; SELECT 2",
      joined_statement: "SELECT 1;\nSELECT 2",
      split_part: false,
      statement_incomplete: false,
      missing_parts: [],
      missing_end: false,
      children_total: 3,
      children_truncated: true,
      children: [
        { id: "a1", action: "SELECT", statement: "SELECT 1", split_part: false },
        { id: "a2", action: "SELECT", statement: "SELECT 2", split_part: true },
      ],
    },
  };
  const info = groupDetailInfo(event);
  assert.equal(info.role, "child");
  assert.equal(info.total, 3);
  assert.equal(info.truncated, true);
  assert.equal(info.statement, "SELECT 1;\nSELECT 2");
  assert.deepEqual(info.children.map((c) => [c.number, c.event.id, c.preview, c.split]), [
    [1, "a1", "SELECT 1", false],
    [2, "a2", "SELECT 2", true],
  ]);
  assert.equal(groupDetailInfo({ id: "l1", group: { group_role: "standalone", group_link: "missing", children: [], children_total: 0 } }), null);
  const ambiguous = groupDetailInfo({ id: "s1", group: { group_role: "standalone", group_link: "ambiguous", statement: "SELECT 1", children: [], children_total: 0 } });
  assert.equal(ambiguous.linkWarning, "ambiguous");
  assert.equal(ambiguous.statement, "SELECT 1");
  assert.equal(groupDetailInfo({ id: "x" }), null);
});
