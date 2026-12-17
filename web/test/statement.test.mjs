import test from "node:test";
import assert from "node:assert/strict";

const { STATEMENT_TRUNCATION_MARKER, statementInfo } = await import(
  new URL("../src/lib/statement.js", import.meta.url)
);

test("statement info keeps the text and flags a trailing truncation marker", () => {
  assert.equal(STATEMENT_TRUNCATION_MARKER, " [truncated]");
  assert.deepEqual(statementInfo("SELECT 1"), { text: "SELECT 1", truncated: false });
  assert.deepEqual(statementInfo("SELECT 1" + STATEMENT_TRUNCATION_MARKER), {
    text: "SELECT 1" + STATEMENT_TRUNCATION_MARKER,
    truncated: true,
  });
  assert.deepEqual(statementInfo(" [truncated] in the middle"), {
    text: " [truncated] in the middle",
    truncated: false,
  });
});

test("statement info ignores missing or non-string values", () => {
  assert.equal(statementInfo(null), null);
  assert.equal(statementInfo(undefined), null);
  assert.equal(statementInfo(""), null);
  assert.equal(statementInfo(42), null);
});
