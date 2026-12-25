import test from "node:test";
import assert from "node:assert/strict";

// format.js pulls in i18n and the platform zone stores.
globalThis.$state = (value) => value;

const { evidenceIncidentPath, evidenceRangePath, evidenceRangeFromInputs } = await import(
  new URL("../src/lib/evidence.js", import.meta.url)
);

test("incident evidence path encodes the incident id", () => {
  assert.equal(evidenceIncidentPath("n1"), "/api/evidence?incident_id=n1");
  assert.equal(evidenceIncidentPath("n/1 x"), "/api/evidence?incident_id=n%2F1%20x");
  assert.throws(() => evidenceIncidentPath(" "), /incident id is required/);
});

test("range evidence path maps only the filters the evidence endpoint accepts", () => {
  const path = evidenceRangePath(
    {
      instance: "i1",
      database: "ventas",
      object: "dbo.T",
      category: "ddl",
      principal: "ana",
      client_host: "10.0.0.9",
      include_batches: true,
      // Not supported by GET /api/evidence: must never be sent.
      q: "search",
      statement_q: "drop",
      label: "sensitive",
      outcome: "failed",
      range: "custom",
    },
    { from: "2026-05-01T00:00:00Z", to: "2026-05-01T01:00:00Z" }
  );
  const url = new URL(path, "http://x");
  assert.equal(url.pathname, "/api/evidence");
  assert.equal(url.searchParams.get("from"), "2026-05-01T00:00:00Z");
  assert.equal(url.searchParams.get("to"), "2026-05-01T01:00:00Z");
  assert.equal(url.searchParams.get("instance_id"), "i1");
  assert.equal(url.searchParams.get("database"), "ventas");
  assert.equal(url.searchParams.get("object"), "dbo.T");
  assert.equal(url.searchParams.get("category"), "ddl");
  assert.equal(url.searchParams.get("principal"), "ana");
  assert.equal(url.searchParams.get("client_host"), "10.0.0.9");
  assert.equal(url.searchParams.get("include_batches"), "1");
  for (const key of ["q", "statement_q", "label", "outcome", "range", "instance"]) {
    assert.equal(url.searchParams.has(key), false, key);
  }
});

test("range evidence path omits absent filters and batches when not active", () => {
  assert.equal(
    evidenceRangePath({}, { from: "2026-05-01T00:00:00Z", to: "2026-05-01T01:00:00Z" }),
    "/api/evidence?from=2026-05-01T00%3A00%3A00Z&to=2026-05-01T01%3A00%3A00Z"
  );
  const path = evidenceRangePath({ include_batches: false }, { from: "a", to: "b" });
  assert.equal(new URL(path, "http://x").searchParams.has("include_batches"), false);
});

test("range inputs convert from the platform zone to RFC3339 UTC and require an order", () => {
  assert.deepEqual(
    evidenceRangeFromInputs("2026-05-01T18:00", "2026-05-01T19:00", "America/Tegucigalpa"),
    { ok: true, error: "", from: "2026-05-02T00:00:00Z", to: "2026-05-02T01:00:00Z" }
  );
  assert.equal(evidenceRangeFromInputs("", "2026-05-01T19:00", "UTC").error, "evidence.err.range");
  assert.equal(evidenceRangeFromInputs("2026-05-01T19:00", "", "UTC").error, "evidence.err.range");
  assert.equal(evidenceRangeFromInputs("2026-05-01T19:00", "2026-05-01T19:00", "UTC").error, "evidence.err.order");
  assert.equal(evidenceRangeFromInputs("2026-05-01T20:00", "2026-05-01T19:00", "UTC").error, "evidence.err.order");
});
