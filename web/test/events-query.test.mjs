import test from "node:test";
import assert from "node:assert/strict";

const { buildEventsPath } = await import(new URL("../src/lib/eventsQuery.js", import.meta.url));

const base = {
  instance: "",
  database: "",
  object: "",
  label: "",
  category: "",
  principal: "",
  client_host: "",
  outcome: "any",
  q: "",
  statement_q: "",
};

test("events query keeps previous parameters and omits empty ones", () => {
  assert.equal(buildEventsPath("/api/events", base, { limit: 50, offset: 0 }), "/api/events?limit=50&offset=0");
  const f = { ...base, instance: "i1", database: "d", object: "t", label: " pii ", category: "ddl", principal: "u", client_host: "h", outcome: "failed", q: " drop " };
  assert.equal(
    buildEventsPath("/api/events", f, { from: "2026-01-01T00:00:00Z", to: "2026-01-02T00:00:00Z", limit: 50, offset: 100 }),
    "/api/events?instance=i1&database=d&object=t&label=pii&category=ddl&principal=u&client_host=h&success=false&q=drop&from=2026-01-01T00%3A00%3A00Z&to=2026-01-02T00%3A00%3A00Z&limit=50&offset=100"
  );
  assert.match(buildEventsPath("/api/events", { ...base, outcome: "success" }, {}), /success=true/);
});

test("statement_q is trimmed, sent as its own parameter and never merged into q", () => {
  const out = buildEventsPath("/api/events", { ...base, statement_q: "  DROP table  ", q: "sa" }, { limit: 50, offset: 0 });
  const p = new URL(out, "http://x").searchParams;
  assert.equal(p.get("statement_q"), "DROP table");
  assert.equal(p.get("q"), "sa");
  assert.equal(p.has("statement"), false);
  assert.equal(new URL(buildEventsPath("/api/events", { ...base, statement_q: "   " }, {}), "http://x").searchParams.has("statement_q"), false);
  assert.equal(new URL(buildEventsPath("/api/events", { ...base, statement_q: "a&b=c" }, {}), "http://x").searchParams.get("statement_q"), "a&b=c");
});

test("the same filters build the consult events URL for an archived session", () => {
  const out = buildEventsPath("/api/archive/consult/s1/events", { ...base, statement_q: "alter" }, { limit: 50, offset: 0 });
  assert.equal(out, "/api/archive/consult/s1/events?statement_q=alter&limit=50&offset=0");
});

test("tolerates missing filters", () => {
  assert.equal(buildEventsPath("/api/events", undefined, { limit: 10 }), "/api/events?limit=10");
});

test("include_batches is sent only when the advanced batch filter is on", () => {
  assert.equal(new URL(buildEventsPath("/api/events", { ...base, include_batches: false }, {}), "http://x").searchParams.has("include_batches"), false);
  const out = buildEventsPath("/api/events", { ...base, include_batches: true }, { limit: 50, offset: 0 });
  const p = new URL(out, "http://x").searchParams;
  assert.equal(p.get("include_batches"), "1");
  assert.equal(p.get("limit"), "50");
});
