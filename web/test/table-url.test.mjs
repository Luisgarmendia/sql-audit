import test from "node:test";
import assert from "node:assert/strict";

// i18n.svelte.js is imported by constants.js and initializes reactive state.
globalThis.$state = (value) => value;
const { buildQuery, DEFAULT_FILTERS, parseUrlState } = await import(
  new URL("../src/lib/url.js", import.meta.url)
);

test("default filter state includes an empty optional label that is omitted from URLs", () => {
  assert.equal(DEFAULT_FILTERS.label, "");
  assert.equal(buildQuery({ view: "audit", filters: DEFAULT_FILTERS, page: 1 }), "?view=audit");
  assert.equal(parseUrlState("?view=audit&label=").filters.label, "");
});

test("label roundtrips mixed Unicode, plus and ampersand through URL helpers", () => {
  const label = "Sensível & Pagos + 日本 🚀";
  const filters = { ...DEFAULT_FILTERS, label };
  const query = buildQuery({ view: "audit", filters, page: 1 });
  assert.match(query, /[?&]label=/);
  assert.match(query, /%26/);
  assert.match(query, /%2B/);
  assert.equal(parseUrlState(query).filters.label, label);

  const encoded =
    "?view=audit&label=" +
    encodeURIComponent("PII & Pagos + Ñandú 日本語");
  assert.equal(parseUrlState(encoded).filters.label, "PII & Pagos + Ñandú 日本語");
});

test("label roundtrips with page and existing object and filter values", () => {
  const filters = {
    ...DEFAULT_FILTERS,
    q: "SELECT",
    range: "7d",
    instance: "inst-1",
    database: "orders",
    object: "dbo.Clientes",
    category: "dml",
    outcome: "failed",
    label: "PII & Pagos + 日本",
  };
  const query = buildQuery({ view: "audit", filters, page: 3 });
  const parsed = parseUrlState(query);
  assert.equal(parsed.view, "audit");
  assert.equal(parsed.page, 3);
  assert.deepEqual(parsed.filters, filters);
  assert.equal(buildQuery({ view: parsed.view, filters: parsed.filters, page: parsed.page }), query);
});

test("clearing label omits it while preserving other filters and pagination", () => {
  const filters = {
    ...DEFAULT_FILTERS,
    instance: "inst-1",
    database: "orders",
    object: "dbo.Clientes",
    label: "",
  };
  const query = buildQuery({ view: "audit", filters, page: 2 });
  assert.doesNotMatch(query, /(?:^|[?&])label=/);
  assert.equal(query, "?view=audit&instance=inst-1&database=orders&object=dbo.Clientes&page=2");
  const parsed = parseUrlState(query);
  assert.equal(parsed.filters.label, "");
  assert.equal(parsed.filters.object, "dbo.Clientes");
  assert.equal(parsed.page, 2);
});

test("legacy object and filter URLs roundtrip and default label to empty", () => {
  const legacy =
    "?view=audit&q=DELETE&range=7d&instance=inst-1&database=orders&object=dbo.Clientes&category=dml&outcome=failed&page=2";
  const parsed = parseUrlState(legacy);
  assert.equal(parsed.filters.label, "");
  assert.equal(parsed.filters.object, "dbo.Clientes");
  assert.equal(parsed.filters.q, "DELETE");
  assert.equal(parsed.filters.category, "dml");
  assert.equal(parsed.filters.outcome, "failed");
  assert.equal(parsed.page, 2);
  assert.equal(buildQuery({ view: parsed.view, filters: parsed.filters, page: parsed.page }), legacy);
});

test("statement_q filter defaults empty and roundtrips through the URL", () => {
  assert.equal(DEFAULT_FILTERS.statement_q, "");
  const filters = { ...DEFAULT_FILTERS, statement_q: "drop table & x" };
  const query = buildQuery({ view: "audit", filters, page: 1 });
  assert.match(query, /statement_q=/);
  assert.equal(parseUrlState(query).filters.statement_q, "drop table & x");
  assert.equal(buildQuery({ view: "audit", filters: DEFAULT_FILTERS, page: 1 }), "?view=audit");
});

test("include_batches defaults off and roundtrips as include_batches=1", () => {
  assert.equal(DEFAULT_FILTERS.include_batches, false);
  assert.equal(buildQuery({ view: "audit", filters: DEFAULT_FILTERS, page: 1 }), "?view=audit");
  const filters = { ...DEFAULT_FILTERS, include_batches: true };
  const query = buildQuery({ view: "audit", filters, page: 1 });
  assert.match(query, /[?&]include_batches=1/);
  assert.equal(parseUrlState(query).filters.include_batches, true);
  assert.equal(buildQuery({ view: "alarms", filters, page: 1 }), "?view=alarms");
});

test("integrity is a non-range view whose instance roundtrips through the URL", () => {
  const parsed = parseUrlState("?view=integrity&instance=i2");
  assert.equal(parsed.view, "integrity");
  assert.equal(parsed.filters.instance, "i2");
  assert.equal(parsed.filters.range, "all");
  assert.equal(buildQuery({ view: "integrity", filters: parsed.filters, page: 1 }), "?view=integrity&instance=i2");

  const staleRange = parseUrlState(
    "?view=integrity&instance=i2&range=7d&from=2026-01-01T00:00:00Z&to=2026-01-02T00:00:00Z"
  );
  assert.equal(staleRange.view, "integrity");
  assert.equal(staleRange.filters.range, "all");
  assert.equal(staleRange.filters.from, "");
  assert.equal(staleRange.filters.to, "");
  assert.equal(
    buildQuery({
      view: "integrity",
      filters: { ...DEFAULT_FILTERS, instance: "i2", range: "7d", from: "a", to: "b" },
      page: 1,
    }),
    "?view=integrity&instance=i2"
  );
});
