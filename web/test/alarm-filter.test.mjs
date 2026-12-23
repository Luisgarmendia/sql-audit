import test from "node:test";
import assert from "node:assert/strict";

const {
  FILTER_KEYS,
  MAX_CONDITIONS,
  MAX_IN_VALUES,
  addCondition,
  composeAlarmFilter,
  defaultFilterRows,
  filterSummaryParts,
  makeFilterRow,
  removeCondition,
  rowsFromFilter,
  splitInList,
  usedFilterKeys,
  validateFilterRow,
  validateFilterRows,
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

test("the new operators compose to operator objects", () => {
  for (const op of ["suffix", "not_contains", "not_prefix", "not_suffix"]) {
    const row = { ...makeFilterRow("statement", " DROP ", "id"), op };
    assert.equal(validateFilterRow(row), "");
    assert.deepEqual(composeAlarmFilter([row]), { statement: { [op]: "DROP" } });
  }
  const notIn = { ...makeFilterRow("database", " orders, sales ", "id"), op: "not_in" };
  assert.equal(validateFilterRow(notIn), "");
  assert.deepEqual(composeAlarmFilter([notIn]), { database: { not_in: ["orders", "sales"] } });
});

test("not_in validation mirrors in: empty and too many values", () => {
  assert.equal(
    validateFilterRow({ ...makeFilterRow("object", " , ", "a"), op: "not_in" }),
    "ruleForm.filterInEmpty"
  );
  const tooMany = {
    ...makeFilterRow(
      "object",
      Array.from({ length: MAX_IN_VALUES + 1 }, (_, i) => "v" + i).join(","),
      "b"
    ),
    op: "not_in",
  };
  assert.equal(validateFilterRow(tooMany), "ruleForm.filterInTooMany");
});

test("arrays of conditions roundtrip and keep unknown keys", () => {
  const filter = {
    statement: [{ contains: "DELETE" }, { not_contains: "WHERE" }],
    category: "login",
    legacy: { any: "thing" },
  };
  const { rows, preserved } = rowsFromFilter(filter, ids());
  assert.deepEqual(preserved, { legacy: { any: "thing" } });
  assert.deepEqual(
    rows.map(({ key, op, value }) => ({ key, op, value })),
    [
      { key: "statement", op: "contains", value: "DELETE" },
      { key: "statement", op: "not_contains", value: "WHERE" },
      { key: "category", op: "eq", value: "login" },
    ]
  );
  assert.deepEqual(composeAlarmFilter(rows, preserved), filter);
});

test("a one-condition array keeps its array form on roundtrip", () => {
  const { rows, preserved } = rowsFromFilter({ statement: [{ suffix: "x" }] }, ids());
  assert.deepEqual(preserved, {});
  assert.equal(rows.length, 1);
  assert.deepEqual(composeAlarmFilter(rows, preserved), { statement: [{ suffix: "x" }] });
});

test("malformed condition arrays are preserved verbatim", () => {
  const malformed = [
    ["sa"],
    [{}],
    [{ unknown: "x" }],
    [{ contains: 1 }],
    [{ eq: "a", ne: "b" }],
    [{ contains: "ok" }, null],
  ];
  for (const value of malformed) {
    const { rows, preserved } = rowsFromFilter({ statement: value }, ids());
    assert.deepEqual(rows, []);
    assert.deepEqual(preserved, { statement: value });
  }
});

test("an empty condition array loads as an editable placeholder", () => {
  const { rows, preserved } = rowsFromFilter({ statement: [] }, ids());
  assert.deepEqual(preserved, {});
  assert.equal(rows.length, 1);
  assert.equal(rows[0].empty, true);
  assert.equal(validateFilterRows(rows)[rows[0].id], "ruleForm.filterEmptyArray");
  assert.deepEqual(composeAlarmFilter(rows, preserved), { statement: [] });
  const repaired = addCondition(rows, rows[0].id, () => "new");
  assert.equal(repaired.length, 1);
  assert.equal(repaired[0].empty, false);
});

test("conditions can be added for the same key and removed down to the last row", () => {
  let rows = [makeFilterRow("statement", "DROP", "a")];
  rows = addCondition(rows, "a", () => "b");
  rows = addCondition(rows, "b", () => "c");
  assert.deepEqual(
    rows.map((row) => [row.key, row.id]),
    [
      ["statement", "a"],
      ["statement", "b"],
      ["statement", "c"],
    ]
  );
  assert.deepEqual(
    rows.map((row) => row.op),
    ["eq", "eq", "eq"]
  );
  rows = removeCondition(rows, "b");
  assert.deepEqual(
    rows.map((row) => row.id),
    ["a", "c"]
  );
  rows = removeCondition(rows, "a");
  rows = removeCondition(rows, "c");
  assert.deepEqual(
    rows.map((row) => row.id),
    ["c"]
  );
  const single = [makeFilterRow("statement", "x", "only")];
  assert.deepEqual(removeCondition(single, "only"), single);
});

test("a key accepts at most eight conditions and success takes none", () => {
  let rows = [makeFilterRow("statement", "", "a")];
  for (let i = 0; i < MAX_CONDITIONS + 3; i++) {
    rows = addCondition(rows, rows[rows.length - 1].id, () => "n" + i);
  }
  assert.equal(rows.filter((row) => row.key === "statement").length, MAX_CONDITIONS);
  const success = [makeFilterRow("success", "any", "s")];
  assert.deepEqual(addCondition(success, "s", () => "x"), success);
});

test("condition groups validate the array limits, repeats and empty values", () => {
  const tooMany = Array.from({ length: MAX_CONDITIONS + 1 }, (_, i) => ({
    ...makeFilterRow("statement", "v" + i, "many-" + i),
    op: "eq",
  }));
  const manyErrors = validateFilterRows(tooMany);
  assert.equal(manyErrors["many-0"], undefined);
  assert.equal(manyErrors["many-" + MAX_CONDITIONS], "ruleForm.filterTooManyConditions");

  const repeated = [
    { ...makeFilterRow("statement", "a", "r1"), op: "contains" },
    { ...makeFilterRow("statement", "b", "r2"), op: "contains" },
    { ...makeFilterRow("statement", "c", "r3"), op: "prefix" },
  ];
  assert.deepEqual(validateFilterRows(repeated), { r2: "ruleForm.filterDuplicateOperator" });

  const emptyEquality = [
    { ...makeFilterRow("statement", "", "e1"), op: "eq" },
    { ...makeFilterRow("statement", "x", "e2"), op: "contains" },
  ];
  assert.equal(validateFilterRows(emptyEquality).e1, "ruleForm.filterValueRequired");

  assert.deepEqual(validateFilterRows([makeFilterRow("statement", "", "single")]), {});
  assert.deepEqual(validateFilterRows([{ ...makeFilterRow("statement", " ", "m"), op: "not_contains" }]), {
    m: "ruleForm.filterValueRequired",
  });
});

test("summary renders condition arrays readably", () => {
  assert.deepEqual(
    filterSummaryParts({ statement: [{ contains: "DELETE" }, { not_contains: "WHERE" }] }),
    ["statement contains DELETE and does not contain WHERE"]
  );
  const esLabels = {
    eq: "igual",
    contains: "contiene",
    prefix: "empieza con",
    suffix: "termina con",
    ne: "distinto",
    not_contains: "no contiene",
    not_prefix: "no empieza con",
    not_suffix: "no termina con",
    in: "en lista",
    not_in: "no está en la lista",
  };
  assert.deepEqual(
    filterSummaryParts(
      { statement: [{ contains: "DELETE" }, { not_contains: "WHERE" }] },
      (op) => esLabels[op],
      "y"
    ),
    ["statement contiene DELETE y no contiene WHERE"]
  );
  assert.deepEqual(
    filterSummaryParts({ database: [{ in: ["orders", "sales"] }, { not_in: ["tmp"] }] }),
    ["database in (orders, sales) and not in (tmp)"]
  );
  assert.deepEqual(filterSummaryParts({ statement: [{ unknown: "x" }] }), [
    'statement=[{"unknown":"x"}]',
  ]);
});

test("contains_any loads as an editable condition and survives adding another statement condition", () => {
  const next = ids();
  const { rows, preserved } = rowsFromFilter({ statement: { contains_any: ["sp_configure", "reconfigure"] } }, next);
  assert.deepEqual(preserved, {});
  assert.deepEqual(validateFilterRows(rows), {});
  const more = addCondition(rows, rows[0].id, next);
  more[1] = { ...more[1], op: "contains", value: "x" };
  assert.deepEqual(composeAlarmFilter(more, preserved), {
    statement: [{ contains_any: ["sp_configure", "reconfigure"] }, { contains: "x" }],
  });
});

test("untouched conditions are sent back verbatim, spaces and commas included", () => {
  const filter = {
    statement: [{ contains: "login" }, { contains_any: ["create", "a, b"] }, { not_contains: " user " }],
    principal: { not_in: ["DOM, a"] },
    object: " x ",
  };
  const { rows, preserved } = rowsFromFilter(filter, ids());
  assert.deepEqual(composeAlarmFilter(rows, preserved), filter);
  const edited = rows.map((row) => (row.op === "not_contains" ? { ...row, value: " role " } : row));
  assert.deepEqual(composeAlarmFilter(edited, preserved).statement[2], { not_contains: "role" });
});

test("a field with a condition the form cannot show is not offered for new conditions", () => {
  const { rows, preserved } = rowsFromFilter({ statement: { regex: "x" }, action: "a" }, ids());
  assert.deepEqual([...usedFilterKeys(rows, preserved)].sort(), ["action", "statement"]);
});

test("contains_any is described in the rules table", () => {
  assert.deepEqual(filterSummaryParts({ statement: { contains_any: ["a", "b"] } }), ["statement contains any of (a, b)"]);
});
