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
  bucketWindow,
  drillRange,
  instanceTruncation,
  reportZone,
  DEFAULT_TIMEZONE,
  reportFileName,
  reportPath,
  statusLabelKey,
  trendSeries,
  validateDecision,
  DECISION_COMMENT_MAX,
  REPORT_RANGES,
  RISK_PRESETS,
} = await import(new URL("../src/lib/reports.js", import.meta.url));

// Stubs for the modules that hold reactive state.
globalThis.$state = (value) => value;
const { bucketFullLabel, bucketTickLabel, fmtZoned } = await import(
  new URL("../src/lib/format.js", import.meta.url)
);

const BOUNDS = { range: "custom", from: "2024-05-01T00:00:00Z", to: "2024-05-10T00:00:00Z" };
const ZONE = "timezone=America%2FTegucigalpa";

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
    "/api/reports/principal?from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&timezone=America%2FTegucigalpa&instance=sql1&principal=dbo*"
  );
});

test("instance report path never sends a principal", () => {
  assert.equal(
    reportPath("instance", { principal: "dbo", instance: "" }, BOUNDS),
    "/api/reports/instance?from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&" + ZONE
  );
});

test("risk report path carries preset, timezone and dba", () => {
  assert.equal(
    reportPath(
      "risk",
      {
        instance: "sql1",
        preset: "off_hours_permission_change",
        dba: "sa, dbo",
      },
      { ...BOUNDS, timezone: "UTC" }
    ),
    "/api/reports/risk?from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&timezone=UTC&instance=sql1&preset=off_hours_permission_change&dba=sa%2C+dbo"
  );
});

test("unknown report kinds are rejected", () => {
  assert.throws(() => reportPath("nope", {}, BOUNDS), /unknown report kind: nope/);
});

test("export path keeps the filters of the matching report", () => {
  assert.equal(
    exportPath("principal", "csv", { principal: "dbo", instance: "sql1" }, BOUNDS),
    "/api/reports/export?kind=principal&format=csv&from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&timezone=America%2FTegucigalpa&instance=sql1&principal=dbo"
  );
  assert.equal(
    exportPath("trends", "pdf", { principal: "dbo", instance: "sql1", preset: "xp_cmdshell_use" }, BOUNDS),
    "/api/reports/export?kind=trends&format=pdf&from=2024-05-01T00%3A00%3A00Z&to=2024-05-10T00%3A00%3A00Z&timezone=America%2FTegucigalpa&instance=sql1"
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
    { t: "2024-05-01", end: "2024-05-02", total: 5, by_category: { login: 2, ddl: 1 } },
    { t: "2024-05-02", total: 0, by_category: {} },
  ]);
  assert.deepEqual(series[0], {
    t: "2024-05-01",
    end: "2024-05-02",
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

test("the default zone is America/Tegucigalpa and a named zone is kept", () => {
  assert.equal(DEFAULT_TIMEZONE, "America/Tegucigalpa");
  assert.equal(reportZone(""), "America/Tegucigalpa");
  assert.equal(reportZone(undefined), "America/Tegucigalpa");
  assert.equal(reportZone("America/Mexico_City"), "America/Mexico_City");
  assert.equal(reportZone(" UTC "), "UTC");
});

test("named ranges send range and timezone, never from or to", () => {
  const window = { range: "7d", from: "2024-05-01T00:00:00Z", to: "2024-05-10T00:00:00Z", timezone: "" };
  assert.equal(reportPath("instance", {}, window), "/api/reports/instance?range=7d&" + ZONE);
  assert.equal(
    exportPath("instance", "csv", {}, { range: "today", timezone: "America/Mexico_City" }),
    "/api/reports/export?kind=instance&format=csv&range=today&timezone=America%2FMexico_City"
  );
  assert.equal(reportPath("instance", {}, { range: "nope" }), "/api/reports/instance?range=today&" + ZONE);
});

test("file name of a named range uses the local days of the zone", () => {
  // 03:00 UTC on May 10 is still May 9 in Tegucigalpa.
  const now = Date.parse("2024-05-10T03:00:00Z");
  assert.equal(reportFileName("risk", "pdf", { range: "today" }, now), "risk-2024-05-09-2024-05-09.pdf");
  assert.equal(reportFileName("risk", "csv", { range: "7d" }, now), "risk-2024-05-03-2024-05-09.csv");
  assert.equal(reportFileName("trends", "csv", { range: "30d" }, now), "trends-2024-04-10-2024-05-09.csv");
  assert.equal(
    reportFileName("instance", "csv", { range: "today", timezone: "UTC" }, now),
    "instance-2024-05-10-2024-05-10.csv"
  );
  // The server rejects the zone; naming the file must not throw first.
  assert.equal(
    reportFileName("instance", "csv", { range: "today", timezone: "No/Zone" }, now),
    "instance-2024-05-10-2024-05-10.csv"
  );
});

test("file name of a custom range uses the UTC day of each bound", () => {
  assert.equal(reportFileName("risk", "pdf", BOUNDS), "risk-2024-05-01-2024-05-10.pdf");
  const offset = { range: "custom", from: "2024-05-01T22:00:00-06:00", to: "2024-05-10T00:00:00Z" };
  assert.equal(reportFileName("trends", "csv", offset), "trends-2024-05-02-2024-05-10.csv");
  // The server reads a date-only "to" as the end of that day.
  const days = { range: "custom", from: "2024-05-01", to: "2024-05-31" };
  assert.equal(reportFileName("trends", "csv", days), "trends-2024-05-01-2024-06-01.csv");
});

const RANGE = {
  from: "2024-05-01T16:00:00Z",
  to: "2024-05-10T18:30:00Z",
  timezone: "America/Tegucigalpa",
};

test("a drill-down opens the window the server resolved", () => {
  assert.deepEqual(drillRange(RANGE), { range: "custom", from: RANGE.from, to: RANGE.to });
});

test("a bucket drill-down ends at the bucket end, inside the report window", () => {
  // A 25 hour day: the end comes from the bucket, not from t + 86400.
  const long = { t: "2024-05-03T00:00:00-04:00", end: "2024-05-04T00:00:00-05:00" };
  assert.deepEqual(bucketWindow(long, RANGE), { range: "custom", from: long.t, to: long.end });
  const first = { t: "2024-05-01T00:00:00-06:00", end: "2024-05-02T00:00:00-06:00" };
  assert.deepEqual(bucketWindow(first, RANGE), { range: "custom", from: RANGE.from, to: first.end });
  const last = { t: "2024-05-10T00:00:00-06:00", end: "2024-05-11T00:00:00-06:00" };
  assert.deepEqual(bucketWindow(last, RANGE), { range: "custom", from: last.t, to: RANGE.to });
});

test("server bounds are shown in the report zone", () => {
  assert.match(fmtZoned("2024-05-10T03:00:00Z", "America/Tegucigalpa"), /09.*21:00:00/);
  assert.equal(fmtZoned("2024-05-10T03:00:00Z", "No/Zone"), "2024-05-10T03:00:00Z");
  assert.equal(fmtZoned("", "UTC"), "\u2014");
});

test("chart labels follow the offset of the bucket, not the browser", () => {
  const start = "2024-05-01T23:00:00+05:30";
  assert.equal(bucketTickLabel(start, 3600), "23:00");
  assert.match(bucketTickLabel("2024-05-02T00:00:00+05:30", 86400), /2/);
  assert.match(bucketFullLabel(start, 3600, "2024-05-02T00:00:00+05:30"), /01.*23:00\u201300:00 UTC\+05:30$/);
  // A repeated hour keeps both offsets apart and takes its end from the bucket.
  assert.match(
    bucketFullLabel("2024-11-03T01:00:00-05:00", 3600, "2024-11-03T01:00:00-06:00"),
    /01:00\u201301:00 UTC-05:00$/
  );
  // UTC buckets of other views read as before.
  assert.match(bucketFullLabel("2024-05-01T10:00:00Z", 3600), /10:00\u201311:00 UTC$/);
});

test("the per-instance breakdown reports its cut", () => {
  const by_instance = Array.from({ length: 100 }, (_, i) => ({ instance_id: "s" + i }));
  assert.deepEqual(
    instanceTruncation({ by_instance, by_instance_total: 130, by_instance_truncated: true }),
    { shown: 100, total: 130 }
  );
  assert.equal(instanceTruncation({ by_instance, by_instance_total: 100, by_instance_truncated: false }), null);
  assert.equal(instanceTruncation(null), null);
});

test("top lists say Top 10 and the truncation notice exists in ES and EN", async () => {
  const { t, setLocale } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));
  const tops = ["Actions", "Objects", "Databases", "Hosts", "Principals", "FailedPrincipals", "FailedActions"];
  for (const locale of ["es", "en"]) {
    setLocale(locale);
    for (const top of tops) assert.match(t("reports.top" + top), /Top 10/, locale + " " + top);
    const notice = t("reports.byInstanceTruncated", { shown: 100, total: 130 });
    assert.match(notice, locale === "es" ? /100 de 130/ : /100 of 130/);
  }
});

test("risk reasons are Spanish only in the Spanish UI", async () => {
  const { reasonText } = await import(new URL("../src/lib/reports.js", import.meta.url));
  const row = { reason: "xp_cmdshell action", reason_es: "Acción xp_cmdshell" };
  assert.equal(reasonText(row, "es"), "Acción xp_cmdshell");
  assert.equal(reasonText(row, "en"), "xp_cmdshell action");
  assert.equal(reasonText({ reason: "xp_cmdshell action" }, "es"), "xp_cmdshell action");
});

test("the risk count names the limit and uses the singular for one match", async () => {
  const { riskCountKey } = await import(new URL("../src/lib/reports.js", import.meta.url));
  const { t, setLocale } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));
  const text = (total, shown) => t(riskCountKey(total), { total, shown, limit: 500 });
  setLocale("es");
  assert.equal(text(1, 1), "1 coincidencia · 1 mostrada (límite 500)");
  assert.equal(text(0, 0), "0 coincidencias · 0 mostradas (límite 500)");
  assert.equal(text(600, 500), "600 coincidencias · 500 mostradas (límite 500)");
  setLocale("en");
  assert.equal(text(1, 1), "1 match · 1 shown (limit 500)");
  assert.equal(text(2, 2), "2 matches · 2 shown (limit 500)");
});
