import test from "node:test";
import assert from "node:assert/strict";

const {
  changeInfo,
  comparisonRows,
  decisionJump,
  decisionPayload,
  decisionStatusClass,
  decisionSubject,
  decisionsPath,
  exportPath,
  presetLabelKey,
  principalFilter,
  rangeLabelKey,
  reportBounds,
  reportFileName,
  reportPath,
  statusLabelKey,
  trendSeries,
  validateDecision,
  DECISION_COMMENT_MAX,
  REPORT_RANGES,
  RISK_PRESETS,
} = await import(new URL("../src/lib/reports.js", import.meta.url));

const NOW = Date.parse("2024-05-10T12:34:56Z");
const BOUNDS = { from: "2024-05-01T00:00:00Z", to: "2024-05-10T00:00:00Z" };

test("report ranges are hoy, 7 d, 30 d and custom", () => {
  assert.deepEqual(REPORT_RANGES, ["today", "7d", "30d", "custom"]);
  assert.deepEqual(
    RISK_PRESETS,
    [
      "brute_force_success",
      "off_hours_permission_change",
      "ddl_by_non_dba",
      "first_access_sensitive",
      "xp_cmdshell_use",
    ]
  );
});

test("range labels reuse the shared range keys", () => {
  assert.equal(rangeLabelKey("today"), "range.today");
  assert.equal(rangeLabelKey("7d"), "range.7d");
  assert.equal(rangeLabelKey("30d"), "range.30d");
  assert.equal(rangeLabelKey("custom"), "range.custom");
  assert.equal(rangeLabelKey("nope"), "range.today");
});

test("bounds for hoy start at UTC midnight of the current day", () => {
  assert.deepEqual(reportBounds("today", "", "", NOW), {
    from: "2024-05-10T00:00:00Z",
    to: "2024-05-10T12:34:56Z",
  });
});

test("bounds for 7 d and 30 d end now and start the same length before", () => {
  assert.deepEqual(reportBounds("7d", "", "", NOW), {
    from: "2024-05-03T12:34:56Z",
    to: "2024-05-10T12:34:56Z",
  });
  assert.deepEqual(reportBounds("30d", "", "", NOW), {
    from: "2024-04-10T12:34:56Z",
    to: "2024-05-10T12:34:56Z",
  });
});

test("custom bounds pass through and an unknown range falls back to hoy", () => {
  assert.deepEqual(reportBounds("custom", "2024-01-01", "2024-01-31", NOW), {
    from: "2024-01-01",
    to: "2024-01-31",
  });
  assert.deepEqual(reportBounds("custom", "", "", NOW), { from: "", to: "" });
  assert.deepEqual(reportBounds("nope", "", "", NOW), reportBounds("today", "", "", NOW));
});

test("the applied principal is trimmed and an empty value means no filter", () => {
  assert.equal(principalFilter("  dbo  "), "dbo");
  assert.equal(principalFilter("User_Dev_*"), "User_Dev_*");
  assert.equal(principalFilter(""), "");
  assert.equal(principalFilter("   "), "");
  assert.equal(principalFilter(undefined), "");
  assert.equal(principalFilter(null), "");
});

test("principal report path carries its own filters", () => {
  assert.equal(
    reportPath("principal", { principal: "dbo*", instance: "sql1" }, BOUNDS),
    "/api/reports/principal?from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&instance=sql1&principal=dbo*"
  );
});

test("instance report path never sends a principal", () => {
  assert.equal(
    reportPath("instance", { principal: "dbo", instance: "" }, BOUNDS),
    "/api/reports/instance?from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z"
  );
});

test("risk report path carries preset, timezone and dba", () => {
  assert.equal(
    reportPath(
      "risk",
      {
        instance: "sql1",
        preset: "off_hours_permission_change",
        timezone: "UTC",
        dba: "sa, dbo",
      },
      BOUNDS
    ),
    "/api/reports/risk?from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&instance=sql1&preset=off_hours_permission_change&timezone=UTC&dba=sa%2C+dbo"
  );
});

test("unknown report kinds are rejected", () => {
  assert.throws(() => reportPath("nope", {}, BOUNDS), /unknown report kind: nope/);
});

test("export path keeps the filters of the matching report", () => {
  assert.equal(
    exportPath("principal", "csv", { principal: "dbo", instance: "sql1" }, BOUNDS),
    "/api/reports/export?kind=principal&format=csv&from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&instance=sql1&principal=dbo"
  );
  assert.equal(
    exportPath("trends", "pdf", { principal: "dbo", instance: "sql1", preset: "xp_cmdshell_use" }, BOUNDS),
    "/api/reports/export?kind=trends&format=pdf&from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&instance=sql1"
  );
});

test("decision subjects follow the report identity", () => {
  assert.equal(decisionSubject("principal", { principal: "dbo" }), "dbo");
  assert.equal(decisionSubject("instance", { instance: "sql1" }), "sql1");
  assert.equal(decisionSubject("instance", { instance: "" }), "*");
  assert.equal(decisionSubject("risk", { preset: "xp_cmdshell_use" }), "xp_cmdshell_use");
  assert.equal(decisionSubject("nope", {}), "");
});

test("a decision jumps back to its report", () => {
  assert.deepEqual(decisionJump({ scope: "principal", subject: "dbo" }), {
    tab: "principal",
    patch: { principal: "dbo" },
  });
  assert.deepEqual(decisionJump({ scope: "instance", subject: "sql1" }), {
    tab: "instance",
    patch: { instance: "sql1" },
  });
  assert.deepEqual(decisionJump({ scope: "instance", subject: "*" }), {
    tab: "instance",
    patch: { instance: "" },
  });
  assert.deepEqual(decisionJump({ scope: "risk", subject: "ddl_by_non_dba" }), {
    tab: "risk",
    patch: { preset: "ddl_by_non_dba" },
  });
  assert.equal(decisionJump({ scope: "nope", subject: "x" }), null);
});

test("decision validation requires a known status and a bounded comment", () => {
  assert.deepEqual(validateDecision({ status: "revisado", comment: "  ok  " }), {
    ok: true,
    status: "revisado",
    comment: "ok",
  });
  assert.deepEqual(validateDecision({ status: "", comment: "" }), {
    ok: false,
    error: "reports.decision.errorStatus",
  });
  assert.deepEqual(validateDecision({ status: "nope", comment: "" }), {
    ok: false,
    error: "reports.decision.errorStatus",
  });
  const long = "x".repeat(DECISION_COMMENT_MAX + 1);
  assert.deepEqual(validateDecision({ status: "justificado", comment: long }), {
    ok: false,
    error: "reports.decision.errorComment",
  });
  assert.equal(
    validateDecision({ status: "justificado", comment: "x".repeat(DECISION_COMMENT_MAX) }).ok,
    true
  );
  // The server counts characters (runes), not UTF-16 code units.
  assert.equal(
    validateDecision({ status: "revisado", comment: "🚀".repeat(DECISION_COMMENT_MAX) }).ok,
    true
  );
  assert.equal(
    validateDecision({ status: "revisado", comment: "🚀".repeat(DECISION_COMMENT_MAX + 1) }).ok,
    false
  );
});

test("decision payload sends the range only when both bounds exist", () => {
  assert.deepEqual(
    decisionPayload({
      scope: "principal",
      subject: "dbo",
      status: "requiere_accion",
      comment: " review ",
      from: "2024-05-01",
      to: "2024-05-10",
    }),
    {
      scope: "principal",
      subject: "dbo",
      status: "requiere_accion",
      comment: "review",
      range_from: "2024-05-01",
      range_to: "2024-05-10",
    }
  );
  assert.deepEqual(
    decisionPayload({ scope: "risk", subject: "p", status: "revisado", comment: "", from: "x", to: "" }),
    { scope: "risk", subject: "p", status: "revisado", comment: "" }
  );
});

test("decisions path encodes filters and lets pending win over status", () => {
  assert.equal(decisionsPath(), "/api/reports/decisions");
  assert.equal(
    decisionsPath({ scope: "principal", subject: "dbo*", status: "revisado", limit: 100, offset: 20 }),
    "/api/reports/decisions?scope=principal&subject=dbo*&status=revisado&limit=100&offset=20"
  );
  assert.equal(
    decisionsPath({ status: "revisado", pending: true }),
    "/api/reports/decisions?pending=true"
  );
});

test("a missing previous count is reported as new instead of a percentage", () => {
  assert.deepEqual(changeInfo(null), { state: "new", text: "" });
  assert.deepEqual(changeInfo(0), { state: "flat", text: "0%" });
  assert.deepEqual(changeInfo(12.34), { state: "up", text: "+12.3%" });
  assert.deepEqual(changeInfo(-5), { state: "down", text: "-5%" });
  assert.deepEqual(changeInfo(10), { state: "up", text: "+10%" });
});

test("comparison rows cover the total and every category", () => {
  const rows = comparisonRows({
    total: 10,
    by_category: { login: 5, ddl: 0 },
    change_percent: { total: 20, login: -50, ddl: null },
  });
  assert.deepEqual(rows.map((row) => row.key), ["total", "login", "ddl", "dml", "permission", "admin"]);
  assert.deepEqual(rows[0], { key: "total", current: 10, change: 20 });
  assert.deepEqual(rows[1], { key: "login", current: 5, change: -50 });
  assert.deepEqual(rows[2], { key: "ddl", current: 0, change: null });
  assert.deepEqual(comparisonRows(null), []);
});

test("trend buckets become chart series with every category key", () => {
  const series = trendSeries([
    { t: "2024-05-01", total: 5, by_category: { login: 2, ddl: 1 } },
    { t: "2024-05-02", total: 0, by_category: {} },
  ]);
  assert.deepEqual(series[0], {
    t: "2024-05-01",
    total: 5,
    failed: 0,
    login: 2,
    ddl: 1,
    dml: 0,
    permission: 0,
    admin: 0,
    by_category: { login: 2, ddl: 1 },
  });
  assert.equal(series[1].t, "2024-05-02");
  assert.equal(series[1].login, 0);
  assert.deepEqual(trendSeries(null), []);
});

test("preset and status labels only exist for known values", () => {
  assert.equal(presetLabelKey("xp_cmdshell_use"), "reports.preset.xp_cmdshell_use");
  assert.equal(presetLabelKey("nope"), "");
  assert.equal(statusLabelKey("requiere_accion"), "reports.decision.status.requiere_accion");
  assert.equal(statusLabelKey("nope"), "");
});

test("decision status chips map to the three visual states", () => {
  assert.equal(decisionStatusClass("revisado"), "ok");
  assert.equal(decisionStatusClass("justificado"), "info");
  assert.equal(decisionStatusClass("requiere_accion"), "warn");
  assert.equal(decisionStatusClass("nope"), "");
});

test("report file name matches the server attachment name", () => {
  assert.equal(reportFileName("risk", "pdf", BOUNDS), "risk-2024-05-01-2024-05-10.pdf");
  // The server names files with the UTC day of each bound.
  const offset = { from: "2024-05-01T22:00:00-06:00", to: "2024-05-10T00:00:00Z" };
  assert.equal(reportFileName("trends", "csv", offset), "trends-2024-05-02-2024-05-10.csv");
});
