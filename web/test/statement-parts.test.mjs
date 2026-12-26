import test from "node:test";
import assert from "node:assert/strict";

const {
  partsSummary,
  isSplitPart,
  incidentCounts,
  eventsSince,
  sinceActionCounts,
} = await import(new URL("../src/lib/statementParts.js", import.meta.url));

test("partsSummary is shown only for a statement with more than one audit part", () => {
  assert.equal(partsSummary(null), null);
  assert.equal(partsSummary({}), null);
  assert.equal(partsSummary({ parts: [] }), null);
  assert.equal(partsSummary({ parts: [{ id: 1 }], joined_statement: "SELECT 1" }), null);
});

test("partsSummary carries the part count and the joined statement", () => {
  const event = {
    parts: [{ id: 1 }, { id: 2 }, { id: 3 }],
    joined_statement: "SELECT 1\nFROM t\nWHERE x = 1",
  };
  assert.deepEqual(partsSummary(event), {
    count: 3,
    joined: "SELECT 1\nFROM t\nWHERE x = 1",
    canShowJoined: true,
  });
});

test("partsSummary can count parts without a joined statement to show", () => {
  assert.deepEqual(partsSummary({ parts: [{ id: 1 }, { id: 2 }] }), {
    count: 2,
    joined: "",
    canShowJoined: false,
  });
});

test("isSplitPart is the list-row marker predicate and needs the boolean flag", () => {
  assert.equal(isSplitPart({ split_part: true }), true);
  assert.equal(isSplitPart({ split_part: false }), false);
  assert.equal(isSplitPart({ split_part: "true" }), false);
  assert.equal(isSplitPart({}), false);
  assert.equal(isSplitPart(null), false);
});

test("incidentCounts reads the API counts and falls back to the breakdown", () => {
  assert.deepEqual(incidentCounts({ event_count: 12, distinct_statements: 4 }), {
    events: 12,
    statements: 4,
  });
  assert.deepEqual(incidentCounts({ event_count: 12 }, { distinct_statements: 5 }), {
    events: 12,
    statements: 5,
  });
  assert.deepEqual(incidentCounts({}, {}), { events: 0, statements: 0 });
  assert.deepEqual(incidentCounts(null, null), { events: 0, statements: 0 });
});

test("eventsSince counts loaded events strictly after the action time", () => {
  const items = [
    { occurred_at: "2026-01-01T00:10:00Z" },
    { occurred_at: "2026-01-01T00:05:00Z" },
    { occurred_at: "2026-01-01T00:01:00Z" },
  ];
  assert.equal(eventsSince(items, "2026-01-01T00:05:00Z"), 1);
  assert.equal(eventsSince(items, "2026-01-01T00:00:00Z"), 3);
  assert.equal(eventsSince(items, ""), null);
  assert.equal(eventsSince(null, "2026-01-01T00:00:00Z"), 0);
});

test("sinceActionCounts reports the ack count from the loaded events only", () => {
  const detail = {
    acknowledged_at: "2026-01-01T00:04:00Z",
    resolved_at: "2026-01-01T00:09:00Z",
  };
  const items = [
    { occurred_at: "2026-01-01T00:10:00Z" },
    { occurred_at: "2026-01-01T00:05:00Z" },
    { occurred_at: "2026-01-01T00:02:00Z" },
  ];
  assert.deepEqual(sinceActionCounts(detail, items, 3), {
    ack: { count: 2, exact: true },
  });
});

test("sinceActionCounts marks counts partial until the pages cover the action time", () => {
  const detail = { acknowledged_at: "2026-01-01T00:04:00Z", resolved_at: null };
  const items = [
    { occurred_at: "2026-01-01T00:10:00Z" },
    { occurred_at: "2026-01-01T00:08:00Z" },
  ];
  // A full page is loaded but the oldest loaded event is still newer than the
  // ack, so more matching events may live on later pages.
  assert.deepEqual(sinceActionCounts(detail, items, 40), { ack: { count: 2, exact: false } });
  // Once a loaded page reaches at or before the ack, every later event is loaded.
  assert.deepEqual(
    sinceActionCounts(detail, [...items, { occurred_at: "2026-01-01T00:03:00Z" }], 40),
    { ack: { count: 2, exact: true } }
  );
  // Every related event loaded also makes the count exact.
  assert.deepEqual(sinceActionCounts(detail, items, 2), { ack: { count: 2, exact: true } });
});

test("missingPartsNotice says that parts are missing and where", async () => {
  const { missingPartsNotice } = await import(new URL("../src/lib/statementParts.js", import.meta.url));
  assert.equal(missingPartsNotice(null), null);
  assert.equal(missingPartsNotice({ statement_incomplete: false }), null);
  assert.deepEqual(
    missingPartsNotice({ statement_incomplete: true, missing_parts: [{ from: 1, to: 2 }, { from: 4, to: 4 }], missing_end: true }),
    { key: "event.partsMissing", parts: "1–2, 4", end: true },
  );
  assert.deepEqual(missingPartsNotice({ statement_incomplete: true, missing_parts: [], missing_end: true }), {
    key: "event.partsMissingEnd",
    parts: "",
    end: true,
  });
});

test("fullSqlInfo prefers joined_statement even when incomplete and flags truncation", async () => {
  const { fullSqlInfo, STATEMENT_TRUNCATION_MARKER } = await import(
    new URL("../src/lib/statement.js", import.meta.url)
  );
  assert.equal(fullSqlInfo(null), null);
  assert.equal(fullSqlInfo({}), null);
  assert.equal(fullSqlInfo({ statement: "" }), null);
  assert.deepEqual(fullSqlInfo({ statement: "SELECT 1" }), {
    text: "SELECT 1",
    fromJoined: false,
    truncated: false,
    incomplete: false,
  });
  assert.deepEqual(
    fullSqlInfo({ statement: "SELECT 1" + STATEMENT_TRUNCATION_MARKER }),
    { text: "SELECT 1" + STATEMENT_TRUNCATION_MARKER, fromJoined: false, truncated: true, incomplete: false }
  );
  assert.deepEqual(
    fullSqlInfo({
      statement: "SELECT * FROM dbo.T [truncated]",
      joined_statement: "SELECT * FROM dbo.T WHERE id = 1",
      statement_incomplete: true,
    }),
    {
      text: "SELECT * FROM dbo.T WHERE id = 1",
      fromJoined: true,
      truncated: false,
      incomplete: true,
    }
  );
});

test("partsInfo numbers parts and uses UTF-8 byte offsets when a part has no stored text", async () => {
  const { partsInfo } = await import(new URL("../src/lib/statement.js", import.meta.url));
  assert.equal(partsInfo(null), null);
  assert.equal(partsInfo({}), null);
  assert.equal(partsInfo({ parts: [] }), null);
  const joined = "SELECT 'ñ' FROM T WHERE id = 1";
  const first = "SELECT 'ñ' ";
  const second = "FROM T WHERE id = 1";
  assert.equal(new TextEncoder().encode(first).length, 12);
  const info = partsInfo({
    joined_statement: joined,
    parts: [
      { id: "p1", sequence_no: 1, statement: first, is_this: true, offset: 0, length: 12 },
      { id: "p2", sequence_no: 2, statement: null, is_this: false, offset: 12, length: new TextEncoder().encode(second).length },
      { id: "p3", sequence_no: 3, statement: "", is_this: false, offset: 38, length: 0 },
    ],
  });
  assert.equal(info.count, 3);
  assert.equal(info.joined, joined);
  assert.deepEqual(info.items.map((p) => [p.number, p.total, p.id, p.isThis, p.offset, p.length, p.end, p.text, p.empty]), [
    [1, 3, "p1", true, 0, 12, 12, first, false],
    [2, 3, "p2", false, 12, new TextEncoder().encode(second).length, 12 + new TextEncoder().encode(second).length, second, false],
    [3, 3, "p3", false, 38, 0, 38, "", true],
  ]);
});

test("sameSqlText and partTextVisible hide part bodies already in the primary SQL", async () => {
  const { sameSqlText, partTextVisible } = await import(new URL("../src/lib/statement.js", import.meta.url));
  assert.equal(sameSqlText(" SELECT 1\n FROM t ", "SELECT 1 FROM t"), true);
  assert.equal(sameSqlText("SELECT 1", "SELECT 2"), false);
  assert.equal(sameSqlText("", ""), false);

  assert.equal(partTextVisible("SELECT 1", { text: "SELECT 1; SELECT 2", fromJoined: false }), false);
  assert.equal(partTextVisible("SELECT 1\nFROM t", { text: "SELECT 1 FROM t WHERE x = 1", fromJoined: false }), false);
  assert.equal(partTextVisible("SELECT 3", { text: "SELECT 1 [truncated]", fromJoined: false }), true);
  assert.equal(partTextVisible("SELECT 2", { text: "SELECT 1; SELECT 2", fromJoined: true }), false);
  assert.equal(partTextVisible("", { text: "SELECT 1", fromJoined: true }), false);
  assert.equal(partTextVisible("SELECT 1", null), true);
});
