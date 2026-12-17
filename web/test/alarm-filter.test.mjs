import test from "node:test";
import assert from "node:assert/strict";

const {
  FILTER_KEYS,
  MAX_IN_VALUES,
  composeAlarmFilter,
  defaultFilterRows,
  filterSummaryParts,
  makeFilterRow,
  rowsFromFilter,
  splitInList,
  validateFilterRow,
} = await import(new URL("../src/lib/alarmFilter.js", import.meta.url));

function ids() {
  let n = 0;
  return () => "row-" + ++n;
}

test("plain rows compose to the legacy string/boolean filter shape", () => {
  const next = ids();
  const rows = [
    makeFilterRow("category", "login", next()),
    makeFilterRow("action", " LOGIN_FAILED ", next()),
    makeFilterRow("success", "failed", next()),
    makeFilterRow("instance", "", next()),
  ];
  assert.deepEqual(composeAlarmFilter(rows), {
    category: "login",
    action: "LOGIN_FAILED",
    success: false,
  });
});

test("operator rows compose to single-operator objects and in lists are trimmed", () => {
  const next = ids();
  const rows = [
    { ...makeFilterRow("object", " Clientes ", next()), op: "contains" },
    { ...makeFilterRow("principal", "sa", next()), op: "ne" },
    { ...makeFilterRow("client_host", "10.0.", next()), op: "prefix" },
    { ...makeFilterRow("database", " orders, sales ,, ", next()), op: "in" },
  ];
  assert.deepEqual(composeAlarmFilter(rows), {
    object: { contains: "Clientes" },
    principal: { ne: "sa" },
    client_host: { prefix: "10.0." },
    database: { in: ["orders", "sales"] },
  });
});

test("untouched legacy and unknown keys survive composition; edited rows win", () => {
  const next = ids();
  const rows = [{ ...makeFilterRow("category", "ddl", next()), op: "contains" }];
  const preserved = {
    category: "login",
    database: { eq: "orders" },
    legacy_key: ["kept", null],
  };
  assert.deepEqual(composeAlarmFilter(rows, preserved), {
    category: { contains: "ddl" },
    database: { eq: "orders" },
    legacy_key: ["kept", null],
  });
});

test("in validation rejects empty and more than the maximum", () => {
  const empty = { ...makeFilterRow("object", " , ,", "a"), op: "in" };
  assert.equal(validateFilterRow(empty), "ruleForm.filterInEmpty");
  const tooMany = {
    ...makeFilterRow("object", Array.from({ length: MAX_IN_VALUES + 1 }, (_, i) => "v" + i).join(","), "b"),
    op: "in",
  };
  assert.equal(validateFilterRow(tooMany), "ruleForm.filterInTooMany");
  const boundary = {
    ...makeFilterRow("object", Array.from({ length: MAX_IN_VALUES }, (_, i) => "v" + i).join(","), "c"),
    op: "in",
  };
  assert.equal(validateFilterRow(boundary), "");
});

test("operators other than eq need a value, eq empty means no constraint", () => {
  assert.equal(validateFilterRow(makeFilterRow("object", "", "a")), "");
  assert.equal(
    validateFilterRow({ ...makeFilterRow("object", "  ", "b"), op: "contains" }),
    "ruleForm.filterValueRequired"
  );
  assert.equal(validateFilterRow({ ...makeFilterRow("success", "any", "c") }), "");
});

test("splitInList tolerates null, arrays and scalars", () => {
  assert.deepEqual(splitInList(null), []);
  assert.deepEqual(splitInList(undefined), []);
  assert.deepEqual(splitInList(7), []);
  assert.deepEqual(splitInList([" a ", "b", "", null]), ["a", "b"]);
  assert.deepEqual(splitInList(" a, b ,, c "), ["a", "b", "c"]);
});

test("rows load from legacy strings, operator objects and booleans", () => {
  const next = ids();
  const { rows, preserved } = rowsFromFilter(
    {
      category: "login",
      action: { contains: "DROP" },
      database: { in: ["orders", "sales"] },
      success: true,
      untouched: { prefix: "x" },
    },
    next
  );
  assert.deepEqual(preserved, { untouched: { prefix: "x" } });
  assert.deepEqual(
    rows.map(({ key, op, value }) => ({ key, op, value })),
    [
      { key: "category", op: "eq", value: "login" },
      { key: "action", op: "contains", value: "DROP" },
      { key: "database", op: "in", value: "orders, sales" },
      { key: "success", op: "eq", value: "success" },
    ]
  );
});

test("rows loading preserves malformed values instead of guessing", () => {
  const next = ids();
  const malformed = {
    database: { in: "orders" },
    object: { unknown: "x" },
    principal: ["sa"],
    success: "yes",
  };
  const { rows, preserved } = rowsFromFilter(malformed, next);
  assert.deepEqual(rows, []);
  assert.deepEqual(preserved, malformed);
});

test("a loaded filter roundtrips through rows and preservation", () => {
  const next = ids();
  const filter = {
    category: "login",
    object: { contains: "Clientes" },
    database: { in: ["orders", "sales"] },
    success: false,
    legacy_key: { eq: "kept" },
  };
  const { rows, preserved } = rowsFromFilter(filter, next);
  assert.deepEqual(composeAlarmFilter(rows, preserved), filter);
});

test("default rows keep the four existing quick filter controls", () => {
  const rows = defaultFilterRows(ids());
  assert.deepEqual(
    rows.map((row) => row.key),
    ["category", "action", "success", "instance"]
  );
  assert.equal(new Set(rows.map((row) => row.id)).size, rows.length);
  assert.deepEqual(FILTER_KEYS.slice(-1), ["success"]);
});

test("summary parts describe strings, operators, in lists and odd values without throwing", () => {
  const parts = filterSummaryParts({
    category: "login",
    object: { contains: "Clientes" },
    database: { in: ["orders", "sales"] },
    success: true,
    weird: null,
    broken: { in: null },
  });
  assert.ok(parts.includes("category=login"));
  assert.ok(parts.includes("object~Clientes"));
  assert.ok(parts.includes("database in (orders, sales)"));
  assert.ok(parts.includes("outcome=success"));
  assert.ok(parts.some((part) => part.startsWith("weird=")));
  assert.ok(parts.some((part) => part.startsWith("broken=")));
  assert.deepEqual(filterSummaryParts(null), []);
});

test("statement is an available filter key with the text operator set", () => {
  assert.ok(FILTER_KEYS.includes("statement"));
  assert.deepEqual(FILTER_KEYS.slice(-1), ["success"]);
  for (const op of ["eq", "contains", "prefix", "ne"]) {
    const row = { ...makeFilterRow("statement", " DROP TABLE dbo.Clientes ", "id"), op };
    assert.equal(validateFilterRow(row), "");
    assert.deepEqual(composeAlarmFilter([row]), {
      statement: op === "eq" ? "DROP TABLE dbo.Clientes" : { [op]: "DROP TABLE dbo.Clientes" },
    });
  }
  const inRow = { ...makeFilterRow("statement", "DROP, ALTER", "id"), op: "in" };
  assert.equal(validateFilterRow(inRow), "");
  assert.deepEqual(composeAlarmFilter([inRow]), { statement: { in: ["DROP", "ALTER"] } });
  assert.equal(
    validateFilterRow({ ...makeFilterRow("statement", " ", "id"), op: "contains" }),
    "ruleForm.filterValueRequired"
  );
});

test("statement filters roundtrip through rows and preservation", () => {
  const next = ids();
  const filter = {
    statement: { contains: "DROP TABLE" },
    principal: { prefix: "sa" },
    success: true,
  };
  const { rows, preserved } = rowsFromFilter(filter, next);
  assert.deepEqual(preserved, {});
  assert.deepEqual(
    rows.map(({ key, op, value }) => ({ key, op, value })),
    [
      { key: "statement", op: "contains", value: "DROP TABLE" },
      { key: "principal", op: "prefix", value: "sa" },
      { key: "success", op: "eq", value: "success" },
    ]
  );
  assert.deepEqual(composeAlarmFilter(rows, preserved), filter);
  assert.deepEqual(filterSummaryParts({ statement: { contains: "DROP" } }), ["statement~DROP"]);
});
