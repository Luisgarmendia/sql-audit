import test from "node:test";
import assert from "node:assert/strict";

// i18n.svelte.js is imported by constants.js and initializes reactive state.
globalThis.$state = (value) => value;
const { buildQuery, DEFAULT_FILTERS, parseUrlState } = await import(
  new URL("../src/lib/url.js", import.meta.url)
);

test("reports default to hoy and keep their filters in the URL", () => {
  assert.equal(parseUrlState("?view=reports").filters.range, "today");
  const parsed = parseUrlState(
    "?view=reports&range=7d&instance=sql1&principal=dbo*&preset=xp_cmdshell_use&timezone=UTC&dba=sa"
  );
  assert.equal(parsed.view, "reports");
  assert.equal(parsed.filters.range, "7d");
  assert.equal(parsed.filters.instance, "sql1");
  assert.equal(parsed.filters.principal, "dbo*");
  assert.equal(parsed.filters.preset, "xp_cmdshell_use");
  assert.equal(parsed.filters.timezone, "UTC");
  assert.equal(parsed.filters.dba, "sa");
});

test("reports write range, filters and a custom window", () => {
  const filters = {
    ...DEFAULT_FILTERS,
    range: "today",
    instance: "sql1",
    principal: "dbo*",
    preset: "xp_cmdshell_use",
  };
  const query = buildQuery({ view: "reports", filters, page: 1 });
  assert.match(query, /view=reports/);
  assert.match(query, /range=today/);
  assert.match(query, /instance=sql1/);
  assert.match(query, /principal=dbo\*/);
  assert.match(query, /preset=xp_cmdshell_use/);

  const custom = buildQuery({
    view: "reports",
    filters: { ...DEFAULT_FILTERS, range: "custom", from: "2024-01-01T00:00:00Z", to: "2024-01-31T00:00:00Z" },
    page: 1,
  });
  assert.match(custom, /from=2024-01-01T00%3A00%3A00Z/);
  assert.match(custom, /to=2024-01-31T00%3A00%3A00Z/);
});

test("a report-only range never leaks into the audit log", () => {
  assert.equal(parseUrlState("?view=audit&range=today").filters.range, "all");
});

test("an old URL keeps the zone it names and one without zone stays without it", () => {
  const named = parseUrlState("?view=reports&range=7d&timezone=America/Mexico_City");
  assert.equal(named.filters.timezone, "America/Mexico_City");
  assert.match(buildQuery({ view: "reports", filters: named.filters, page: 1 }), /timezone=America%2FMexico_City/);
  assert.equal(parseUrlState("?view=reports&range=7d").filters.timezone, "");
});
