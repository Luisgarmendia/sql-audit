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

test("sinceActionCounts reports ack and resolve counts from the loaded events", () => {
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
    resolved: { count: 1, exact: true },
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
