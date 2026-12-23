import test from "node:test";
import assert from "node:assert/strict";

const { rawFacts } = await import(new URL("../src/lib/rawFacts.js", import.meta.url));

test("rawFacts hides absent keys and unusable raw", () => {
  assert.deepEqual(rawFacts(undefined, "sa"), []);
  assert.deepEqual(rawFacts("not json", "sa"), []);
  assert.deepEqual(rawFacts("[1]", "sa"), []);
  assert.deepEqual(rawFacts({ host_name: "", affected_rows: null }, "sa"), []);
});

test("rawFacts maps keys to ordered rows from a JSON string", () => {
  const raw = JSON.stringify({
    session_server_principal_name: "DOM\\alice",
    database_principal_name: "dbo",
    affected_rows: 0,
    response_rows: 5,
    duration_milliseconds: 12,
    host_name: "WEB01",
    transaction_id: 99,
  });
  assert.deepEqual(rawFacts(raw, "sa", "BATCH_COMPLETED"), [
    { id: "session_as", value: "DOM\\alice" },
    { id: "database_user", value: "dbo" },
    { id: "affected_rows", value: "0" },
    { id: "response_rows", value: "5" },
    { id: "duration_ms", value: "12" },
    { id: "host", value: "WEB01" },
    { id: "transaction", value: "99" },
  ]);
});

test("zeros SQL Server never fills become one note", () => {
  const raw = { affected_rows: 0, response_rows: 0, duration_milliseconds: 0, host_name: "WS01" };
  const json = JSON.stringify(raw);
  for (const action of ["SELECT", "CREATE", "LOGIN SUCCEEDED", undefined]) {
    assert.deepEqual(rawFacts(json, "sa", action), [
      { id: "rows_duration", key: "event.notReported" },
      { id: "host", value: "WS01" },
    ], String(action));
  }
  assert.equal(json, JSON.stringify(raw));
  for (const action of ["BATCH_COMPLETED", "RPC_COMPLETED", "SENSITIVE_BATCH_COMPLETED", "SENSITIVE_RPC_COMPLETED"]) {
    assert.deepEqual(rawFacts(raw, "sa", action).map((row) => [row.id, row.value]), [
      ["affected_rows", "0"], ["response_rows", "0"], ["duration_ms", "0"], ["host", "WS01"],
    ], action);
  }
  // A non-zero value always shows; the remaining zeros still get the note.
  assert.deepEqual(rawFacts({ affected_rows: 0, response_rows: 7 }, "sa", "SELECT"), [
    { id: "rows_duration", key: "event.notReported" },
    { id: "response_rows", value: "7" },
  ]);
});

test("rawFacts hides session-as when equal to the principal", () => {
  const raw = { session_server_principal_name: "sa" };
  assert.deepEqual(rawFacts(raw, "sa"), []);
  assert.deepEqual(rawFacts(raw, "other"), [{ id: "session_as", value: "sa" }]);
});

test("rawFacts joins both targets", () => {
  assert.deepEqual(rawFacts({ target_database_principal_name: "bob" }, "sa"), [
    { id: "target", value: "bob" },
  ]);
  assert.deepEqual(
    rawFacts({ target_server_principal_name: "bob", target_database_principal_name: "bobdb" }, "sa"),
    [{ id: "target", value: "bob, bobdb" }],
  );
});
