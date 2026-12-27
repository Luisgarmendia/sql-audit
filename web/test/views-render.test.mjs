import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// i18n, auth and the platform zone hold reactive state.
globalThis.$state = (value) => value;

const lib = new URL("../src/lib/", import.meta.url);
const load = (name) => import(new URL(name, lib));

// The views fetch after mounting, which a server render never does. The test
// puts that fetched state in place of its initial value.
const SEEDS = {
  "NoiseView.svelte": {
    rules: "rules", rulesLoading: "loading", pending: "pending", suggestions: "suggestions",
    sugLoading: "sugLoading", overview: "overview", overviewLoading: "overviewLoading",
    tab: "tab", selectedField: "selectedField", valueFilter: "valueFilter",
  },
  "TimelineView.svelte": {
    result: "result", loading: "loading", error: "error", selectedId: "selectedId",
    principal: "principal", clientHost: "clientHost",
  },
  "IncidentDetail.svelte": { detail: "detail", breakdown: "breakdown", excluding: "excluding", events: "events" },
  "ExclusionBuilder.svelte": { preview: "preview", confirming: "confirming", saveError: "saveError" },
  "EventDrawer.svelte": { excluding: "excluding" },
  "DatabasesView.svelte": {
    inventoryDatabases: "inventory", inventoryLoading: "loading", selectedDb: "selected", tables: "tables",
    followedAll: "followed", collapsedGroups: "collapsedGroups", dbSearch: "dbSearch", stateFilter: "stateFilter",
    editingKey: "editingKey", formLabel: "formLabel", procSchema: "procSchema", procName: "procName",
    rowCounts: "rowCounts", rowCountsError: "rowCountsError", rowCountsBusy: "rowCountsBusy",
    scriptBusy: "scriptBusy", scriptError: "scriptError", scriptSaved: "scriptSaved",
    categoryOverride: "categoryOverride",
  },
  "FollowedProcedure.svelte": { summary: "procSummary", events: "procEvents" },
  "AgentActions.svelte": { data: "orders?.[agent.id]", confirming: "confirming", loadError: "loadError" },
  "RecommendedAlerts.svelte": { templates: "templates", supported: "supported" },
  "AgentsTable.svelte": { expanded: "expanded" },
  "IntegrityPanel.svelte": {
    loading: "loading", recon: "recon", seals: "seals", reconError: "reconError", sealsError: "sealsError",
    verifyResult: "verifyResult", verifyError: "verifyError", sealNotice: "sealNotice", sealError: "sealError",
    exportNotice: "exportNotice", exportError: "exportError", verifying: "verifying", sealBusy: "sealBusy",
    exportBusy: "exportBusy",
  },
  "EvidenceDialog.svelte": { error: "error", notice: "notice", busy: "busy" },
  "ReportSchedules.svelte": {
    schedules: "schedules", loading: "loading", error: "error", channels: "channels", channelsError: "channelsError",
    actionError: "actionError", notice: "notice", formOpen: "formOpen", editing: "editing", confirmId: "confirmId",
  },
  "ReportScheduleForm.svelte": {
    name: "name", kind: "kind", instance_id: "instance_id", principal: "principal", preset: "preset",
    range: "range", cadence: "cadence", weekday: "weekday", time_of_day: "time_of_day", format: "format",
    channel_ids: "channel_ids", enabled: "enabled", errors: "errors", saveError: "saveError",
  },
  "MaintenanceWindows.svelte": {
    windows: "windows", loading: "loading", error: "error", actionError: "actionError", notice: "notice",
    formOpen: "formOpen", editing: "editing", confirmId: "confirmId",
  },
  "MaintenanceWindowForm.svelte": {
    instance_id: "instance_id", starts_local: "starts_local", ends_local: "ends_local", note: "note",
    errors: "errors", saveError: "saveError",
  },
  "BackupSettings.svelte": {
    loaded: "loaded", loadError: "loadError", forbidden: "forbidden", schedule: "schedule", form: "form",
    errors: "errors", saving: "saving", saveError: "saveError", saveNotice: "saveNotice",
    runBusy: "runBusy", runError: "runError", runNotice: "runNotice",
    backups: "backups", backupsLoading: "backupsLoading", backupsError: "backupsError",
  },
  "TokensSettings.svelte": {
    loaded: "loaded", loadError: "loadError", forbidden: "forbidden", tokens: "tokens",
    loading: "loading", name: "name", scope: "scope", expiryMode: "expiryMode",
    expiresDays: "expiresDays", expiresAt: "expiresAt", errors: "errors", busy: "busy",
    actionError: "actionError", notice: "notice", secret: "secret", copied: "copied",
    confirmKey: "confirmKey",
  },
  "SessionsSettings.svelte": {
    loaded: "loaded", loadError: "loadError", forbidden: "forbidden", sessions: "sessions",
    loading: "loading", busy: "busy", actionError: "actionError", notice: "notice",
    confirmKey: "confirmKey",
  },
  "AuditLogSettings.svelte": {
    loaded: "loaded", loadError: "loadError", forbidden: "forbidden", entries: "entries",
    hasMore: "hasMore", loading: "loading", loadingMore: "loadingMore",
  },
  "Login.svelte": {
    mode: "mode", notConfigured: "notConfigured", username: "username", password: "password",
    value: "value", busy: "busy", rejected: "rejected", mfaStep: "mfaStep", code: "code",
  },
  "MfaSettings.svelte": {
    loaded: "loaded", loadError: "loadError", unavailable: "unavailable", mfa: "mfa",
    loading: "loading", confirmCode: "confirmCode", disableCode: "disableCode",
    confirmPassword: "confirmPassword", disablePassword: "disablePassword",
    errors: "errors", busy: "busy", actionError: "actionError", notice: "notice",
    enrollment: "enrollment", copied: "copied",
  },
  "SettingsView.svelte": {
    activeTab: "activeTab", storage: "storage", loading: "loading", shortcutsOpen: "shortcutsOpen",
  },
  "PortalTlsSettings.svelte": {
    loaded: "loaded", loading: "loading", loadError: "loadError", forbidden: "forbidden",
    tls: "tls", certPem: "certPem", keyPem: "keyPem", errors: "errors",
    busy: "busy", actionError: "actionError", notice: "notice",
  },
};

// A server render runs no handlers. For the flow tests the components hand
// theirs over, and their effects, to run against a fake server.
const EXPOSED = {
  "NoiseView.svelte": "toggleRule, startExclude, confirmExclude, cancelExclude, understand: () => (pending = { ...pending, understood: true }), pending: () => pending, loadOverview, overview: () => overview, tab: () => tab, selectField, setTab, loadSuggestions, loadRules",
  "TimelineView.svelte": "load, activateRow, rowKeydown, selectedId: () => selectedId, result: () => result, error: () => error, submit",
  "EventDrawer.svelte": "copySQL, copyGroupSQL, copyJSON, openTimeline, sqlCopied: () => sqlCopied, groupCopied: () => groupCopied",
  "EventsTable.svelte": "toggleGroup, groupExpanded, rowKeydown, onRowActivate",
  "RecommendedAlerts.svelte": "editActive",
  "ExclusionBuilder.svelte": "submit, understand: () => (understood = true), preview: () => preview, confirming: () => confirming",
  "DatabasesView.svelte": "toggleGroup, collapsed: () => collapsedGroups, saveFollow, followProcedure, unfollow, unfollowProcedure, toggleRowCounts, downloadRowCountsScript, rowCountsError: () => rowCountsError, scriptError: () => scriptError",
  "DatabasesTable.svelte": "groupKeydown, activateGroup",
  "IntegrityPanel.svelte": "verify, sealNow, exportSeals, reload, setAlive: (value) => { alive = value; }, verifyResult: () => verifyResult, sealNotice: () => sealNotice, verifyError: () => verifyError, sealError: () => sealError, exportNotice: () => exportNotice, exportError: () => exportError",
  "IncidentDetail.svelte": "downloadEvidence, actionError: () => actionError",
  "EvidenceDialog.svelte": "submit, error: () => error, notice: () => notice, range: () => ({ fromLocal, toLocal }), setRange: (a, b) => { fromLocal = a; toLocal = b; }",
  "ReportSchedules.svelte": "openNew, openEdit, closeForm, formSaved, loadSchedules, loadChannels, toggleSchedule, deleteSchedule, downloadLatest, schedules: () => schedules, actionError: () => actionError, notice: () => notice, loading: () => loading",
  "ReportScheduleForm.svelte": "submit, errors: () => errors, saveError: () => saveError, form: () => ({ name, kind, instance_id, principal, preset, range, cadence, weekday, time_of_day, format, channel_ids, enabled })",
  "MaintenanceWindows.svelte": "openNew, openEdit, closeForm, windowSaved, loadWindows, deleteWindow, windows: () => windows, actionError: () => actionError, notice: () => notice, loading: () => loading",
  "MaintenanceWindowForm.svelte": "submit, errors: () => errors, saveError: () => saveError, form: () => ({ instance_id, starts_local, ends_local, note })",
  "BackupSettings.svelte": "loadSchedule, loadBackups, reload, save, runBackup, schedule: () => schedule, form: () => form, errors: () => errors, saveError: () => saveError, saveNotice: () => saveNotice, runError: () => runError, runNotice: () => runNotice, backups: () => backups, backupsError: () => backupsError, forbidden: () => forbidden, loadError: () => loadError",
  "TokensSettings.svelte": "loadTokens, createToken, rotateToken, revokeToken, copySecret, dismissSecret, askConfirm, cancelConfirm, tokens: () => tokens, loaded: () => loaded, loading: () => loading, errors: () => errors, actionError: () => actionError, notice: () => notice, secret: () => secret, copied: () => copied, confirmKey: () => confirmKey, forbidden: () => forbidden, loadError: () => loadError",
  "SessionsSettings.svelte": "loadSessions, revokeSession, askConfirm, cancelConfirm, sessions: () => sessions, loaded: () => loaded, actionError: () => actionError, notice: () => notice, confirmKey: () => confirmKey, forbidden: () => forbidden, loadError: () => loadError",
  "AuditLogSettings.svelte": "loadAudit, refresh, loadMore, entries: () => entries, hasMore: () => hasMore, loaded: () => loaded, loadError: () => loadError, forbidden: () => forbidden, loading: () => loading, loadingMore: () => loadingMore",
  "Login.svelte": "submitDirectory, submit, switchMode, cancelMfa, setCode: (value) => { code = value; }, mfaStep: () => mfaStep, code: () => code, username: () => username, password: () => password, rejected: () => rejected, mode: () => mode",
  "MfaSettings.svelte": "loadMfa, enrollMfa, confirmMfa, disableMfa, copySecret, copyUri, copyCodes, dismissEnrollment, setConfirmCode: (value) => { confirmCode = value; }, setDisableCode: (value) => { disableCode = value; }, setConfirmPassword: (value) => { confirmPassword = value; }, setDisablePassword: (value) => { disablePassword = value; }, mfa: () => mfa, enrollment: () => enrollment, loaded: () => loaded, loading: () => loading, loadError: () => loadError, unavailable: () => unavailable, errors: () => errors, actionError: () => actionError, notice: () => notice, busy: () => busy, copied: () => copied, confirmCode: () => confirmCode, disableCode: () => disableCode, confirmPassword: () => confirmPassword, disablePassword: () => disablePassword",
  "Dashboard.svelte": "attention: () => attention, activateAttention, openMaintenance",
  "SettingsView.svelte": "selectTab, syncFromHash, toggleShortcuts, closeShortcuts, shortcutsKeydown, onWindowClick, activeTab: () => activeTab, shortcutsOpen: () => shortcutsOpen",
  "PortalTlsSettings.svelte": "loadTls, onCertFile, onKeyFile, submit, tls: () => tls, loaded: () => loaded, loading: () => loading, loadError: () => loadError, forbidden: () => forbidden, certPem: () => certPem, keyPem: () => keyPem, errors: () => errors, busy: () => busy, actionError: () => actionError, notice: () => notice",
};

function seeded(file) {
  let source = readFileSync(file, "utf8").replaceAll("\r\n", "\n");
  for (const [name, seed] of Object.entries(SEEDS[file.pathname.split("/").pop()] ?? {})) {
    const declaration = new RegExp(`let ${name} = \\$state\\((.*)\\);`);
    assert.match(source, declaration, name);
    source = source.replace(declaration, (_, initial) => `let ${name} = $state(globalThis.seed.${seed} ?? ${initial});`);
  }
  const name = file.pathname.split("/").pop();
  if (EXPOSED[name]) {
    source = source
      .replace("$effect(", "globalThis.effects?.push(")
      .replace("</script>", `globalThis.exposed = { ${EXPOSED[name]} };\n(globalThis.exposedByComponent ??= {})[${JSON.stringify(name)}] = globalThis.exposed;\n</script>`);
  }
  return source;
}

const modules = new Map();
async function moduleURL(file) {
  if (!modules.has(file.href)) {
    const { compile } = await import("svelte/compiler");
    let { code } = compile(seeded(file), { generate: "server" }).js;
    for (const [match, spec] of [...code.matchAll(/(?:from|import) ['"]([^'"]+)['"]/g)]) {
      const url = !spec.startsWith(".")
        ? import.meta.resolve(spec)
        : spec.endsWith(".svelte")
          ? await moduleURL(new URL(spec, file))
          : new URL(spec, file).href;
      code = code.replace(match, () => match.replace(spec, () => url));
    }
    modules.set(file.href, "data:text/javascript," + encodeURIComponent(code));
  }
  return modules.get(file.href);
}

const { auth } = await load("auth.svelte.js");
const { setLocale, dictionaries } = await load("i18n.svelte.js");
const { platformZone } = await load("platformZone.svelte.js");
const backupHelpers = await load("backup.js");

async function renderView(name, seed, props = {}, role = "admin", contentLocale = "es") {
  const { render } = await import("svelte/server");
  const { default: component } = await import(await moduleURL(new URL(name, lib)));
  globalThis.seed = seed;
  auth.role = role;
  setLocale(contentLocale);
  return render(component, { props }).body.replace(/<!--.*?-->/g, "");
}

const has = (html, ...parts) => parts.forEach((part) => assert.ok(html.includes(part), "missing: " + part));
const lacks = (html, ...parts) => parts.forEach((part) => assert.ok(!html.includes(part), "unexpected: " + part));
const paneOf = (html) => {
  const at = html.indexOf('id="settings-pane"');
  assert.ok(at >= 0, "missing settings pane");
  return html.slice(at);
};

const inv = (database_name, status, extra = {}) => ({
  instance_id: "i1", database_name, status, tables: 0, columns: 0, updated_at: "",
  reported_at: status === "unknown" ? null : "2026-05-01T10:00:00Z", ...extra,
});
const inventory = [
  inv("ventas", "read", { tables: 2, columns: 9, updated_at: "2026-05-01T10:00:00Z" }),
  inv("cerrada", "no_permission", { tables: 4, columns: 8, updated_at: "2026-03-01T10:00:00Z" }),
  inv("apagada", "offline"),
  inv("master", "system"),
  inv("rota", "error"),
  { ...inv("vieja", "unknown"), instance_id: "i2" },
];
const databases = [{ instance_id: "i1", database_name: "borrada", event_count: 3, last_event_at: "2026-05-01T09:00:00Z" }];
const wired = { onScripts: () => {}, onReadNow: () => {} };

test("databases view lists every state with its counts and links", async () => {
  const html = await renderView("DatabasesView.svelte", { inventory, loading: false }, { databases, ...wired });
  has(html, "1 leídas · 3 no legibles · 1 de sistema · 1 sin informar", "ventas", "cerrada", "apagada", "master", "rota", "vieja", "borrada",
    "sin permiso", "fuera de línea", "error de lectura", "sin informar", "fuera de la última lista", "No es un fallo",
    "inventario del", "Script de permisos", "Leer bases ahora", '<option value="unreadable"');
});

// Keep the databases view grouped by instance; the block below covers expansion.
test("databases view gives viewers no read-now link", async () => {
  const html = await renderView("DatabasesView.svelte", { inventory, loading: false }, { databases, ...wired }, "viewer");
  has(html, "sin permiso");
  lacks(html, ">Leer bases ahora</button>");
});

test("databases view works with an older server, while loading and empty", async () => {
  const old = [{ instance_id: "i1", database_name: "ventas", tables: 1, columns: 2, updated_at: "2026-05-01T10:00:00Z" }];
  const html = await renderView("DatabasesView.svelte", { inventory: old, loading: false }, { databases, ...wired });
  has(html, "ventas", "borrada", "sin inventario");
  lacks(html, "de sistema", "<select", "state-cell");
  has(await renderView("DatabasesView.svelte", {}), "skeleton-row");
  has(await renderView("DatabasesView.svelte", { inventory: [], loading: false }), "Aún no hay bases de datos");
});

test("databases view shows the tables of an opened database", async () => {
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const tables = [{ key: "k", schema_name: "dbo", table_name: "clientes", columns: [], followed: null }];
  const html = await renderView("DatabasesView.svelte", { inventory, loading: false, selected, tables });
  has(html, "dbo.clientes");
});

const instancesInfo = [
  { id: "i1", name: "SQL 01", categories: ["login", "dml"], agent_last_seen_at: "2026-05-01T10:00:00Z" },
];
const followedAll = [
  {
    instance_id: "i1", database_name: "ventas", schema_name: "dbo", table_name: "clientes", object_type: "table",
    label: "", created_at: "2026-05-01T10:00:00Z", updated_at: "2026-05-01T10:00:00Z", status: "covered", last_event_at: null, events_since_followed: 0,
  },
  {
    instance_id: "i1", database_name: "ventas", schema_name: "dbo", table_name: "sp_ActualizaVentas", object_type: "procedure",
    label: "", created_at: "2026-05-01T10:00:00Z", updated_at: "2026-05-01T10:00:00Z", status: "covered", last_event_at: "2026-05-01T10:02:00Z", events_since_followed: 4,
  },
];
const procSummary = {
  range: "24h", events: 4, last_event_at: "2026-05-01T10:02:00Z",
  by_action: [{ action: "EXECUTE", count: 4 }],
  by_principal: [{ principal: "usuario1", count: 3 }, { principal: "usuario2", count: 1 }],
};
const procEvents = [
  { id: "e1", occurred_at: "2026-05-01T10:02:00Z", principal: "usuario1", application_name: "Reporting", success: true },
  { id: "e2", occurred_at: "2026-05-01T10:01:00Z", principal: "usuario2", application_name: "SSMS", success: false },
];
const testNow = Date.parse("2026-05-01T10:05:00Z");

test("databases view groups by instance and opens the database inline with tables and followed procedures", async () => {
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const tables = [{
    key: "k", schema_name: "dbo", table_name: "clientes", columns: [],
    followed: { object_type: "table", status: "covered", label: "", actions: ["SELECT"] },
  }];
  const html = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables, followed: followedAll, procSummary, procEvents },
    { databases, instances: instancesInfo, now: testNow, ...wired }
  );
  has(html, 'class="group-row"', 'role="button"', 'tabindex="0"', 'aria-expanded="true"', "SQL 01", "6 bases", "2 seguidos",
    "Tablas de ventas", "Procedimientos seguidos", "dbo.sp_ActualizaVentas", "ejecuciones 24 h", "última actividad", "cuentas",
    "Ver todos los eventos", "Dejar de seguir", "Seguir un procedimiento", 'value="dbo"', "sp_CierraMes",
    "usuario1", "Reporting", "éxito", "falló", "dbo.clientes", "auditoría general", "ddl");
  assert.match(html, /followed-count[^>]*>\s*2\s*</);
  lacks(html, "Descargar script", "Script guardado", "Aplique el script", "Aplica el script", "tables.script");
  has(html, "Registrar filas y duración", "Coste:", "BATCH_COMPLETED", "valores literales");
});

test("databases view shows the missing dml category notice and per-instance agent state", async () => {
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const html = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], followed: [] },
    { databases, instances: [{ id: "i1", name: "SQL 01", categories: ["login"], agent_status: "offline" }], now: testNow, ...wired }
  );
  has(html, "no audita", "dml", "ddl", "categorías auditadas", "sin conexión");
});

test("instance group rows expand by default and collapse with click, Enter or Space", async () => {
  const expanded = await renderView("DatabasesView.svelte", { inventory, loading: false }, { databases, ...wired, instances: instancesInfo });
  has(expanded, 'class="group-row"', 'aria-expanded="true"', "ventas", "vieja");
  const collapsed = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, collapsedGroups: { i1: true } },
    { databases, ...wired, instances: instancesInfo }
  );
  has(collapsed, 'aria-expanded="false"', "SQL 01", "vieja");
  lacks(collapsed, "ventas", "borrada");

  const calls = [];
  globalThis.exposed = undefined;
  await renderView("DatabasesTable.svelte", {}, {
    groups: [{ instance_id: "i1", name: "SQL 01", info: null, rows: [], read: 0 }],
    loading: false, now: testNow, collapsedGroups: {}, onToggleGroup: (id) => calls.push(id),
  });
  const table = globalThis.exposedByComponent["DatabasesTable.svelte"];
  table.activateGroup("i1");
  table.groupKeydown({ key: "Enter", preventDefault() {} }, "i1");
  table.groupKeydown({ key: " ", preventDefault() {} }, "i1");
  table.groupKeydown({ key: "Tab", preventDefault() {} }, "i1");
  assert.deepEqual(calls, ["i1", "i1", "i1"]);
});

test("search and state filter work across instance groups", async () => {
  const searched = await renderView("DatabasesView.svelte", { inventory, loading: false, dbSearch: "vieja" }, { databases, ...wired });
  has(searched, "i2", "vieja", 'class="group-row"');
  lacks(searched, "ventas", "borrada", "i1");

  const byInstance = await renderView("DatabasesView.svelte", { inventory, loading: false, dbSearch: "i1" }, { databases, ...wired });
  has(byInstance, "ventas", "borrada");
  lacks(byInstance, "vieja", "i2");

  const byState = await renderView("DatabasesView.svelte", { inventory, loading: false, stateFilter: "offline" }, { databases, ...wired });
  has(byState, "apagada");
  lacks(byState, "ventas", "vieja");
});

test("following a table uses the label form without table action checkboxes or scripts", async () => {
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const tables = [{ key: "k", schema_name: "dbo", table_name: "clientes", columns: [], followed: null }];
  const html = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables, editingKey: "k" },
    { databases, ...wired }
  );
  has(html, "Seguir · dbo.clientes", "etiqueta");
  lacks(html, ">SELECT<", ">INSERT<", ">UPDATE<", ">DELETE<", "Descargar script", "Aplique el script");
});

test("row counts in the database detail show cost, pending script, applied batch time and admin gating", async () => {
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const off = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], rowCounts: [] },
    { databases, ...wired, instances: instancesInfo, now: testNow }
  );
  has(off, "Registrar filas y duración", "Coste:", "dml", "admin", "otras aplicaciones", "valores literales",
    "permanece en la especificación", "DBA");
  lacks(off, "falta ejecutar el script", "Descargar script para el DBA");
  assert.match(off, /<input[^>]*type="checkbox"(?![^>]*checked)/);

  const pendingItem = { instance_id: "i1", database_name: "ventas", enabled: true, script_applied: false, last_batch_at: null };
  const pending = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], rowCounts: [pendingItem] },
    { databases, ...wired, instances: instancesInfo, now: testNow }
  );
  has(pending, "falta ejecutar el script", "Descargar script para el DBA", "estado OFF", "BATCH_COMPLETED_GROUP");
  assert.match(pending, /<input[^>]*type="checkbox"[^>]*checked/);
  const viewer = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], rowCounts: [pendingItem] },
    { databases, ...wired, instances: instancesInfo, now: testNow },
    "viewer"
  );
  assert.match(viewer, /<input[^>]*type="checkbox"[^>]*disabled/);

  const appliedItem = { instance_id: "i1", database_name: "ventas", enabled: true, script_applied: true, last_batch_at: "2026-05-01T10:00:00Z" };
  const applied = await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], rowCounts: [appliedItem] },
    { databases, ...wired, instances: instancesInfo, now: testNow }
  );
  has(applied, "activo", "último lote", "hace 5 min", "Descargar script para el DBA");
  lacks(applied, "falta ejecutar el script");
});

test("toggling row counts PUTs the database and surfaces the server dml error", async () => {
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (path === "/api/row-counts" && method === "PUT") {
      return { ok: false, status: 409, json: async () => ({ error: "dml category is required before enabling row counts: enable dml first" }) };
    }
    return { ok: true, status: 200, json: async () => ({ items: [] }) };
  };
  await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], rowCounts: [] },
    { databases, ...wired, instances: instancesInfo, now: testNow }
  );
  const view = globalThis.exposedByComponent["DatabasesView.svelte"];
  const target = { checked: true };
  await view.toggleRowCounts({ currentTarget: target });
  assert.deepEqual(calls.at(-1), {
    method: "PUT", path: "/api/row-counts",
    body: { instance_id: "i1", database_name: "ventas", enabled: true },
  });
  assert.match(view.rowCountsError(), /dml category is required before enabling row counts: enable dml first/);
  assert.equal(target.checked, false);
});

test("query result block shows linked rows, duration, ordered tables and the unlinked message", async () => {
  const linked = {
    id: "e1", action: "SELECT", success: true, raw: { host_name: "WEB01", affected_rows: 0, response_rows: 0, duration_milliseconds: 0 },
    query_result: { rows_returned: 7, rows_affected: 5, duration_ms: 1000, tables: ["dbo.A", "dbo.B"], batch_id: "b1", batch_occurred_at: "2026-05-01T10:00:00Z" },
  };
  const html = await renderView("EventDrawer.svelte", {}, { event: linked, now: 0 });
  has(html, "Resultado de la consulta", "7", "filas devueltas", "5", "filas afectadas", "Duración: 1,000 ms", "Tablas tocadas", "dbo.A", "dbo.B");
  assert.ok(html.indexOf("dbo.A") < html.indexOf("dbo.B"));
  lacks(html, "SQL Server no informa este dato");

  const batch = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "b1", action: "BATCH_COMPLETED", success: true,
      raw: { affected_rows: 5, response_rows: 7, duration_milliseconds: 1000, host_name: "WEB01" },
      query_result: { rows_returned: 7, rows_affected: 5, duration_ms: 1000, tables: ["dbo.A", "dbo.B"] },
    },
    now: 0,
  });
  has(batch, "Resultado de la consulta", "Filas afectadas", "Filas devueltas", "Duración (ms)", "1,000 ms");

  const returnedOnly = await renderView("EventDrawer.svelte", {}, {
    event: { id: "e2", action: "SELECT", query_result: { rows_returned: 1284, rows_affected: 0, duration_ms: 12, tables: ["dbo.T"] } },
    now: 0,
  });
  has(returnedOnly, "1,284", "filas devueltas", "Duración: 12 ms");
  lacks(returnedOnly, "filas afectadas");

  const unlinked = await renderView("EventDrawer.svelte", {}, {
    event: { id: "e3", action: "SELECT", query_result: { unlinked: "ambiguous" } },
    now: 0,
  });
  has(unlinked, "Resultado de la consulta", "No se pudo determinar a qué lote corresponde");
  lacks(unlinked, "filas devueltas", "Duración:", "Tablas tocadas");
});

test("event list and incident table show the rows chip with duration on hover, hidden when unlinked", async () => {
  const rows = {
    items: [
      { id: "e1", occurred_at: "2026-05-01T10:00:00Z", category: "dml", action: "SELECT", principal: "ana", instance_id: "i1", database_name: "ventas", success: true, sequence_no: 1, query_rows: 1284, query_ms: 1000 },
      { id: "e2", occurred_at: "2026-05-01T10:01:00Z", category: "dml", action: "SELECT", principal: "ana", instance_id: "i1", database_name: "ventas", success: true, sequence_no: 2, query_unlinked: true },
    ],
    total: 2, limit: 50, offset: 0,
  };
  const html = await renderView("EventsTable.svelte", {}, {
    rows, loading: false, now: testNow,
    selectedId: null, expandedId: null, detail: null, detailLoading: false, detailError: "",
    hasActiveFilters: false, query: "", onClearFilters() {}, onRowActivate() {}, onRetryDetail() {},
  });
  has(html, "1,284 filas", 'title="Duración: 1,000 ms"');
  assert.equal(html.split("1,284 filas").length - 1, 1);

  const inc = { id: "n1", status: "open", opened_at: "2026-05-01T09:00:00Z", rule: { name: "r", filter: {}, threshold: 1 }, group: {}, rule_id: "r1" };
  const incidentHtml = await renderView("IncidentDetail.svelte", {
    detail: inc, breakdown: { tops: {} },
    events: { items: [{ id: "e1", occurred_at: "2026-05-01T10:00:00Z", principal: "ana", action: "SELECT", object_name: "dbo.T", success: true, query_rows: 1284, query_ms: 1000 }], total: 1, limit: 25, offset: 0 },
  }, { id: "n1", now: testNow });
  has(incidentHtml, "1,284 filas", 'title="Duración: 1,000 ms"');
});

const groupedEventRows = {
  items: [
    {
      id: "b1", occurred_at: "2026-05-01T10:00:00Z", category: "admin", action: "BATCH_COMPLETED",
      principal: "ana", instance_id: "i1", database_name: "App", success: true, sequence_no: 10,
      group_id: "b1", group_role: "parent", group_link: "linked", group_count: 2,
      children_total: 2, children_truncated: false, split_part: false,
      statement: "SELECT * FROM dbo.A; SELECT * FROM dbo.B",
      children: [
        {
          id: "a1", occurred_at: "2026-05-01T09:59:00Z", category: "dml", action: "SELECT",
          principal: "ana", instance_id: "i1", database_name: "App", client_host: "PC-01",
          object_name: "dbo.A", success: true, sequence_no: 7, split_part: false,
          statement: "SELECT * FROM dbo.A", group_id: "b1", group_role: "child", group_link: "linked",
        },
        {
          id: "a2", occurred_at: "2026-05-01T09:59:30Z", category: "dml", action: "SELECT",
          principal: "luis", instance_id: "i1", database_name: "App", client_host: "PC-02",
          object_name: "dbo.B", success: false, sequence_no: 8, split_part: true,
          statement: "SELECT * FROM dbo.B", group_id: "b1", group_role: "child", group_link: "linked",
        },
      ],
    },
    {
      id: "l1", occurred_at: "2026-05-01T09:00:00Z", category: "login", action: "LOGIN_SUCCESS",
      principal: "ana", instance_id: "i1", database_name: null, success: true, sequence_no: 1,
      group_id: "l1", group_role: "standalone", group_link: "missing", group_count: 0,
      children_total: 0, children_truncated: false, split_part: false, statement: null,
    },
  ],
  total: 2, limit: 50, offset: 0,
};

const tableProps = (extra = {}) => ({
  rows: groupedEventRows, loading: false, now: testNow,
  selectedId: null, expandedId: null, detail: null, detailLoading: false, detailError: "",
  hasActiveFilters: false, query: "", onClearFilters() {}, onRowActivate() {}, onRetryDetail() {},
  expandedGroups: {}, onToggleGroup() {},
  ...extra,
});

test("grouped event list shows one parent row with count and expandable indented children", async () => {
  const collapsed = await renderView("EventsTable.svelte", {}, tableProps());
  has(collapsed, "BATCH_COMPLETED", "2 sentencias", "Mostrar u ocultar las 2 sentencias hijas", 'aria-expanded="false"', "LOGIN_SUCCESS");
  lacks(collapsed, 'class="event-row child-row"', 'data-row="a1"', "SELECT * FROM dbo.A", "↳");
  assert.equal(collapsed.split("class=\"split-part\"").length - 1, 0);

  const expanded = await renderView("EventsTable.svelte", {}, tableProps({ expandedGroups: { b1: true } }));
  has(expanded, 'aria-expanded="true"', 'class="event-row child-row"', 'data-row="a1"', 'data-row="a2"',
    "↳", "dbo.A", "SELECT * FROM dbo.A", "dbo.B", "SELECT * FROM dbo.B", "PC-01", "éxito", "fallido");
  assert.equal(expanded.split("class=\"split-part\"").length - 1, 1, "only the split child shows the split marker");
  has(expanded, 'title="Sentencia partida: el SQL está dividido en varias filas de auditoría"');
});

test("grouped event list toggles groups and activates parent or child rows", async () => {
  const toggles = [];
  const activated = [];
  await renderView("EventsTable.svelte", {}, tableProps({ onToggleGroup: (id) => toggles.push(id), onRowActivate: (item) => activated.push(item.id) }));
  const view = globalThis.exposedByComponent["EventsTable.svelte"];
  view.toggleGroup(groupedEventRows.items[0]);
  assert.deepEqual(toggles, ["b1"]);
  assert.equal(view.groupExpanded(groupedEventRows.items[0]), false);
  const target = {};
  const keyEvent = { key: "Enter", target, currentTarget: target, preventDefault() {}, stopPropagation() {} };
  view.rowKeydown(keyEvent, groupedEventRows.items[0].children[1]);
  assert.deepEqual(activated, ["a2"]);
  const otherTarget = {};
  view.rowKeydown({ key: "Enter", target: otherTarget, currentTarget: target, preventDefault() {}, stopPropagation() {} }, groupedEventRows.items[0]);
  assert.deepEqual(activated, ["a2"], "key events from nested controls do not activate the row");
});

test("grouped event list shows the truncated children notice and link warnings", async () => {
  const rows = {
    items: [{
      ...groupedEventRows.items[0],
      id: "big", group_id: "big", group_link: "ambiguous",
      children_total: 5, children_truncated: true,
    }],
    total: 1, limit: 50, offset: 0,
  };
  const html = await renderView("EventsTable.svelte", {}, tableProps({ rows, expandedGroups: { big: true } }));
  has(html, "Mostrando 2 de 5 sentencias hijas.", "Abre el detalle o acota los filtros para ver el resto.", "agrupación ambigua");
  lacks(html, "lote no encontrado");

  const missing = await renderView("EventsTable.svelte", {}, tableProps({
    rows: { items: [{ ...groupedEventRows.items[0], group_link: "missing" }], total: 1, limit: 50, offset: 0 },
  }));
  has(missing, "lote no encontrado");
});

test("scan-capped notice localizes ES and EN with a status role", async () => {
  const rows = { ...groupedEventRows, scan_capped: true };
  const es = await renderView("EventsTable.svelte", {}, tableProps({ rows }));
  has(es, 'class="scan-capped-notice"', 'role="status"',
    "Se agruparon solo los eventos más recientes. Afiná los filtros o usá Vista plana.");
  const en = await renderView("EventsTable.svelte", {}, tableProps({ rows }), "admin", "en");
  has(en, 'class="scan-capped-notice"', 'role="status"',
    "Only the most recent events were grouped. Narrow the filters or use Flat view.");
});

test("scan-capped notice hides when the response is false or absent and in flat mode", async () => {
  const message = "Se agruparon solo los eventos más recientes. Afiná los filtros o usá Vista plana.";
  const exactRows = { ...groupedEventRows, scan_capped: false };
  const exact = await renderView("EventsTable.svelte", {}, tableProps({ rows: exactRows }));
  lacks(exact, 'class="scan-capped-notice"', message);
  const absent = await renderView("EventsTable.svelte", {}, tableProps({ rows: { ...groupedEventRows } }));
  lacks(absent, 'class="scan-capped-notice"', message);
  const flat = await renderView("EventsTable.svelte", {}, tableProps({
    rows: { ...groupedEventRows, scan_capped: true }, grouped: false,
  }));
  lacks(flat, 'class="scan-capped-notice"', message);
});

test("split marker appears only when the API marks split_part, never from time and session", async () => {
  const rows = {
    items: [
      { id: "s1", occurred_at: "2026-05-01T10:00:00Z", session_id: "s1", category: "dml", action: "SELECT", principal: "ana", instance_id: "i1", success: true, sequence_no: 1, split_part: true, statement: "SELECT 1" },
      { id: "s2", occurred_at: "2026-05-01T10:00:00Z", session_id: "s1", category: "dml", action: "SELECT", principal: "ana", instance_id: "i1", success: true, sequence_no: 2, split_part: false, statement: "SELECT 2" },
      { id: "s3", occurred_at: "2026-05-01T10:00:00Z", session_id: "s1", category: "dml", action: "SELECT", principal: "ana", instance_id: "i1", success: true, sequence_no: 3 },
    ],
    total: 3, limit: 50, offset: 0,
  };
  const html = await renderView("EventsTable.svelte", {}, tableProps({ rows }));
  assert.equal(html.split('class="split-part"').length - 1, 1);
  has(html, "sentencia partida");
});

test("event detail shows complete SQL by default with copy, truncation and incomplete warnings", async () => {
  const event = {
    id: "s1", occurred_at: "2026-05-01T10:00:00Z", received_at: "2026-05-01T10:00:01Z",
    instance_id: "i1", database_name: "ventas", engine: "sql_server", category: "dml", action: "SELECT",
    principal: "ana", client_host: "PC-01", success: true, severity: "info", session_id: "s1", sequence_no: 1,
    statement: "SELECT * FROM dbo.T [truncated]", split_part: true,
    statement_incomplete: true, missing_parts: [{ from: 2, to: 2 }], missing_end: true,
    joined_statement: "SELECT * FROM dbo.T WHERE id = 1",
    parts: [
      { id: "s1", sequence_no: 1, statement: "SELECT * FROM dbo.T ", is_this: true, offset: 0, length: 20 },
      { id: "s2", sequence_no: 2, statement: "WHERE id = 1", is_this: false, offset: 20, length: 12 },
    ],
  };
  const html = await renderView("EventDrawer.svelte", {}, { event, now: testNow });
  has(html, "SQL completo", "Copiar SQL", "SQL incompleto", "SELECT * FROM dbo.T WHERE id = 1",
    "Faltan partes de esta sentencia (2)", "También puede faltar el final.",
    "Partes de la sentencia (2)", "Parte 1/2", "Parte 2/2", "bytes 0–20 del SQL completo",
    "bytes 20–32 del SQL completo", "este evento", "SQL de la parte 1 de 2",
    "Reconstruida a partir de 2 registros de auditoría");
  lacks(html, "Ver sentencia unida");

  const truncated = await renderView("EventDrawer.svelte", {}, {
    event: { id: "t1", action: "SELECT", success: true, statement: "SELECT 1 [truncated]" },
    now: testNow,
  });
  has(truncated, "truncada", "SELECT 1 [truncated]");
});

test("event detail renders reconstructed SQL once and omits duplicated part bodies", async () => {
  const event = {
    id: "s1", occurred_at: "2026-05-01T10:00:00Z", category: "dml", action: "SELECT",
    principal: "ana", success: true,
    statement: "SELECT * FROM dbo.T [truncated]", split_part: true,
    statement_incomplete: true, missing_parts: [{ from: 3, to: 3 }],
    joined_statement: "SELECT * FROM dbo.T WHERE id = 1",
    parts: [
      { id: "s1", sequence_no: 1, statement: "SELECT * FROM dbo.T ", is_this: true, offset: 0, length: 20 },
      { id: "s2", sequence_no: 2, statement: "WHERE id = 1", is_this: false, offset: 20, length: 12 },
    ],
  };
  const html = await renderView("EventDrawer.svelte", {}, { event, now: testNow });
  assert.equal(html.split("SELECT * FROM dbo.T WHERE id = 1").length - 1, 1);
  assert.equal(html.split("WHERE id = 1").length - 1, 1);
  assert.equal(html.split("SELECT * FROM dbo.T ").length - 1, 1);
  lacks(html, 'class="statement part-statement"');
  has(html, "Partes de la sentencia (2)", "Parte 1/2", "Parte 2/2",
    "bytes 0–20 del SQL completo", "bytes 20–32 del SQL completo", "este evento",
    "SQL de la parte 1 de 2", "SQL de la parte 2 de 2",
    "Faltan partes de esta sentencia (3)");

  const stored = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "s2", occurred_at: "2026-05-01T10:00:00Z", category: "dml", action: "SELECT",
      principal: "ana", success: true, statement: "SELECT 1; SELECT 2", split_part: true,
      parts: [
        { id: "s2", sequence_no: 1, statement: "SELECT 1", is_this: true, offset: 0, length: 8 },
        { id: "s3", sequence_no: 2, statement: "SELECT 3", is_this: false, offset: 10, length: 8 },
      ],
    },
    now: testNow,
  });
  assert.equal(stored.split("SELECT 1").length - 1, 1);
  assert.equal(stored.split("SELECT 3").length - 1, 1);
  has(stored, 'class="statement part-statement"', ">SELECT 3</pre>");
  lacks(stored, ">SELECT 1</pre>");
});

test("event detail copies the complete SQL and reports success or failure", async () => {
  const event = {
    id: "s1", occurred_at: "2026-05-01T10:00:00Z", category: "dml", action: "SELECT", principal: "ana", success: true,
    statement: "SELECT 1", joined_statement: "SELECT * FROM dbo.T WHERE id = 1",
  };
  await renderView("EventDrawer.svelte", {}, { event, now: testNow });
  const view = globalThis.exposedByComponent["EventDrawer.svelte"];
  let copiedText = "";
  const navDesc = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", {
    value: { clipboard: { writeText: async (text) => { copiedText = text; } } },
    configurable: true,
  });
  try {
    await view.copySQL();
    assert.equal(copiedText, "SELECT * FROM dbo.T WHERE id = 1");
    assert.equal(view.sqlCopied(), "copied");
  } finally {
    if (navDesc) Object.defineProperty(globalThis, "navigator", navDesc);
  }

  const docDesc = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "navigator", {
    value: { clipboard: { writeText: async () => { throw new Error("denied"); } } },
    configurable: true,
  });
  globalThis.document = {
    body: { appendChild() {} },
    createElement: () => ({ setAttribute() {}, select() {}, remove() {} }),
    execCommand: () => false,
  };
  try {
    await view.copySQL();
    assert.equal(view.sqlCopied(), "failed");
  } finally {
    if (navDesc) Object.defineProperty(globalThis, "navigator", navDesc);
    if (docDesc) Object.defineProperty(globalThis, "document", docDesc);
    else delete globalThis.document;
  }
});

test("event detail shows the group base SQL and numbered linked children", async () => {
  const parentSql = "SELECT * FROM dbo.A; SELECT * FROM dbo.B";
  const child = (id, object, statement, split = false) => ({
    id, occurred_at: "2026-05-01T10:00:00Z", category: "dml", action: "SELECT", principal: "ana",
    instance_id: "i1", database_name: "ventas", object_name: object, success: true, sequence_no: 1,
    statement, split_part: split, group_id: "b1", group_role: "child", group_link: "linked",
  });
  const event = {
    ...child("a1", "dbo.A", "SELECT * FROM dbo.A"),
    statement: "SELECT * FROM dbo.A",
    parts: [{ id: "a1", sequence_no: 1, statement: "SELECT * FROM dbo.A", is_this: true, offset: 0, length: 17 }],
    group: {
      group_id: "b1", group_role: "child", group_parent_id: "b1", group_link: "linked", group_count: 2,
      statement: parentSql, joined_statement: parentSql, split_part: false, statement_incomplete: false,
      missing_parts: [], missing_end: false,
      children: [child("a1", "dbo.A", "SELECT * FROM dbo.A"), child("a2", "dbo.B", "SELECT * FROM dbo.B", true)],
      children_total: 2, children_truncated: false,
    },
  };
  const html = await renderView("EventDrawer.svelte", {}, { event, now: testNow });
  has(html, "Dentro de la consulta/lote", "2 sentencias hijas", "SQL de la consulta/lote base", parentSql,
    "Sentencias hijas", "1.", "2.", "SELECT * FROM dbo.A", "SELECT * FROM dbo.B", "este evento");
  assert.equal(html.split('class="split-part"').length - 1, 1);

  const standalone = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "l1", action: "LOGIN_SUCCESS", success: true, statement: "SELECT 1",
      group: { group_id: "l1", group_role: "standalone", group_link: "missing", children: [], children_total: 0 },
    },
    now: testNow,
  });
  lacks(standalone, "Grupo de auditoría", "Consulta/lote base");
});

test("event detail does not repeat parent base SQL and keeps distinct child base SQL", async () => {
  const baseSql = "SELECT * FROM dbo.A; SELECT * FROM dbo.B";
  const children = [
    { id: "a1", occurred_at: "2026-05-01T09:59:00Z", category: "dml", action: "SELECT", principal: "ana", success: true, statement: "SELECT * FROM dbo.A", split_part: false },
    { id: "a2", occurred_at: "2026-05-01T09:59:30Z", category: "dml", action: "SELECT", principal: "luis", success: false, statement: "SELECT * FROM dbo.B", split_part: true },
  ];
  const group = {
    group_id: "b1", group_role: "parent", group_link: "linked", group_count: 2,
    statement: baseSql, joined_statement: baseSql, children, children_total: 2, children_truncated: false,
  };
  const parent = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "b1", occurred_at: "2026-05-01T10:00:00Z", category: "admin", action: "BATCH_COMPLETED",
      principal: "ana", success: true, statement: baseSql, joined_statement: baseSql, group,
    },
    now: testNow,
  });
  assert.equal(parent.split(baseSql).length - 1, 1);
  lacks(parent, "SQL de la consulta/lote base");
  has(parent, "Consulta/lote base", "2 sentencias hijas", "Sentencias hijas",
    "SELECT * FROM dbo.A", "SELECT * FROM dbo.B", 'class="statement group-child-stmt"');

  const child = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "a1", occurred_at: "2026-05-01T09:59:00Z", category: "dml", action: "SELECT",
      principal: "ana", success: true, statement: "SELECT * FROM dbo.A",
      group: { ...group, group_role: "child" },
    },
    now: testNow,
  });
  assert.equal(child.split(baseSql).length - 1, 1);
  has(child, "Dentro de la consulta/lote", "SQL de la consulta/lote base", "1.", "2.", "este evento");
  lacks(child, ">SELECT * FROM dbo.A</p>");

  const same = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "a1", occurred_at: "2026-05-01T09:59:00Z", category: "dml", action: "SELECT",
      principal: "ana", success: true, statement: "SELECT * FROM dbo.A",
      group: {
        ...group, group_role: "child", statement: "SELECT * FROM dbo.A\n", joined_statement: "SELECT * FROM dbo.A\n",
      },
    },
    now: testNow,
  });
  assert.equal(same.split("SELECT * FROM dbo.A").length - 1, 1);
  lacks(same, "SQL de la consulta/lote base");
});

test("SQL fields stay bounded and scrollable like the raw payload", () => {
  const css = readFileSync(new URL("../src/app.css", import.meta.url), "utf8");
  const block = (selector) => {
    const index = css.indexOf(selector + " {");
    assert.ok(index >= 0, "missing CSS block: " + selector);
    return css.slice(index, css.indexOf("}", index));
  };
  for (const selector of [".raw", ".statement"]) {
    const rule = block(selector);
    assert.match(rule, /max-height:\s*\d+px/);
    assert.match(rule, /overflow:\s*auto/);
  }
  const child = block(".group-child-stmt");
  assert.match(child, /max-height:\s*\d+px/);
  assert.match(child, /overflow:\s*auto/);
});

test("event detail and child SQL are escaped, never rendered as HTML", async () => {
  const html = await renderView("EventDrawer.svelte", {}, {
    event: {
      id: "x1", action: "SELECT", success: true,
      statement: "<script>alert(1)</script>",
      joined_statement: "<script>alert(1)</script>",
      parts: [{ id: "x1", sequence_no: 1, statement: "<script>alert(1)</script>", is_this: true, offset: 0, length: 25 }],
      group: {
        group_id: "g1", group_role: "parent", group_link: "linked", group_count: 1,
        statement: "<script>alert(2)</script>", joined_statement: "<script>alert(2)</script>",
        children: [{ id: "c1", occurred_at: "2026-05-01T10:00:00Z", category: "dml", action: "SELECT", principal: "ana", success: true, statement: "<img src=x onerror=alert(3)>", split_part: false }],
        children_total: 1, children_truncated: false,
      },
    },
    now: testNow,
  });
  lacks(html, "<script>alert(1)</script>", "<script>alert(2)</script>", "<img src=x onerror=alert(3)>");
  has(html, "&lt;script>alert(1)&lt;/script>", "&lt;img src=x onerror=alert(3)>");
});

test("audit grouping strings exist in ES and EN with key parity", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  const keys = [
    "events.flatView", "events.flatViewAria", "events.groupedModeHint", "events.flatModeHint",
    "events.groupChildren", "events.groupChildrenOne", "events.groupToggleAria", "events.groupToggleTitle",
    "events.groupLink.ambiguous", "events.groupLink.missing", "events.groupLink.linked",
    "events.groupLinkTitle.ambiguous", "events.groupLinkTitle.missing",
    "events.childrenTruncated", "events.childrenTruncatedHint", "events.splitPart", "events.splitPartTitle",
    "events.scanCappedNotice",
    "event.fullSql", "event.copySql", "event.sqlCopied", "event.sqlCopyFailed", "event.sqlCopiedAria",
    "event.sqlCopyFailedAria", "event.statementIncompleteBadge", "event.splitPartsTitle", "event.partLabel",
    "event.partSpan", "event.partSpanOpen", "event.partNoSpan", "event.partThis", "event.partEmpty",
    "event.partStatementAria", "event.group.title", "event.group.parentTitle", "event.group.childTitle",
    "event.group.count", "event.group.countOne", "event.group.parentSql", "event.group.sqlAria",
    "event.group.childrenTitle", "event.group.childrenTruncated", "event.group.thisEvent",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["events.flatView"], "Vista plana");
  assert.equal(dictionaries.en["events.flatView"], "Flat view");
  assert.equal(dictionaries.es["events.groupChildren"], "{count} sentencias");
  assert.equal(dictionaries.en["events.groupChildren"], "{count} statements");
  assert.equal(dictionaries.es["event.copySql"], "Copiar SQL");
  assert.equal(dictionaries.en["event.copySql"], "Copy SQL");
  assert.equal(dictionaries.es["event.partLabel"], "Parte {n}/{total}");
  assert.equal(dictionaries.en["event.partLabel"], "Part {n}/{total}");
  assert.equal(dictionaries.es["event.group.parentTitle"], "Consulta/lote base");
  assert.equal(dictionaries.en["event.group.parentTitle"], "Base query/batch");
  assert.equal(dictionaries.es["events.splitPart"], "sentencia partida");
  assert.equal(dictionaries.en["events.splitPart"], "split statement");
  assert.equal(dictionaries.es["events.scanCappedNotice"],
    "Se agruparon solo los eventos más recientes. Afiná los filtros o usá Vista plana.");
  assert.equal(dictionaries.en["events.scanCappedNotice"],
    "Only the most recent events were grouped. Narrow the filters or use Flat view.");
});

test("incident detail shows baseline changes with rollback or the no-rollback notice", async () => {
  const detail = {
    id: "n2", rule_id: "r2", status: "open", opened_at: "2026-05-01T09:00:00Z",
    last_event_at: "2026-05-01T10:02:00Z", event_count: 3,
    rule: { name: "Cambios", filter: {}, threshold: 1, window_seconds: 3600 }, group: { instance_id: "i1" },
    range: { from: "2026-05-01T08:00:00Z", to: "2026-05-01T10:03:00Z" },
    activity: [], notes: [], changes: [
      {
        id: 1, detected_at: "2026-05-01T10:00:00Z", section: "server_config", database_name: "",
        key: "xp_cmdshell", before: "0", after: "1",
        rollback: "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;",
      },
      {
        id: 2, detected_at: "2026-05-01T10:01:00Z", section: "db_permissions", database_name: "TestDb",
        key: "GRANT SELECT", before: null, after: "GRANT SELECT ON OBJECT::dbo.T TO testuser", rollback: null,
      },
      {
        id: 3, detected_at: "2026-05-01T10:02:00Z", section: "server_roles", database_name: "",
        key: "sysadmin:u", before: "miembro", after: null, rollback: "ALTER SERVER ROLE [sysadmin] DROP MEMBER [u];",
      },
    ],
  };
  const html = await renderView("IncidentDetail.svelte", {
    detail, breakdown: { tops: {} }, events: { items: [], total: 0, limit: 25, offset: 0 },
  }, { id: "n2", now: testNow });
  has(html, "Cambios detectados", "configuración del servidor", "xp_cmdshell: 0 → 1", "Copiar rollback",
    "permisos de base de datos", "TestDb", "GRANT SELECT: no existía → GRANT SELECT ON OBJECT::dbo.T TO testuser",
    "sin rollback automático", "roles del servidor", "sysadmin:u: miembro → eliminado", 'aria-live="polite"');
  assert.ok(html.includes('class="inc-change-diff"'), "diff is monospace code");
  lacks(html, 'class="deck inc-events"');
  has(html, "No se encontraron eventos relacionados.");
});

test("incident detail without changes keeps the normal layout and has no changes block", async () => {
  const detail = {
    id: "n1", rule_id: "r1", status: "open", opened_at: "2026-05-01T09:00:00Z", event_count: 1,
    rule: { name: "Regla", filter: {}, threshold: 1 }, group: { instance_id: "i1" }, changes: [],
  };
  const html = await renderView("IncidentDetail.svelte", {
    detail, breakdown: { tops: {} }, events: { items: [], total: 0, limit: 25, offset: 0 },
  }, { id: "n1", now: testNow });
  lacks(html, "Cambios detectados", "Copiar rollback");
  has(html, 'class="deck inc-events"', "No se encontraron eventos relacionados.");
});

test("baseline changes and template strings exist in ES and EN", () => {
  const keys = [
    "incident.changes.title", "incident.changes.copyRollback", "incident.changes.copied",
    "incident.changes.copyFailed", "incident.changes.noRollback", "incident.changes.added",
    "incident.changes.removed", "incident.changes.database",
    "incident.section.server_config", "incident.section.server_permissions", "incident.section.server_roles",
    "incident.section.logins", "incident.section.databases", "incident.section.db_permissions",
    "incident.section.db_roles", "incident.section.db_principals",
    "rec.gap.message",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["incident.changes.title"], "Cambios detectados");
  assert.equal(dictionaries.es["incident.changes.noRollback"], "sin rollback automático");
});

test("audit log filter has an off-by-default batches checkbox with help text", async () => {
  const base = {
    q: "", range: "all", from: "", to: "", instance: "", database: "", object: "", label: "", statement_q: "",
    category: "", outcome: "any", status: "active", rule: "", principal: "", client_host: "", preset: "",
    timezone: "", dba: "", include_batches: false,
  };
  const props = {
    overview: { event_count: 4, events_by_category: {} }, instanceOptions: [], databaseOptions: [],
    hasActiveFilters: false, onToggleCategory() {}, onSearchInput() {}, onSearchSubmit() {}, onLabelInput() {},
    onLabelSubmit() {}, onStatementInput() {}, onStatementSubmit() {}, onFilterChange() {}, onClearAll() {},
  };
  const off = await renderView("Filters.svelte", {}, { ...props, filters: base });
  has(off, "incluir lotes (BATCH_COMPLETED)", "normalmente están ocultos");
  assert.match(off, /<input[^>]*type="checkbox"(?![^>]*checked)/);
  const on = await renderView("Filters.svelte", {}, { ...props, filters: { ...base, include_batches: true } });
  assert.match(on, /<input[^>]*type="checkbox"[^>]*checked/);
});

function inventoryServer() {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (method === "DELETE") return { ok: true, status: 200, json: async () => ({ deleted: true }) };
    if (path.startsWith("/api/followed-tables")) return { ok: true, status: 200, json: async () => ({ items: [] }) };
    if (path.startsWith("/api/inventories/tables")) return { ok: true, status: 200, json: async () => ({ items: [], total: 0 }) };
    return { ok: true, status: 200, json: async () => ({}) };
  };
  return calls;
}
const writeCalls = (calls) => calls.filter((call) => call.method !== "GET");
const clickEvent = { preventDefault() {} };

test("follow table posts object_type table without actions, and procedure follows by schema.name", async () => {
  const calls = inventoryServer();
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  const tables = [{ key: "k", schema_name: "dbo", table_name: "clientes", columns: [], followed: null }];
  await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables, editingKey: "k", formLabel: "Mesa" },
    { databases, ...wired }
  );
  await globalThis.exposedByComponent["DatabasesView.svelte"].saveFollow(clickEvent);
  assert.deepEqual(writeCalls(calls), [{
    method: "POST", path: "/api/followed-tables",
    body: { instance_id: "i1", database_name: "ventas", schema_name: "dbo", table_name: "clientes", object_type: "table", label: "Mesa" },
  }]);

  calls.length = 0;
  await renderView(
    "DatabasesView.svelte",
    { inventory, loading: false, selected, tables: [], followed: [], procSchema: "dbo", procName: "sp_CierraMes" },
    { databases, ...wired }
  );
  await globalThis.exposedByComponent["DatabasesView.svelte"].followProcedure(clickEvent);
  assert.deepEqual(writeCalls(calls), [{
    method: "POST", path: "/api/followed-tables",
    body: { instance_id: "i1", database_name: "ventas", schema_name: "dbo", table_name: "sp_CierraMes", object_type: "procedure" },
  }]);
});

test("unfollow deletes tables and procedures with the same four key fields", async () => {
  const calls = inventoryServer();
  const selected = { key: "i1\u0000ventas", instance_id: "i1", database_name: "ventas", hasInventory: true };
  await renderView("DatabasesView.svelte", { inventory, loading: false, selected, tables: [], followed: [] }, { databases, ...wired });
  const view = globalThis.exposedByComponent["DatabasesView.svelte"];
  await view.unfollow({ key: "k", schema_name: "dbo", table_name: "clientes" });
  await view.unfollowProcedure({
    instance_id: "i1", database_name: "ventas", schema_name: "dbo", table_name: "sp_ActualizaVentas", object_type: "procedure",
  });
  assert.deepEqual(writeCalls(calls).map((call) => [call.method, call.path]), [
    ["DELETE", "/api/followed-tables?instance_id=i1&database_name=ventas&schema_name=dbo&table_name=clientes"],
    ["DELETE", "/api/followed-tables?instance_id=i1&database_name=ventas&schema_name=dbo&table_name=sp_ActualizaVentas"],
  ]);
});

test("agents view renders the new resilience reasons with their server details", async () => {
  const rows = {
    rows: [{
      id: "a1", instance_id: "i1", online: true, version: "0.1.0", last_seen_at: "2026-05-01T10:00:00Z",
      health: {
        status: "critical", reported_at: "2026-05-01T10:00:00Z", audits: [],
        reasons: [
          { code: "coverage_exceeded", message: "Cobertura de auditoría: ~10.0 h; el agente está atrasado 12.0 h (los archivos de auditoría pueden estar rotando y perdiéndose)" },
          { code: "coverage_at_risk", message: "Cobertura de auditoría: ~10.0 h; el agente está atrasado 6.0 h (riesgo de perder eventos antes de leerlos)" },
          { code: "exclusions_degraded", message: "3 reglas de exclusión aplican; SQL Server falló; reintento en 10 min" },
          { code: "read_error", message: "error de lectura" },
        ],
      },
    }],
    loading: false, now: testNow, onIntegrity: () => {},
  };
  const html = await renderView("AgentsTable.svelte", { expanded: { a1: true } }, rows);
  has(html, "cobertura de auditoría excedida", "Cobertura de auditoría: ~10.0 h; el agente está atrasado 12.0 h",
    "cobertura de auditoría en riesgo", "6.0 h", "reglas de exclusión reducidas temporalmente",
    "3 reglas de exclusión aplican", "error de lectura", "Integridad");
});

test("agents view shows the reading mode only when the agent reports it", async () => {
  const reason = {
    code: "reading_degraded",
    message: "El agente lee la ruta de auditoría con un solo cursor en lugar de archivo por archivo",
    path: "D:\\a",
  };
  const current = {
    rows: [{
      id: "a1", instance_id: "i1", online: true, version: "0.1.0", last_seen_at: "2026-05-01T10:00:00Z",
      health: {
        status: "warn", reported_at: "2026-05-01T10:00:00Z",
        reasons: [reason],
        audits: [
          { path: "D:\\a", audit_name: "x", enabled: true, status_desc: "STARTED", lag_seconds: 30, reading_mode: "whole_pattern" },
          { path: "E:\\b", audit_name: "y", enabled: true, status_desc: "STARTED", lag_seconds: 30, reading_mode: "full_scan_fallback" },
          { path: "F:\\c", audit_name: "z", enabled: true, status_desc: "STARTED", lag_seconds: 30 },
        ],
      },
    }],
    loading: false, now: testNow,
  };
  const html = await renderView("AgentsTable.svelte", { expanded: { a1: true } }, current);
  has(html, "lectura degradada de auditoría", "un solo cursor", "Modo de lectura", "Patrón completo",
    "Respaldo de lectura completa", "F:\\c");

  const old = {
    rows: [{
      id: "a1", instance_id: "i1", online: true, version: "0.1.0", last_seen_at: "2026-05-01T10:00:00Z",
      health: {
        status: "ok", reported_at: "2026-05-01T10:00:00Z", reasons: [],
        audits: [{ path: "D:\\a", audit_name: "x", enabled: true, status_desc: "STARTED", lag_seconds: 30 }],
      },
    }],
    loading: false, now: testNow,
  };
  const oldHtml = await renderView("AgentsTable.svelte", { expanded: { a1: true } }, old);
  has(oldHtml, "D:\\a");
  lacks(oldHtml, "Modo de lectura", "reading_mode");
});

test("agents view shows the audit notice line only when the audit reports one", async () => {
  const current = {
    rows: [{
      id: "a1", instance_id: "i1", online: true, version: "0.1.0", last_seen_at: "2026-05-01T10:00:00Z",
      health: {
        status: "warn", reported_at: "2026-05-01T10:00:00Z",
        reasons: [{ code: "audit_notice", message: "Aviso del servidor de lectura", path: "D:\\a" }],
        audits: [{
          path: "D:\\a", audit_name: "x", enabled: true, status_desc: "STARTED", lag_seconds: 30,
          notice: "Registros ilegibles en audit_7.sqlaudit",
        }],
      },
    }],
    loading: false, now: testNow,
  };
  const html = await renderView("AgentsTable.svelte", { expanded: { a1: true } }, current);
  has(html, "aviso de lectura de auditoría", "Aviso del servidor de lectura",
    "Aviso:", "Registros ilegibles en audit_7.sqlaudit");

  const old = {
    rows: [{
      id: "a1", instance_id: "i1", online: true, version: "0.1.0", last_seen_at: "2026-05-01T10:00:00Z",
      health: {
        status: "ok", reported_at: "2026-05-01T10:00:00Z", reasons: [],
        audits: [{ path: "D:\\a", audit_name: "x", enabled: true, status_desc: "STARTED", lag_seconds: 30 }],
      },
    }],
    loading: false, now: testNow,
  };
  const oldHtml = await renderView("AgentsTable.svelte", { expanded: { a1: true } }, old);
  has(oldHtml, "D:\\a");
  lacks(oldHtml, "Aviso:", "Registros ilegibles");
});

test("audit notice strings exist in ES and EN with key parity", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  for (const locale of ["es", "en"]) {
    for (const key of ["health.reason.audit_notice", "health.notice"]) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["health.reason.audit_notice"], "aviso de lectura de auditoría");
  assert.equal(dictionaries.en["health.reason.audit_notice"], "audit reading notice");
  assert.equal(dictionaries.es["health.notice"], "Aviso");
  assert.equal(dictionaries.en["health.notice"], "Notice");
});

test("observability strings exist in ES and EN", () => {
  const keys = [
    "health.reason.reading_degraded",
    "health.readingMode.label", "health.readingMode.per_file",
    "health.readingMode.whole_pattern", "health.readingMode.full_scan_fallback",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["health.readingMode.label"], "Modo de lectura");
  assert.equal(dictionaries.en["health.readingMode.label"], "Reading mode");
  assert.equal(dictionaries.es["health.readingMode.per_file"], "Por archivo");
  assert.equal(dictionaries.es["health.readingMode.whole_pattern"], "Patrón completo");
  assert.equal(dictionaries.es["health.readingMode.full_scan_fallback"], "Respaldo de lectura completa");
  assert.equal(dictionaries.en["health.readingMode.per_file"], "Per file");
  assert.equal(dictionaries.en["health.readingMode.whole_pattern"], "Whole pattern");
  assert.equal(dictionaries.en["health.readingMode.full_scan_fallback"], "Full-scan fallback");
});

test("health card shows coverage and degraded reasons with their server detail", async () => {
  const rows = [{
    id: "a1", instance_id: "i1",
    health: {
      status: "critical", reported_at: "2026-05-01T10:00:00Z", audits: [],
      reasons: [{ code: "coverage_exceeded", message: "Cobertura de auditoría: ~10.0 h; el agente está atrasado 12.0 h (los archivos de auditoría pueden estar rotando y perdiéndose)" }],
    },
  }];
  const html = await renderView("HealthCard.svelte", {}, { agents: rows, instance: "", now: testNow });
  has(html, "cobertura de auditoría excedida", "Cobertura de auditoría: ~10.0 h");
});

const sealHash = "a".repeat(32) + "b".repeat(32);
const recData = {
  instance_id: "i1", started_at: "2026-05-01T00:00:00Z",
  rows: [
    { file_name: "audit_1.sqlaudit", delivered: 10, stored: 10, difference: 0 },
    { file_name: "audit_2.sqlaudit", delivered: 10, stored: 7, difference: -3 },
    { file_name: "audit_3.sqlaudit", delivered: 4, stored: 6, difference: 2 },
  ],
  summary: { files: 3, delivered: 24, stored: 23, ok: false },
};
const sealData = [{
  id: 1, instance_id: "i1", period_start: "2026-05-01T00:00:00Z", period_end: "2026-05-01T01:00:00Z",
  event_count: 42, prev_hash: "0".repeat(64), hash: sealHash, created_at: "2026-05-01T01:00:05Z",
}];

test("integrity panel shows reconciliation, seals, export and verification for admins", async () => {
  const html = await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
    instance: { id: "i1" }, now: testNow, onClose() {},
  });
  has(html, "Integridad", "Reconciliación", "desde que arrancó el agente", "200", "en búfer",
    "3 archivos", "24 entregadas", "23 guardadas", "con diferencias",
    "audit_1.sqlaudit", "audit_2.sqlaudit", "audit_3.sqlaudit", "falta", "sobra", "ok",
    "Sellos de integridad", "periodo (UTC)", "42", "aaaaaaaa…bbbbbbbb", `title="${sealHash}"`,
    "Exportar JSON", "Verificar", "Sellar ahora");
  assert.ok(!/<button[^>]*disabled[^>]*>\s*Sellar ahora/.test(html), "admin can seal");
  assert.match(html, /href="[^"]*instance_id=i1&amp;format=json"/);
});

test("integrity panel is read-only for viewers", async () => {
  const html = await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
    instance: { id: "i1" }, now: testNow, onClose() {},
  }, "viewer");
  has(html, "Exportar JSON", "Verificar", "Sellar ahora");
  assert.match(html, /<button[^>]*disabled[^>]*>\s*Sellar ahora/);
  assert.match(html, />\s*Requiere rol Administrador\s*</);
  const admin = await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
    instance: { id: "i1" }, now: testNow, onClose() {},
  });
  lacks(admin, ">Requiere rol Administrador<");
});

test("integrity panel shows empty states, load errors and verify results", async () => {
  const empty = await renderView("IntegrityPanel.svelte", {
    loading: false, recon: { instance_id: "i1", rows: [], summary: { files: 0, delivered: 0, stored: 0, ok: true } }, seals: [],
  }, { instance: { id: "i1" }, now: testNow, onClose() {} });
  has(empty, "Sin reconciliación aún", "Sin sellos aún");

  const failed = await renderView("IntegrityPanel.svelte", {
    loading: false, reconError: "falló rec", sealsError: "falló sellos", seals: [],
  }, { instance: { id: "i1" }, now: testNow, onClose() {} });
  has(failed, "falló rec", "falló sellos", "reintentar");

  const valid = await renderView("IntegrityPanel.svelte", {
    loading: false, recon: recData, seals: sealData, verifyResult: { valid: true, checked: 2, mismatches: [] },
  }, { instance: { id: "i1" }, now: testNow, onClose() {} });
  has(valid, "Válida", "2 periodos sellados verificados");

  const invalid = await renderView("IntegrityPanel.svelte", {
    loading: false, recon: recData, seals: sealData,
    verifyResult: { valid: false, checked: 2, mismatches: [{ period_start: "2026-05-01T00:00:00Z", period_end: "2026-05-01T01:00:00Z", reason: "hash_mismatch" }] },
  }, { instance: { id: "i1" }, now: testNow, onClose() {} });
  has(invalid, "Discrepancias encontradas: 1", "hash", "modificado");
});

test("integrity panel verifies the listed range or the last 24 hours and seals on demand", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (method === "POST" && path === "/api/integrity/seal") return { ok: true, status: 200, json: async () => ({ created: 2 }) };
    if (path.startsWith("/api/integrity/verify")) return { ok: true, status: 200, json: async () => ({ valid: true, checked: 1, mismatches: [] }) };
    if (path.startsWith("/api/integrity/seals")) return { ok: true, status: 200, json: async () => sealData };
    return { ok: true, status: 200, json: async () => recData };
  };
  await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
    instance: { id: "i1" }, now: testNow, onClose() {},
  });
  const view = globalThis.exposedByComponent["IntegrityPanel.svelte"];
  await view.verify();
  const verifyCall = calls.find((call) => call.path.startsWith("/api/integrity/verify"));
  const params = new URL(verifyCall.path, "http://local").searchParams;
  assert.equal(params.get("instance_id"), "i1");
  assert.equal(params.get("from"), "2026-05-01T00:00:00Z");
  assert.equal(params.get("to"), "2026-05-01T01:00:00Z");
  assert.equal(view.verifyResult().valid, true);

  calls.length = 0;
  await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: [] }, {
    instance: { id: "i1" }, now: testNow, onClose() {},
  });
  const fresh = globalThis.exposedByComponent["IntegrityPanel.svelte"];
  await fresh.verify();
  const noneCall = calls.find((call) => call.path.startsWith("/api/integrity/verify"));
  const noneParams = new URL(noneCall.path, "http://local").searchParams;
  assert.equal(noneParams.get("from"), "2026-04-30T10:05:00Z");
  assert.equal(noneParams.get("to"), "2026-05-01T10:05:00Z");

  calls.length = 0;
  await fresh.sealNow();
  assert.deepEqual(calls.filter((call) => call.method !== "GET"), [
    { method: "POST", path: "/api/integrity/seal", body: { instance_id: "i1" } },
  ]);
  assert.match(fresh.sealNotice(), /2/);

  calls.length = 0;
  await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
    instance: { id: "i1" }, now: testNow, onClose() {},
  }, "viewer");
  const viewer = globalThis.exposedByComponent["IntegrityPanel.svelte"];
  await viewer.sealNow();
  assert.equal(calls.filter((call) => call.method !== "GET").length, 0);
});

test("integrity panel exports seals through the json download endpoint", async () => {
  const calls = [];
  const written = [];
  const previousWindow = globalThis.window;
  globalThis.window = {
    showSaveFilePicker: async () => ({
      name: "chosen.json",
      createWritable: async () => ({
        write: async (blob) => written.push(blob),
        close: async () => {},
      }),
    }),
  };
  globalThis.fetch = async (path, init = {}) => {
    calls.push({ path, method: init.method, headers: init.headers });
    return {
      ok: true, status: 200,
      headers: { get: () => 'attachment; filename="integrity-seals-i1.json"' },
      blob: async () => new Blob(["[]"]),
    };
  };
  try {
    await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
      instance: { id: "i1" }, now: testNow, onClose() {},
    });
    const view = globalThis.exposedByComponent["IntegrityPanel.svelte"];
    await view.exportSeals();
    assert.equal(calls[0].path, "/api/integrity/seals?instance_id=i1&format=json");
    assert.equal(calls[0].method, "GET");
    assert.equal(written.length, 1);
    assert.match(view.exportNotice(), /chosen\.json/);
  } finally {
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  }
});

test("integrity panel reports its seals to the host view and reloads on demand", async () => {
  const calls = [];
  const reported = [];
  const refreshed = [
    {
      id: 2, instance_id: "i1", period_start: "2026-05-01T01:00:00Z", period_end: "2026-05-01T02:00:00Z",
      event_count: 7, prev_hash: "p", hash: "c".repeat(64), created_at: "2026-05-01T02:00:05Z",
    },
  ];
  globalThis.fetch = async (path, { method = "GET" } = {}) => {
    calls.push({ method, path });
    if (path.startsWith("/api/integrity/seals")) return { ok: true, status: 200, json: async () => refreshed };
    return { ok: true, status: 200, json: async () => recData };
  };
  const html = await renderView("IntegrityPanel.svelte", { loading: false, recon: recData, seals: sealData }, {
    instance: { id: "i1" }, now: testNow, onSeals: (rows) => reported.push(rows),
  });
  has(html, "Integridad · i1", "Reconciliación", "Sellos de integridad");
  lacks(html, ">cerrar<");
  const view = globalThis.exposedByComponent["IntegrityPanel.svelte"];
  // A server render runs onDestroy right after rendering; simulate the mounted view.
  view.setAlive(true);
  await view.reload();
  assert.ok(calls.some((call) => call.path === "/api/integrity/reconciliation?instance_id=i1"));
  assert.ok(calls.some((call) => call.path === "/api/integrity/seals?instance_id=i1"));
  assert.equal(reported.length, 1);
  assert.deepEqual(reported[0], refreshed);
});

test("integrity and resilience strings exist in ES and EN", () => {
  const keys = [
    "health.reason.exclusions_degraded", "health.reason.coverage_at_risk", "health.reason.coverage_exceeded",
    "integrity.title", "integrity.open", "integrity.reconciliation.title", "integrity.reconciliation.note",
    "integrity.reconciliation.empty", "integrity.seals.title", "integrity.seals.empty", "integrity.sealNow",
    "integrity.sealCreated", "integrity.exportJson", "integrity.verify", "integrity.verifyValid",
    "integrity.verifyInvalid", "integrity.reason.hash_mismatch", "integrity.thPeriod",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["health.reason.coverage_exceeded"], "cobertura de auditoría excedida");
});

const order = (extra) => ({
  id: "o" + Math.random(), action: "restart", state: "requested", requested_by: "ana", requested_at: "2026-05-01T10:00:00Z",
  received_at: null, completed_at: null, agent_started_at: null, ...extra,
});
const answer = (code, history) => ({
  actions: { restart: { available: !code, code }, read_inventory: { available: !code, code } },
  manual_commands: [{ os: "linux", command: "sudo systemctl restart sqlaudit-agent-a" }],
  orders: history,
});
const agent = (id, extra = {}) => ({ id, instance_id: "i-" + id, online: true, version: "0.1.0", last_seen_at: "2026-05-01T10:00:00Z", ...extra });
const agents = {
  rows: [agent("a1"), agent("a2", { online: false, revoked: true, revoked_at: "2026-05-01T10:00:00Z", update_available: true })],
  loading: false,
  now: Date.parse("2026-05-01T10:05:00Z"),
};
const history = [
  order(),
  order({ state: "received" }),
  order({ state: "done", agent_started_at: "2026-05-01T10:01:00Z" }),
  order({ action: "read_inventory", state: "done", completed_at: "2026-05-01T10:01:00Z" }),
  order({ state: "expired" }),
  order({ state: "expired", received_at: "2026-05-01T10:01:00Z" }),
];

test("agents view shows buttons, every order state and the manual command", async () => {
  const orders = { a1: answer("", history), a2: answer("agent_offline", []) };
  const html = await renderView("AgentsTable.svelte", { orders }, agents);
  has(html, "Reiniciar agente", "Leer bases ahora", "Pedido: esperando", "Recibido:", "arrancó de nuevo el", "la lista de bases llegó el",
    "no lo recogió a tiempo", "no confirmó que terminara", "pedido por ana", "Historial (6)", "está fuera de línea",
    "sudo systemctl restart sqlaudit-agent-a");
});

test("agents view asks to confirm and reports a failed read of the actions", async () => {
  const orders = { a1: answer("", []) };
  has(await renderView("AgentsTable.svelte", { orders, confirming: "restart" }, agents), "¿Reiniciar este agente?");
  has(await renderView("AgentsTable.svelte", { loadError: "sin respuesta" }, agents), "sin respuesta");
});

test("agents view gives viewers the history only", async () => {
  const orders = { a1: answer("agent_offline", history) };
  const html = await renderView("AgentsTable.svelte", { orders }, agents, "viewer");
  has(html, "Pedido: esperando");
  lacks(html, "data-action", "sudo systemctl");
});

test("agents view on an older server has no remote actions", async () => {
  const html = await renderView("AgentsTable.svelte", {}, agents);
  has(html, "a1", "a2");
  lacks(html, "agent-actions", "Reiniciar agente");
});

test("agents view shows the newer states, a replaced read and the restart reason", async () => {
  const blocked = answer("restart_not_supported", [
    order({ state: "not_possible" }),
    order({ state: "cancelled", action: "read_inventory" }),
    order({ state: "paused" }),
  ]);
  blocked.actions.restart.message = "the agent could not verify that its service manager would start it again: restart it on its server";
  const html = await renderView("AgentsTable.svelte", { orders: { a1: blocked } }, agents);
  has(html, "No fue posible", "Cancelado: un reinicio", "Estado no reconocido (paused)", "no pudo comprobar", "sudo systemctl restart");
  lacks(html, "could not verify", "orders.state");

  const pending = answer("", [order({ action: "read_inventory" })]);
  has(await renderView("AgentsTable.svelte", { orders: { a1: pending }, confirming: "restart" }, agents), "reemplaza la lectura");
  lacks(await renderView("AgentsTable.svelte", { orders: { a1: answer("", []) }, confirming: "restart" }, agents), "reemplaza la lectura");
});

test("agents view says why a waiting update waits, to every role", async () => {
  const cases = {
    not_a_service: "no se ejecuta como servicio",
    recovery_not_configured: "Reiniciar el servicio",
    recovery_unverified: "no pudo leer",
    something_new: "something_new",
  };
  for (const [update_blocked, words] of Object.entries(cases)) {
    for (const role of ["admin", "viewer"]) {
      const html = await renderView("AgentsTable.svelte", {}, { ...agents, rows: [agent("a1", { update_blocked })] }, role);
      has(html, "La actualización espera", words);
    }
  }
  lacks(await renderView("AgentsTable.svelte", {}, agents), "La actualización espera");
});

const template = (key, extra = {}) => ({
  key, name: { es: "Alarma " + key }, explanation: { es: "Explica " + key }, severity: "high", inputs: [], ...extra,
});

test("recommended alerts render every state", async () => {
  const templates = [
    template("brute", { active: true, rule_id: "r1", rule_enabled: true }),
    template("sa", { active: true, rule_id: "r2", rule_enabled: false }),
    template("drop", { coverage_gaps: [{ instance_id: "i1", missing_categories: ["ddl"], missing_data: ["row_counts"] }] }),
    template("nueva", { inputs: [{ name: "something_new" }] }),
  ];
  const html = await renderView("RecommendedAlerts.svelte", { templates }, { instances: [{ id: "i1", name: "SRV1" }] });
  has(html, "2 de 4 activas", "Alarma brute", "Alarma sa", "Alarma drop", "Alarma nueva", "SRV1", "consola más nueva", "ver regla");
  has(await renderView("RecommendedAlerts.svelte", { templates }, {}, "viewer"), "Alarma drop");
});

test("recommended alerts show the new templates and the baseline gap message", async () => {
  const templates = [
    template("trustworthy", {
      name: { es: "Base de datos TRUSTWORTHY" },
      explanation: { es: "La auditoría puede marcar succeeded=1 en un intento fallido." },
    }),
    template("clr", {
      severity: "critical",
      name: { es: "Ensamblado CLR con permisos peligrosos" },
      explanation: { es: "Es un intento: la auditoría marca succeeded=1 incluso cuando la sentencia falló." },
    }),
    template("ownership", {
      name: { es: "Cambio de propietario de un objeto" },
      explanation: { es: "La auditoría puede marcar succeeded=1 en un intento fallido: no prueba que cambió." },
    }),
    template("serverrole", {
      name: { es: "Cambio en un rol de servidor" },
      explanation: { es: "La auditoría puede marcar succeeded=1 en un intento fallido." },
    }),
    template("baseline", {
      severity: "critical",
      name: { es: "Cambios de configuración y permisos del servidor" },
      explanation: { es: "Cada cambio muestra el valor anterior y el posterior." },
      inputs: [],
      coverage_gaps: [{ instance_id: "i1", missing_categories: [], missing_data: ["baseline"], message: "sin línea base" }],
    }),
  ];
  const html = await renderView("RecommendedAlerts.svelte", { templates }, { instances: [{ id: "i1", name: "SRV1" }] });
  has(html, "Base de datos TRUSTWORTHY", "Ensamblado CLR con permisos peligrosos", "Cambio de propietario de un objeto",
    "Cambio en un rol de servidor", "Cambios de configuración y permisos del servidor", "intento", "succeeded=1",
    "SRV1: sin línea base");
  lacks(html, "consola más nueva");
});

test("baseline activation renders with no required template fields", async () => {
  const baseline = {
    key: "baseline", name: { es: "Cambios de configuración y permisos del servidor" },
    explanation: { es: "x" }, severity: "critical", threshold: 1, window_seconds: 3600,
    categories: [], inputs: [], coverage_gaps: [],
  };
  const html = await renderView("ActivateTemplate.svelte", {}, { template: baseline, now: testNow });
  has(html, "activar · Cambios de configuración y permisos del servidor", "activar alarma");
  lacks(html, "required", "eventos necesarios para avisar", "cuentas autorizadas");
  assert.ok(!/<input\b/.test(html), "baseline has no template inputs");
});

test("recommended alerts: loading, empty and an older server", async () => {
  has(await renderView("RecommendedAlerts.svelte", {}), "cargando…");
  has(await renderView("RecommendedAlerts.svelte", { templates: [] }), "No hay alarmas recomendadas");
  lacks(await renderView("RecommendedAlerts.svelte", { supported: false }), "alarms-recommended");
});

const conds = (n) => [
  { field: "principal", pattern: "ana" }, { field: "database", pattern: "ventas" }, { field: "host_name", pattern: "PC-01" },
  ...Array.from({ length: 17 }, (_, i) => ({ field: "object", pattern: "tabla" + i })),
].slice(0, n);
const rule = (n, extra = {}) => ({
  id: "r" + n, scope: "global", instance_id: null, conditions: conds(n), field: n === 1 ? "principal" : "",
  pattern: n === 1 ? "ana" : "", enabled: true, note: "nota", created_at: "2026-05-01T10:00:00Z", updated_at: "2026-05-02T11:00:00Z",
  created_by: "luis", updated_by: "marta", ...extra,
});
const count = (html, part) => html.split(part).length - 1;

test("exclusion rules list every condition and who changed them", async () => {
  for (const n of [1, 3, 20]) {
    const html = await renderView("NoiseView.svelte", { rules: [rule(n)], loading: false, tab: "rules" });
    assert.equal(count(html, 'class="excl-cond"'), n);
    has(html, "Usuario", "ana", "luis", "marta", "2026", "no se guardan en la plataforma", "siguen quedando en los archivos de auditoría");
    if (n > 1) has(html, "Máquina", "PC-01", "ventas");
  }
  const viewer = await renderView("NoiseView.svelte", { rules: [rule(3)], loading: false, tab: "rules" }, {}, "viewer");
  has(viewer, "PC-01");
  assert.match(viewer, /<button[^>]*disabled[^>]*>editar/i);
});

test("a rule is never shown as applied in the server audit", async () => {
  const html = await renderView("NoiseView.svelte", { rules: [rule(1, { server_side: true })], loading: false, tab: "rules" });
  lacks(html, "se aplica en el servidor", "applied on the server", "filtro de la auditoría", "server_side", "SQL Server");
  has(html, "Solo los agentes aplican las reglas");
});

test("the one-click panel warns and offers more criteria", async () => {
  const pending = { field: "principal", value: "sa", pattern: "sa", loading: false, matched: 3, total: 9, warnings: [{ code: "failed_logins", count: 2 }], alarm_rules: [{ id: "a", name: "Fuerza bruta", events: 2 }] };
  const html = await renderView("NoiseView.svelte", { rules: [], loading: false, pending });
  has(html, "Añadir más criterios", "excluir de todos modos", "2 inicios de sesión fallidos", "Fuerza bruta", "archivos de auditoría");
  has(await renderView("NoiseView.svelte", { rules: [], loading: false, pending: { ...pending, warnings: [], alarm_rules: [] } }), "confirmar exclusión");
});

test("the rule editor shows 1, 3 and 20 conditions", async () => {
  for (const n of [1, 3, 20]) {
    const html = await renderView("ExclusionBuilder.svelte", {}, { initial: conds(n) });
    assert.equal(count(html, 'class="excl-row"'), n);
    has(html, "Se excluye solo si se cumplen TODOS los criterios", "Usuario es ana", "archivos de auditoría", "Dirección IP", "Máquina");
    if (n > 1) has(html, "Usuario es ana y Base es ventas y Máquina es PC-01", "se puede falsificar", "no se distinguen algunos símbolos");
    else lacks(html, "se puede falsificar", "no se distinguen algunos símbolos");
  }
});

test("the rule editor previews counts, warnings, alarms and asks to confirm", async () => {
  const preview = { status: "ok", result: {
    matched: 2, total: 50, range: "24h", samples: [],
    conditions: conds(3).map((c, i) => ({ ...c, matched: 30 - i })),
    events: [{ id: "e1", occurred_at: "2026-05-01T10:00:00Z", action: "LOGIN", principal: "ana", database_name: "ventas", client_host: "10.0.0.9", host_name: "PC-01", success: false }],
    warnings: [{ code: "audit_changes", count: 1 }], alarm_rules: [{ id: "a", name: "Cambios", events: 1 }],
  } };
  const html = await renderView("ExclusionBuilder.svelte", { preview, confirming: true }, { initial: conds(3) });
  has(html, "30", "29", "28", "Todos a la vez", "10.0.0.9", "auditoría", "Cambios", "Guardar de todos modos");
});

test("an event offers its own values with user and database preselected", async () => {
  const event = { id: "e1", instance_id: "i1", principal: "ana", database_name: "ventas", action: "SELECT", client_host: "10.0.0.5", success: true, raw: { host_name: "PC-01" }, occurred_at: "2026-05-01T10:00:00Z" };
  const html = await renderView("ExclusionBuilder.svelte", {}, { event });
  assert.equal(count(html, 'type="checkbox"'), 5);
  assert.equal((html.match(/<input[^>]*checked/g) || []).length, 2);
  has(html, "Usuario es ana y Base es ventas");
  lacks(html, "Aplicación", "Objeto");
  has(await renderView("EventDrawer.svelte", {}, { event, now: 0 }), "Excluir…");
  has(await renderView("EventDrawer.svelte", { excluding: true }, { event, now: 0 }), 'type="checkbox"');
  assert.match(await renderView("EventDrawer.svelte", {}, { event, now: 0 }, "viewer"), /<button[^>]*disabled[^>]*>Excluir…/);
});

// Records every request; preview answers with `answer` (a promise, a value or an
// Error for a failed preview) and the rule list with `stored`.
function fakeServer(answer, stored = []) {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body, signal } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body), ...(signal ? { signal } : {}) });
    const preview = path === "/api/exclusions/preview";
    const data = preview ? await answer : path === "/api/exclusions" ? stored : [];
    if (data instanceof Error) return { ok: false, status: 422, json: async () => ({ error: data.message }) };
    return { ok: true, status: 200, json: async () => data };
  };
  return calls;
}
const sent = (calls) => calls.map(({ signal, ...call }) => call);
const writes = (calls) => sent(calls).filter((c) => c.method !== "GET" && c.path !== "/api/exclusions/preview");
const risky = {
  matched: 40, total: 50, range: "30d", samples: [], conditions: [], events: [],
  warnings: [{ code: "failed_logins", count: 40 }], alarm_rules: [{ id: "a", name: "Fuerza bruta", events: 40 }],
};
const click = { preventDefault() {} };
const wait = () => new Promise((r) => setTimeout(r, 420));
const incident = {
  id: "n1", rule_id: "r1", status: "open", group: { action: "LOGIN_FAILED", instance_id: "i1" }, rule: { filter: {} }, range: {},
};
const breakdown = { tops: { actions: [{ value: "LOGIN_FAILED", count: 40 }], principals: [{ value: "ana", count: 30 }, { value: "sa", count: 10 }] } };

test("excluding from an incident opens the editor, previews and warns before any POST", async () => {
  const closed = await renderView("IncidentDetail.svelte", { detail: incident, breakdown }, { id: "n1", now: 0 });
  has(closed, "Excluir…");
  lacks(closed, "excl-builder");

  const calls = fakeServer(risky);
  globalThis.effects = [];
  const html = await renderView("IncidentDetail.svelte", { detail: incident, breakdown, excluding: true }, { id: "n1", now: 0 });
  assert.equal(count(html, 'type="checkbox"'), 3);
  assert.equal((html.match(/<input[^>]*checked/g) || []).length, 1);
  has(html, "LOGIN_FAILED", "ana", "sa", "archivos de auditoría");
  const builder = globalThis.exposed;
  globalThis.effects.forEach((run) => run());
  globalThis.effects = undefined;
  await wait();
  assert.deepEqual(sent(calls), [{ method: "POST", path: "/api/exclusions/preview", body: { conditions: [{ field: "action", pattern: "LOGIN_FAILED" }], range: "30d", instance_id: "i1" } }]);
  has(await renderView("ExclusionBuilder.svelte", { preview: builder.preview() }, { initial: conds(1) }), "40 inicios de sesión fallidos", "Fuerza bruta");

  await builder.submit(click);
  assert.equal(builder.confirming(), true);
  assert.deepEqual(writes(calls), []);
  await builder.submit(click);
  assert.deepEqual(writes(calls).map((c) => [c.method, c.path, c.body.scope, c.body.instance_id]), [["POST", "/api/exclusions", "instance", "i1"]]);
});

// Runs the editor's own effect against the fake server.
async function mount(props, name = "ExclusionBuilder.svelte", seed = {}) {
  globalThis.effects = [];
  await renderView(name, seed, props);
  const view = globalThis.exposed;
  globalThis.effects.forEach((run) => run());
  globalThis.effects = undefined;
  return view;
}

test("a double click with a pending preview writes nothing", async () => {
  const calls = fakeServer(new Promise(() => {}), [rule(1, { enabled: false })]);
  const builder = await mount({ initial: conds(1) });
  await builder.submit(click);
  await builder.submit(click);
  assert.deepEqual(writes(calls), []);
  const html = await renderView("ExclusionBuilder.svelte", { preview: { status: "loading" } }, { initial: conds(1) });
  assert.match(html, /<button[^>]*type="submit"[^>]*disabled[^>]*>\s*Comprobando…/);

  await renderView("NoiseView.svelte", { rules: [], loading: false });
  const view = globalThis.exposed;
  for (const start of [() => view.startExclude("principal", { value: "sa", count: 1 }), () => view.toggleRule(rule(1, { enabled: false }))]) {
    start();
    await wait();
    await view.confirmExclude();
    await view.confirmExclude();
    assert.deepEqual(writes(calls), []);
    assert.match(await renderView("NoiseView.svelte", { rules: [], loading: false, pending: view.pending() }), /<button[^>]*disabled[^>]*>\s*Comprobando…/);
  }
});

test("a failed preview needs the separate acknowledgement", async () => {
  const calls = fakeServer(new Error("boom"));
  const builder = await mount({ initial: conds(1) });
  await wait();
  await builder.submit(click);
  await builder.submit(click);
  assert.deepEqual(writes(calls), []);
  has(await renderView("ExclusionBuilder.svelte", { preview: builder.preview() }, { initial: conds(1) }), "Entiendo que no se conoce el efecto", "boom");
  builder.understand();
  await builder.submit(click);
  assert.equal(writes(calls).length, 1);

  calls.length = 0;
  await renderView("NoiseView.svelte", { rules: [], loading: false });
  const view = globalThis.exposed;
  await view.startExclude("principal", { value: "sa", count: 1 });
  await view.confirmExclude();
  await view.confirmExclude();
  assert.deepEqual(writes(calls), []);
  has(await renderView("NoiseView.svelte", { rules: [], loading: false, pending: view.pending() }), "Entiendo que no se conoce el efecto");
  view.understand();
  await view.startExclude("principal", { value: "sa", count: 1 });
  await view.confirmExclude();
  assert.deepEqual(writes(calls), [], "a new answer clears the acknowledgement");
  view.understand();
  await view.confirmExclude();
  assert.equal(writes(calls).length, 1);
});

test("a ticked criterion and the scope stay as they were when the editor opened", async () => {
  const calls = fakeServer(risky);
  const offered = [
    { field: "action", value: "LOGIN_FAILED", pattern: "LOGIN_FAILED", preselected: true },
    { field: "principal", value: "ana", pattern: "ana", preselected: true },
  ];
  globalThis.effects = [];
  await renderView("ExclusionBuilder.svelte", {}, { offered, instanceId: "i1" });
  const builder = globalThis.exposed;
  offered.splice(1);
  globalThis.effects.forEach((run) => run());
  globalThis.effects = undefined;
  await wait();
  await builder.submit(click);
  await builder.submit(click);
  assert.deepEqual(writes(calls)[0].body.conditions.map((c) => c.pattern), ["LOGIN_FAILED", "ana"]);
  assert.equal(writes(calls)[0].body.instance_id, "i1");
});

test("an incident editor names itself and warns when the instance is unknown", async () => {
  const offered = [{ field: "action", value: "X", pattern: "X", preselected: true }];
  has(await renderView("ExclusionBuilder.svelte", {}, { offered }), "Criterios de este incidente", "no indica una instancia", "TODAS las instancias");
  lacks(await renderView("ExclusionBuilder.svelte", {}, { offered, instanceId: "i1" }), "no indica una instancia");
});

const older = {
  matched: 10, total: 20, range: "30d", partial: true, covered_from: "2026-01-01T00:00:00Z",
  samples: [], conditions: [], events: [], warnings: [], alarm_rules: [],
};
const ack = "Entiendo que no se revisaron los eventos anteriores al";

test("a partial preview needs an acknowledgement of the unchecked events in the editor", async () => {
  const calls = fakeServer(older);
  const builder = await mount({ initial: conds(1) });
  await wait();
  await builder.submit(click);
  assert.deepEqual(writes(calls), []);
  const html = await renderView("ExclusionBuilder.svelte", { preview: builder.preview() }, { initial: conds(1) });
  has(html, "Todos a la vez: 10 de 20 eventos desde el ", "2026", "puede haber más", ack);
  lacks(html, "30 días");
  assert.match(html, /<button[^>]*type="submit"[^>]*disabled/);
  builder.understand();
  await builder.submit(click);
  assert.equal(writes(calls).length, 1);

  // With warnings it is asked for too.
  const warned = { status: "ok", result: { ...risky, partial: true, covered_from: older.covered_from } };
  has(await renderView("ExclusionBuilder.svelte", { preview: warned }, { initial: conds(1) }), ack);
});

test("a partial preview needs the acknowledgement in the quick panel and to re-enable", async () => {
  const off = rule(1, { enabled: false });
  const calls = fakeServer(older, [off]);
  await renderView("NoiseView.svelte", { rules: [off], loading: false });
  const view = globalThis.exposed;
  for (const start of [() => view.startExclude("principal", { value: "sa", count: 1 }), () => view.toggleRule(off)]) {
    calls.length = 0;
    await start();
    await view.confirmExclude();
    assert.deepEqual(writes(calls), []);
    const html = await renderView("NoiseView.svelte", { rules: [off], loading: false, pending: view.pending() });
    has(html, "<b>10</b> de <b>20</b> eventos desde el ", ack);
    lacks(html, "eventos en l");
    view.understand();
    await start();
    await view.confirmExclude();
    assert.deepEqual(writes(calls), [], "a new answer clears the acknowledgement");
    view.understand();
    await view.confirmExclude();
    assert.equal(writes(calls).length, 1);
  }
});

test("navigation lists the dedicated integrity view after reports and its icon is known", async () => {
  const { NAV_ITEMS, VIEW_IDS } = await load("constants.js");
  const ids = NAV_ITEMS.map((item) => item.id);
  assert.equal(ids.indexOf("integrity"), ids.indexOf("reports") + 1);
  assert.ok(VIEW_IDS.includes("integrity"));
  assert.deepEqual(VIEW_IDS, ids);
  const icon = await renderView("icons/Icon.svelte", {}, { name: "integrity" });
  has(icon, "<svg", "<path");
});

test("integrity navigation and view strings exist in ES and EN with key parity", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  const keys = [
    "nav.integrity", "listTitle.integrity", "hint.integrity", "status.view.integrity",
    "status.instance", "status.seals", "integrity.filterInstance", "integrity.noInstances",
    "integrity.emptyInstancesTitle", "integrity.emptyInstancesDetail", "integrity.missingHours",
    "integrity.sealsNone", "integrity.sealsZero", "integrity.sealsSummary", "integrity.refresh",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["nav.integrity"], "Integridad");
  assert.equal(dictionaries.en["nav.integrity"], "Integrity");
  assert.equal(dictionaries.es["listTitle.integrity"], "integridad · {instance}");
  assert.equal(dictionaries.es["status.view.integrity"], "integridad");
  assert.equal(dictionaries.es["integrity.sealsSummary"], "Sellos: {count} · último sello: {last}");
  assert.equal(dictionaries.es["integrity.missingHours"], "Horas cerradas sin sello: {count}");
});

test("the complete count names its period in correct Spanish", async () => {
  for (const [range, words] of [["24h", "en las últimas 24 horas"], ["7d", "en los últimos 7 días"], ["30d", "en los últimos 30 días"]]) {
    const preview = { status: "ok", result: { ...older, partial: false, range } };
    has(await renderView("ExclusionBuilder.svelte", { preview }, { initial: conds(1) }), "Todos a la vez: 10 de 20 eventos " + words + ".");
  }
  const pending = { field: "principal", value: "sa", pattern: "sa", loading: false, matched: 3, total: 9 };
  has(await renderView("NoiseView.svelte", { rules: [], loading: false, pending }, { range: "30d" }), "eventos en los últimos 30 días.");
});

test("a superseded preview is cancelled", async () => {
  const calls = fakeServer(new Promise(() => {}));
  await renderView("NoiseView.svelte", { rules: [], loading: false });
  const view = globalThis.exposed;
  view.startExclude("principal", { value: "a", count: 1 });
  view.startExclude("principal", { value: "b", count: 1 });
  assert.deepEqual(calls.map((c) => c.signal.aborted), [true, false]);
  view.cancelExclude();
  assert.equal(calls[1].signal.aborted, true);
});

test("re-enabling a rule previews and warns before the PATCH", async () => {
  const off = rule(3, { enabled: false, scope: "instance", instance_id: "i1" });
  const stored = [off];
  const calls = fakeServer(risky, stored);
  await renderView("NoiseView.svelte", { rules: [off], loading: false });
  const view = globalThis.exposed;
  await view.toggleRule(off);
  assert.deepEqual(writes(calls), []);
  assert.deepEqual(sent(calls).at(-1), { method: "POST", path: "/api/exclusions/preview", body: { conditions: conds(3), range: "24h", instance_id: "i1" } });
  has(await renderView("NoiseView.svelte", { rules: [off], loading: false, pending: view.pending() }),
    "¿Activar la regla", "40 inicios de sesión fallidos", "Fuerza bruta", "Activar de todos modos", "se puede falsificar", "no se distinguen algunos símbolos", "archivos de auditoría");

  // Somebody else widens it: the stored rule is previewed again, not enabled.
  stored[0] = { ...off, conditions: conds(1), updated_at: "2026-05-03T00:00:00Z" };
  calls.length = 0;
  await view.confirmExclude();
  assert.deepEqual(writes(calls), []);
  assert.deepEqual(sent(calls).at(-1).body.conditions, conds(1));
  has(await renderView("NoiseView.svelte", { rules: stored, loading: false, pending: view.pending() }), "La regla cambió");
  await view.confirmExclude();
  assert.deepEqual(writes(calls), [{ method: "PATCH", path: "/api/exclusions/r3", body: { enabled: true } }]);

  const on = rule(1);
  calls.length = 0;
  await view.toggleRule(on);
  assert.deepEqual(writes(calls), [{ method: "PATCH", path: "/api/exclusions/r1", body: { enabled: false } }]);
});

const timelineFilters = { principal: "alice", client_host: "", instance: "", range: "24h" };
const timelineResult = {
  items: [
    { id: "t1", occurred_at: "2024-05-09T03:00:00Z", instance_id: "i1", database_name: "ventas", category: "dml", action: "SELECT", principal: "alice", client_host: "1.2.3.4", object_name: "dbo.T", success: true, sequence_no: 1 },
    { id: "t2", occurred_at: "2024-05-10T04:00:00Z", instance_id: "i2", database_name: "", category: "login", action: "LOGIN_FAILED", principal: "alice", client_host: "1.2.3.4", object_name: "", success: false, sequence_no: 2 },
  ],
  total: 2, limit: 200, offset: 0, truncated: false,
};

test("timeline view lists chronological events grouped by day and opens the event drawer", async () => {
  const html = await renderView(
    "TimelineView.svelte",
    { result: timelineResult, loading: false, selectedId: "t1" },
    { filters: timelineFilters, page: 1, now: testNow, instances: [{ id: "i1", name: "SQL 01" }] }
  );
  has(html, "hora", "instancia", "base", "categoría", "acción", "principal", "host", "objeto", "resultado",
    "i1", "i2", "ventas", "SELECT", "LOGIN_FAILED", "alice", "1.2.3.4", "dbo.T", "éxito", "fallido",
    'class="detail-row"', "payload original");
  assert.equal(count(html, 'class="timeline-day"'), 2);
  assert.ok(html.indexOf("SELECT") !== -1 && html.indexOf("SELECT") < html.indexOf("LOGIN_FAILED"));
});

test("timeline view validates the scope, shows empty/error/truncated states and paging", async () => {
  const props = { filters: { ...timelineFilters, principal: "", client_host: "" }, page: 1, now: testNow, instances: [] };
  has(await renderView("TimelineView.svelte", { loading: false }, props), "Indique una cuenta o una IP de cliente.");
  has(await renderView("TimelineView.svelte", { loading: false, result: { items: [], total: 0, limit: 200, offset: 0, truncated: false } }, { ...props, filters: timelineFilters }),
    "No hay eventos para esta cuenta o IP");
  has(await renderView("TimelineView.svelte", { loading: false, error: "falló la red" }, { ...props, filters: timelineFilters }),
    "falló la red", "reintentar");

  const truncated = await renderView(
    "TimelineView.svelte",
    { loading: false, result: { ...timelineResult, total: 450, truncated: true } },
    { ...props, filters: timelineFilters, page: 1 }
  );
  has(truncated, "Se muestran 2 de 450 eventos; hay más resultados.", "página 1/3", "siguiente ›");
  assert.match(truncated, /<button[^>]*disabled[^>]*>\s*‹ anterior/);
});

test("timeline view requests /api/timeline with stable scope, instance, range and paging", async () => {
  const calls = [];
  globalThis.fetch = async (path) => {
    calls.push(path);
    return { ok: true, status: 200, json: async () => timelineResult };
  };
  globalThis.effects = [];
  await renderView("TimelineView.svelte", {}, {
    filters: { principal: "alice", client_host: "1.2.3.4", instance: "i2", range: "7d" },
    page: 2, now: testNow, instances: [],
  });
  const effects = globalThis.effects;
  globalThis.effects = undefined;
  effects.forEach((run) => run());
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(calls.length, 1);
  const url = new URL(calls[0], "http://x");
  assert.equal(url.pathname, "/api/timeline");
  assert.equal(url.searchParams.get("principal"), "alice");
  assert.equal(url.searchParams.get("client_host"), "1.2.3.4");
  assert.equal(url.searchParams.get("instance"), "i2");
  assert.equal(url.searchParams.get("range"), "7d");
  assert.equal(url.searchParams.get("limit"), "200");
  assert.equal(url.searchParams.get("offset"), "200");

  calls.length = 0;
  globalThis.effects = [];
  await renderView("TimelineView.svelte", {}, {
    filters: { principal: "", client_host: "", instance: "", range: "24h" },
    page: 1, now: testNow, instances: [],
  });
  const emptyEffects = globalThis.effects;
  globalThis.effects = undefined;
  emptyEffects.forEach((run) => run());
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepEqual(calls, []);
});

const suggestionsData = {
  range: "24h", total: 100,
  fields: {
    principal: [
      { value: "User_Dev_02", count: 80, excluded: false },
      { value: "sa", count: 8, excluded: true },
      { value: "rare", count: 2, excluded: false },
    ],
    action: [{ value: "SELECT", count: 5, excluded: false }],
    application: [],
    database: [{ value: "ventas", count: 12, excluded: false }],
    host_name: [],
    client_host: [{ value: "10.0.0.5", count: 1, excluded: false }],
    object: [],
  },
};
const overviewData = {
  range: "24h", active_rules: 1, hidden_events: 936, affected_alarms: 0, partial: false,
  covered_from: "2024-05-01T00:00:00Z",
};

test("exclusions redesign shows KPI cards, tabs and the suggestions master-detail", async () => {
  const html = await renderView("NoiseView.svelte", {
    rules: [rule(1)], loading: false, suggestions: suggestionsData, sugLoading: false,
    overview: overviewData, overviewLoading: false, tab: "suggestions", selectedField: "principal", valueFilter: "",
  }, { range: "24h" });
  has(html, "reglas activas", "936", "eventos ocultos en últimas 24 h", "alarmas que perderían eventos",
    'role="tablist"', 'role="tab"', 'aria-selected="true"',
    "Sugerencias", "Reglas", "noise-tab-n\">6</span>", "noise-tab-n\">1</span>",
    "Usuario", "Acción", "Aplicación", "Base de datos", "Dirección IP", "Máquina", "Objeto",
    "User_Dev_02", "excluido", "Excluir…", "filtrar valor…", 'aria-label="Filtrar valores"',
    "Un valor con Excluir… crea una regla de un criterio.");
  assert.equal(count(html, 'id="noise-field-'), 7);
  assert.match(html, /id="noise-field-principal"[^>]*aria-pressed="true"/);
  assert.ok(html.indexOf("User_Dev_02") < html.indexOf('title="sa"'), "higher count first");
  assert.ok(html.indexOf('title="sa"') < html.indexOf('title="rare"'), "lower count last");
  assert.match(html, /class="noise-badge">excluido<\/span>/);
  lacks(html, "criterios (deben cumplirse todos)");
});

test("exclusions suggestions filter values and select another field", async () => {
  const filtered = await renderView("NoiseView.svelte", {
    rules: [], loading: false, suggestions: suggestionsData, sugLoading: false, overview: overviewData,
    tab: "suggestions", selectedField: "principal", valueFilter: "dev",
  }, { range: "24h" });
  has(filtered, "User_Dev_02");
  lacks(filtered, "rare", 'title="sa"');

  const action = await renderView("NoiseView.svelte", {
    rules: [], loading: false, suggestions: suggestionsData, sugLoading: false, overview: overviewData,
    tab: "suggestions", selectedField: "action", valueFilter: "",
  }, { range: "24h" });
  has(action, "SELECT", "Excluir…");
  lacks(action, "User_Dev_02");

  const host = await renderView("NoiseView.svelte", {
    rules: [], loading: false, suggestions: suggestionsData, sugLoading: false, overview: overviewData,
    tab: "suggestions", selectedField: "client_host", valueFilter: "",
  }, { range: "24h" });
  has(host, "10.0.0.5", "Excluir…");
});

test("exclusions overview shows estimated and covered-from when partial", async () => {
  const html = await renderView("NoiseView.svelte", {
    rules: [], loading: false, suggestions: suggestionsData, sugLoading: false,
    overview: { ...overviewData, partial: true, hidden_events: 12, covered_from: "2024-05-01T10:00:00Z" },
    overviewLoading: false, tab: "suggestions", selectedField: "principal",
  }, { range: "7d" });
  has(html, "estimado", "desde", "12", "eventos ocultos en últimos 7 días", "2024");
});

test("exclusions rules tab keeps the rules table separate from suggestions", async () => {
  const html = await renderView("NoiseView.svelte", {
    rules: [rule(1), rule(3)], loading: false, suggestions: suggestionsData, sugLoading: false,
    overview: overviewData, overviewLoading: false, tab: "rules", selectedField: "principal",
  });
  has(html, 'id="noise-tab-rules"', 'aria-selected="true"', "criterios (deben cumplirse todos)", "creada por luis");
  assert.match(html, /id="noise-tab-rules"[^>]*aria-selected="true"|aria-selected="true"[^>]*id="noise-tab-rules"/);
  lacks(html, "User_Dev_02");
});

test("active recommended alerts offer edit to admins and disable it for viewers", async () => {
  const templates = [template("brute", { active: true, rule_id: "r1", rule_enabled: true })];
  const html = await renderView("RecommendedAlerts.svelte", { templates }, { instances: [], onEditRule: () => {} });
  has(html, "editar", "ver regla");
  const viewer = await renderView("RecommendedAlerts.svelte", { templates }, { instances: [], ro: true }, "viewer");
  assert.match(viewer, /<button[^>]*disabled[^>]*>editar/);

  const seen = [];
  await renderView("RecommendedAlerts.svelte", { templates }, { instances: [], onEditRule: (id) => seen.push(id) });
  globalThis.exposedByComponent["RecommendedAlerts.svelte"].editActive({ rule_id: "r1" });
  assert.deepEqual(seen, ["r1"]);
});

test("classified recommended template groups under data with explanation and coverage gap", async () => {
  const templates = [template("classified", {
    name: { es: "Acceso a datos clasificados" },
    explanation: { es: "Solo cuenta cuando el inventario conoce la tabla." },
    severity: "high",
    classified: true,
    inputs: [],
    coverage_gaps: [{ instance_id: "i1", missing_categories: ["dml"] }],
  })];
  const html = await renderView("RecommendedAlerts.svelte", { templates }, { instances: [{ id: "i1", name: "SRV1" }] });
  has(html, "Datos y estructura", "Acceso a datos clasificados", "Solo cuenta cuando el inventario conoce la tabla.",
    "SRV1 no audita", "lectura y cambio de datos (DML)");
});

test("classified template activates with no inputs", async () => {
  const classified = {
    key: "classified", name: { es: "Acceso a datos clasificados" },
    explanation: { es: "x" }, severity: "high", threshold: 1, window_seconds: 3600,
    categories: ["dml"], filter: { category: "dml", success: true },
    group_by: ["principal", "object_name", "instance_id"], classified: true, inputs: [], coverage_gaps: [],
  };
  const html = await renderView("ActivateTemplate.svelte", {}, { template: classified, now: testNow });
  has(html, "activar · Acceso a datos clasificados", "activar alarma");
  assert.ok(!/<input\b/.test(html), "classified has no template inputs");
  lacks(html, "consola más nueva");
});

test("rule form edits special conditions instead of showing read-only condition text", async () => {
  const ruleWithConditions = {
    id: "r1", name: "Brute force", filter: { category: "login", success: true },
    group_by: ["principal"], threshold: 1, window_seconds: 3600, silence_minutes: 0,
    enabled: true, channels: [], after_failures: { count: 5, window_seconds: 300 },
    outside_schedule: { days: ["mon", "fri"], from: "08:00", to: "18:00" },
    first_seen: { learning_days: 7 }, rows_over: 10000, classified: true,
  };
  const html = await renderView("RuleForm.svelte", {}, { rule: ruleWithConditions, instances: [], now: testNow });
  has(html, "condiciones adicionales", "inicios fallidos antes del correcto", "periodo de aprendizaje (días)",
    "avisar por encima de (filas en una sentencia)", "solo tablas clasificadas", "08:00", "18:00");
  lacks(html, "solo un inicio de sesión correcto tras", "solo fuera de", "solo sentencias con más de",
    "solo eventos sobre tablas clasificadas", "se conservan al guardar");
});

test("timeline and exclusions redesign strings exist in ES and EN", () => {
  const keys = [
    "nav.timeline", "listTitle.timeline", "hint.timeline", "status.view.timeline",
    "timeline.needScope", "timeline.empty", "timeline.unable", "timeline.loading", "timeline.truncated",
    "timeline.thTime", "timeline.thInstance", "timeline.thDatabase", "timeline.thCategory", "timeline.thAction",
    "timeline.thPrincipal", "timeline.thHost", "timeline.thObject", "timeline.thResult",
    "noise.tab.suggestions", "noise.tab.rules", "noise.kpi.activeRules", "noise.kpi.hiddenEvents",
    "noise.kpi.affectedAlarms", "noise.kpi.estimated", "noise.kpi.coveredFrom", "noise.filterValues",
    "noise.viewRule", "noise.suggestionsNote", "condition.classified", "rec.form.classified",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["nav.timeline"], "Línea de tiempo");
  assert.equal(dictionaries.es["noise.tab.suggestions"], "Sugerencias");
  assert.equal(dictionaries.es["noise.tab.rules"], "Reglas");
});

test("rule grouping offers object_name with its ES/EN label and checks it when loaded", async () => {
  const { GROUP_BY_FIELDS } = await load("constants.js");
  assert.ok(GROUP_BY_FIELDS.some((field) => field.value === "object_name"));
  assert.equal(dictionaries.es["groupBy.object_name"], "objeto");
  assert.equal(dictionaries.en["groupBy.object_name"], "object");
  const ruleWithObjectName = {
    id: "r-group", name: "Classified", filter: { category: "dml" },
    group_by: ["principal", "object_name", "instance_id"], threshold: 1,
    window_seconds: 3600, silence_minutes: 0, enabled: true, classified: true,
    channels: [],
  };
  const html = await renderView("RuleForm.svelte", {}, { rule: ruleWithObjectName, instances: [], now: testNow });
  has(html, "agrupar", "<span>objeto</span>", "objeto");
  assert.match(html, /<input[^>]*type="checkbox"[^>]*checked[^>]*>\s*<span>objeto<\/span>|<input[^>]*checked[^>]*type="checkbox"[^>]*>\s*<span>objeto<\/span>/);
});

// ---------- v0.1.52: signed evidence, scheduled reports, maintenance windows ----------

const evidenceFilters = {
  q: "ignored search", range: "custom", from: "2026-05-01T00:00:00Z", to: "2026-05-01T01:00:00Z",
  instance: "i1", database: "ventas", object: "dbo.T", label: "sensitive", statement_q: "drop",
  include_batches: true, category: "ddl", outcome: "failed", status: "active", rule: "",
  principal: "ana", client_host: "10.0.0.9", preset: "", timezone: "", dba: "",
};

function downloadDom() {
  const downloads = [];
  const previous = { window: globalThis.window, document: globalThis.document };
  const previousCreate = URL.createObjectURL;
  const previousRevoke = URL.revokeObjectURL;
  globalThis.window = {};
  globalThis.document = {
    documentElement: { lang: "" },
    body: { appendChild() {} },
    createElement: () => ({
      href: "",
      download: "",
      click() { downloads.push(this.download); },
      remove() {},
    }),
  };
  URL.createObjectURL = () => "blob:test";
  URL.revokeObjectURL = () => {};
  return {
    downloads,
    restore() {
      if (previous.window === undefined) delete globalThis.window;
      else globalThis.window = previous.window;
      if (previous.document === undefined) delete globalThis.document;
      else globalThis.document = previous.document;
      URL.createObjectURL = previousCreate;
      URL.revokeObjectURL = previousRevoke;
    },
  };
}

function downloadResponse(filename, content = "zip") {
  return {
    ok: true, status: 200,
    headers: { get: (name) => (name.toLowerCase() === "content-disposition" ? `attachment; filename="${filename}"` : null) },
    blob: async () => new Blob([content]),
  };
}

test("signed evidence dialog prefills the range and downloads the compatible audit filters", async () => {
  const dom = downloadDom();
  const calls = [];
  globalThis.fetch = async (path, init = {}) => {
    calls.push({ path, method: init.method, headers: init.headers });
    return downloadResponse("evidence-range.zip");
  };
  try {
    const html = await renderView("EvidenceDialog.svelte", {}, {
      filters: evidenceFilters, now: testNow, onClose() {},
    });
    has(html, "Evidencia firmada", "Desde", "Hasta", "Horas en America/Tegucigalpa", "Descargar ZIP");
    has(html, "La búsqueda de texto y el resultado no se incluyen");
    const view = globalThis.exposedByComponent["EvidenceDialog.svelte"];
    await view.submit(click);
    assert.equal(calls.length, 1);
    assert.equal(calls[0].method, "GET");
    assert.ok(calls[0].headers.Authorization.startsWith("Bearer "));
    const url = new URL(calls[0].path, "http://x");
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
    assert.equal(url.searchParams.has("q"), false);
    assert.equal(url.searchParams.has("outcome"), false);
    assert.deepEqual(dom.downloads, ["evidence-range.zip"]);
    assert.match(view.notice(), /evidence-range\.zip/);
    assert.equal(view.error(), "");
  } finally {
    dom.restore();
  }
});

test("signed evidence dialog validates an explicit range and shows errors", async () => {
  let fetched = 0;
  globalThis.fetch = async () => { fetched++; return downloadResponse("x.zip"); };
  await renderView("EvidenceDialog.svelte", {}, {
    filters: { ...evidenceFilters, range: "all", from: "", to: "" }, now: testNow, onClose() {},
  });
  const view = globalThis.exposedByComponent["EvidenceDialog.svelte"];
  await view.submit(click);
  assert.equal(fetched, 0);
  assert.equal(view.error(), "Indica desde y hasta para la evidencia.");
  view.setRange("2026-05-01T12:00", "2026-05-01T11:00");
  await view.submit(click);
  assert.equal(fetched, 0);
  assert.equal(view.error(), "Hasta debe ser posterior a Desde.");
  view.setRange("2026-05-01T10:00", "2026-05-01T11:00");
  globalThis.fetch = async () => ({ ok: false, status: 400, json: async () => ({ error: "to must be after from" }) });
  await view.submit(click);
  assert.match(view.error(), /to must be after from/);
});

test("incident detail downloads the signed evidence package and shows server errors", async () => {
  const dom = downloadDom();
  const detail = {
    id: "n1", rule_id: "r1", status: "open", opened_at: "2026-05-01T09:00:00Z", event_count: 1,
    rule: { name: "Regla", filter: {}, threshold: 1 }, group: { instance_id: "i1" }, changes: [],
  };
  const calls = [];
  globalThis.fetch = async (path, init = {}) => {
    calls.push({ path, method: init.method, headers: init.headers });
    return downloadResponse("evidence-incident-n1.zip");
  };
  try {
    const html = await renderView("IncidentDetail.svelte", {
      detail, breakdown: { tops: {} }, events: { items: [], total: 0, limit: 25, offset: 0 },
    }, { id: "n1", now: testNow });
    has(html, "Descargar evidencia firmada");
    const view = globalThis.exposedByComponent["IncidentDetail.svelte"];
    await view.downloadEvidence();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].path, "/api/evidence?incident_id=n1");
    assert.equal(calls[0].method, "GET");
    assert.deepEqual(dom.downloads, ["evidence-incident-n1.zip"]);
    globalThis.fetch = async () => ({ ok: false, status: 404, json: async () => ({ error: "incident not found" }) });
    await view.downloadEvidence();
    assert.match(view.actionError(), /incident not found/);
  } finally {
    dom.restore();
  }
});

test("audit log filters expose the signed evidence action", async () => {
  const base = {
    q: "", range: "all", from: "", to: "", instance: "", database: "", object: "", label: "", statement_q: "",
    category: "", outcome: "any", status: "active", rule: "", principal: "", client_host: "", preset: "",
    timezone: "", dba: "", include_batches: false,
  };
  let opened = 0;
  const html = await renderView("Filters.svelte", {}, {
    filters: base, overview: { event_count: 0, events_by_category: {} }, instanceOptions: [], databaseOptions: [],
    hasActiveFilters: false, onToggleCategory() {}, onSearchInput() {}, onSearchSubmit() {}, onLabelInput() {},
    onLabelSubmit() {}, onStatementInput() {}, onStatementSubmit() {}, onFilterChange() {}, onClearAll() {},
    onEvidence: () => opened++,
  });
  has(html, "Evidencia firmada");
  assert.match(html, /<button[^>]*>\s*Evidencia firmada/);
});

const scheduleFixtures = [
  {
    id: "s1", name: "Semanal ventas", kind: "instance", instance_id: "i1", range: "7d",
    cadence: "weekly", weekday: 1, time_of_day: "08:00", format: "pdf", channel_ids: ["c1"],
    enabled: true, last_run_at: "2026-05-01T14:00:00Z", last_status: "ok", last_file: "/data/report-runs/s1/run.pdf",
    principal: "", preset: "", created_at: "2026-04-01T10:00:00Z", created_by: "admin", updated_at: "2026-04-01T10:00:00Z",
  },
  {
    id: "s2", name: "Riesgo diario", kind: "risk", instance_id: "", range: "24h",
    cadence: "daily", weekday: null, time_of_day: "06:30", format: "csv", channel_ids: ["c2"],
    enabled: false, last_run_at: null, last_status: "", last_file: "",
    principal: "", preset: "xp_cmdshell_use", created_at: "2026-04-02T10:00:00Z", created_by: "admin", updated_at: "2026-04-02T10:00:00Z",
  },
];
const channelFixtures = [
  { id: "c1", name: "Ops", type: "email", enabled: true },
  { id: "c2", name: "Slack", type: "slack", enabled: true },
];
const instanceFixtures = [{ id: "i1", name: "SQL 01" }];

test("scheduled reports section lists schedules with cadence, channels, status and admin actions", async () => {
  const html = await renderView("ReportSchedules.svelte", {
    schedules: scheduleFixtures, loading: false, channels: channelFixtures,
  }, { instances: instanceFixtures, now: testNow });
  has(html, "Informes programados", "Semanal ventas", "Riesgo diario", "Instancia", "Riesgo",
    "últimos 7 días", "últimas 24 h", "semanal", "lunes", "08:00", "diaria", "06:30", "PDF", "CSV",
    "Ops", "Slack", "última ejecución", "ok", "sin ejecutar", "descargar último", "editar", "eliminar",
    "+ nuevo informe programado");
  assert.match(html, /<button[^>]*disabled[^>]*>\s*descargar último/);
  assert.ok(!/<button[^>]*disabled[^>]*>\s*\+ nuevo informe programado/.test(html), "admin can create");
});

test("scheduled reports are read-only for viewers", async () => {
  const html = await renderView("ReportSchedules.svelte", {
    schedules: scheduleFixtures, loading: false, channels: [],
  }, { instances: instanceFixtures, now: testNow }, "viewer");
  has(html, "Semanal ventas", "Riesgo diario", "descargar último");
  assert.match(html, /<button[^>]*disabled[^>]*>\s*\+ nuevo informe programado/);
  assert.match(html, /<button[^>]*disabled[^>]*>\s*editar/);
  assert.match(html, /<button[^>]*disabled[^>]*>\s*eliminar/);
});

test("scheduled report form renders fields for each kind and mirrors server rules", async () => {
  const html = await renderView("ReportScheduleForm.svelte", {
    name: "Informe", kind: "principal", instance_id: "i1", principal: "dbo*", preset: "",
    range: "30d", cadence: "weekly", weekday: "3", time_of_day: "07:15", format: "pdf",
    channel_ids: ["c1"], enabled: true,
  }, { schedule: null, channels: channelFixtures, instances: instanceFixtures, onClose() {}, onSaved() {} });
  has(html, "Nuevo informe programado", "nombre", "tipo", "instancia (opcional)", "usuario o patrón (opcional)",
    "rango", "frecuencia", "día de la semana", "hora (HH:MM)", "formato", "canales de notificación",
    "Ops", "Slack", "activo", "Guardar informe programado");
  const risk = await renderView("ReportScheduleForm.svelte", {
    name: "Riesgo", kind: "risk", instance_id: "", principal: "", preset: "ddl_by_non_dba",
    range: "24h", cadence: "daily", weekday: "", time_of_day: "06:00", format: "csv",
    channel_ids: [], enabled: true,
  }, { schedule: null, channels: channelFixtures, instances: instanceFixtures, onClose() {}, onSaved() {} });
  has(risk, "preset (opcional)", "ddl_by_non_dba", "predeterminado (brute_force_success)", "Sin canal elegido");
  lacks(risk, "día de la semana");
});

test("saving a scheduled report validates, posts the payload and surfaces server errors", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    return { ok: true, status: 201, json: async () => ({ id: "s9", name: "Nuevo" }) };
  };
  const saved = [];
  await renderView("ReportScheduleForm.svelte", {
    name: " Nuevo ", kind: "risk", instance_id: "i1", principal: "", preset: "xp_cmdshell_use",
    range: "7d", cadence: "weekly", weekday: "1", time_of_day: "09:30", format: "pdf",
    channel_ids: ["c1", "c2", "c1"], enabled: false,
  }, { schedule: null, channels: channelFixtures, instances: instanceFixtures, onClose() {}, onSaved: (s) => saved.push(s) });
  const view = globalThis.exposedByComponent["ReportScheduleForm.svelte"];
  await view.submit(click);
  assert.deepEqual(calls, [{
    method: "POST", path: "/api/report-schedules",
    body: {
      name: "Nuevo", kind: "risk", instance_id: "i1", range: "7d", cadence: "weekly", weekday: 1,
      time_of_day: "09:30", format: "pdf", channel_ids: ["c1", "c2"], enabled: false, preset: "xp_cmdshell_use",
    },
  }]);
  assert.equal(saved.length, 1);

  calls.length = 0;
  await renderView("ReportScheduleForm.svelte", {
    name: " ", kind: "instance", instance_id: "", principal: "", preset: "",
    range: "24h", cadence: "weekly", weekday: "", time_of_day: "25:00", format: "csv",
    channel_ids: [], enabled: true,
  }, { schedule: null, channels: [], instances: [], onClose() {}, onSaved() {} });
  const invalid = globalThis.exposedByComponent["ReportScheduleForm.svelte"];
  await invalid.submit(click);
  assert.equal(calls.length, 0);
  assert.equal(invalid.errors().name, "schedules.err.nameRequired");
  assert.equal(invalid.errors().weekday, "schedules.err.weekdayRequired");
  assert.equal(invalid.errors().time_of_day, "schedules.err.time");

  globalThis.fetch = async () => ({ ok: false, status: 400, json: async () => ({ error: "channel_ids must reference existing notification channels" }) });
  await renderView("ReportScheduleForm.svelte", {
    name: "Nuevo", kind: "instance", instance_id: "", principal: "", preset: "",
    range: "24h", cadence: "daily", weekday: "", time_of_day: "08:00", format: "csv",
    channel_ids: ["missing"], enabled: true,
  }, { schedule: null, channels: [], instances: [], onClose() {}, onSaved() {} });
  const failing = globalThis.exposedByComponent["ReportScheduleForm.svelte"];
  await failing.submit(click);
  assert.match(failing.saveError(), /channel_ids must reference existing notification channels/);
});

test("scheduled reports toggle, delete, download the latest file and reload", async () => {
  const dom = downloadDom();
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, ...(body ? { body: JSON.parse(body) } : {}) });
    if (path === "/api/report-schedules" && method === "GET") return { ok: true, status: 200, json: async () => scheduleFixtures };
    if (path === "/api/notification-channels") return { ok: true, status: 200, json: async () => channelFixtures };
    if (path === "/api/report-schedules/s2" && method === "PUT") return { ok: true, status: 200, json: async () => ({ ...scheduleFixtures[1], enabled: true }) };
    if (path === "/api/report-schedules/s1" && method === "DELETE") return { ok: true, status: 204, json: async () => null };
    if (path === "/api/report-schedules/s1/latest") return downloadResponse("run.pdf");
    return { ok: true, status: 200, json: async () => [] };
  };
  try {
    await renderView("ReportSchedules.svelte", { schedules: scheduleFixtures, loading: false }, { instances: instanceFixtures });
    const view = globalThis.exposedByComponent["ReportSchedules.svelte"];
    await view.loadChannels();
    assert.equal(calls.at(-1).path, "/api/notification-channels");
    calls.length = 0;
    await view.toggleSchedule(scheduleFixtures[1]);
    assert.deepEqual(calls[0], { method: "PUT", path: "/api/report-schedules/s2", body: { enabled: true } });
    assert.ok(calls.some((call) => call.method === "GET" && call.path === "/api/report-schedules"));
    calls.length = 0;
    await view.downloadLatest(scheduleFixtures[1]);
    assert.equal(calls.length, 0, "no latest file means no request");
    await view.downloadLatest(scheduleFixtures[0]);
    assert.equal(calls[0].path, "/api/report-schedules/s1/latest");
    assert.deepEqual(dom.downloads, ["run.pdf"]);
    calls.length = 0;
    await view.deleteSchedule(scheduleFixtures[0]);
    assert.deepEqual(calls[0], { method: "DELETE", path: "/api/report-schedules/s1" });
  } finally {
    dom.restore();
  }
});

const maintenanceFixtures = [
  {
    id: "w-active", instance_id: null, starts_at: "2026-05-01T09:00:00Z", ends_at: "2026-05-01T11:00:00Z",
    note: "Cambio de disco", created_by: "admin", created_at: "2026-04-30T10:00:00Z", active: true,
  },
  {
    id: "w-next", instance_id: "i1", starts_at: "2026-05-01T12:00:00Z", ends_at: "2026-05-01T13:00:00Z",
    note: "Parcheo", created_by: "admin", created_at: "2026-04-30T10:00:00Z", active: false,
  },
  {
    id: "w-past", instance_id: null, starts_at: "2026-05-01T07:00:00Z", ends_at: "2026-05-01T08:00:00Z",
    note: "Ventana anterior", created_by: "admin", created_at: "2026-04-29T10:00:00Z", active: false,
  },
];

test("maintenance windows section lists active, upcoming and past windows with matching rules explanation", async () => {
  const html = await renderView("MaintenanceWindows.svelte", {
    windows: maintenanceFixtures, loading: false,
  }, { instances: instanceFixtures, now: Date.parse("2026-05-01T10:05:00Z") });
  has(html, "Ventanas de mantenimiento", "no se envían las notificaciones", "los incidentes siguen abriéndose",
    "reglas de esa instancia", "Todas las instancias", "SQL 01", "Cambio de disco", "Parcheo",
    "Ventana anterior", "activa", "próxima", "pasada", "Todas las instancias", "Horas en America/Tegucigalpa",
    "+ nueva ventana");
});

test("maintenance windows are read-only for viewers", async () => {
  const html = await renderView("MaintenanceWindows.svelte", {
    windows: maintenanceFixtures, loading: false,
  }, { instances: instanceFixtures, now: Date.parse("2026-05-01T10:05:00Z") }, "viewer");
  has(html, "Ventanas de mantenimiento", "Cambio de disco");
  assert.match(html, /<button[^>]*disabled[^>]*>\s*\+ nueva ventana/);
  assert.match(html, /<button[^>]*disabled[^>]*>\s*editar/);
  assert.match(html, /<button[^>]*disabled[^>]*>\s*eliminar/);
});

test("maintenance window form renders instance select, platform zone times and note", async () => {
  const html = await renderView("MaintenanceWindowForm.svelte", {
    instance_id: "", starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:00", note: "Ventana",
  }, {
    window: null, instances: instanceFixtures, zone: "America/Tegucigalpa", onClose() {}, onSaved() {},
  });
  has(html, "Nueva ventana de mantenimiento", "instancia", "Todas las instancias", "SQL 01",
    "desde *", "hasta *", "nota", "Las horas se interpretan en America/Tegucigalpa", "Guardar ventana");
});

test("saving a maintenance window converts platform time to RFC3339 UTC and validates the order", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    return { ok: true, status: 201, json: async () => ({ id: "w9" }) };
  };
  const saved = [];
  await renderView("MaintenanceWindowForm.svelte", {
    instance_id: "", starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:30", note: " Ventana ",
  }, {
    window: null, instances: instanceFixtures, zone: "America/Tegucigalpa",
    onClose() {}, onSaved: (w) => saved.push(w),
  });
  const view = globalThis.exposedByComponent["MaintenanceWindowForm.svelte"];
  await view.submit(click);
  assert.deepEqual(calls, [{
    method: "POST", path: "/api/maintenance-windows",
    body: { instance_id: null, starts_at: "2026-05-01T16:00:00Z", ends_at: "2026-05-01T17:30:00Z", note: "Ventana" },
  }]);
  assert.equal(saved.length, 1);

  calls.length = 0;
  await renderView("MaintenanceWindowForm.svelte", {
    instance_id: "i1", starts_local: "2026-05-01T11:00", ends_local: "2026-05-01T10:00", note: "",
  }, {
    window: null, instances: instanceFixtures, zone: "America/Tegucigalpa", onClose() {}, onSaved() {},
  });
  const invalid = globalThis.exposedByComponent["MaintenanceWindowForm.svelte"];
  await invalid.submit(click);
  assert.equal(calls.length, 0);
  assert.equal(invalid.errors().ends_local, "maintenance.err.order");

  globalThis.fetch = async () => ({ ok: false, status: 400, json: async () => ({ error: "ends_at must be after starts_at" }) });
  await renderView("MaintenanceWindowForm.svelte", {
    instance_id: "i1", starts_local: "2026-05-01T10:00", ends_local: "2026-05-01T11:00", note: "",
  }, {
    window: null, instances: instanceFixtures, zone: "America/Tegucigalpa", onClose() {}, onSaved() {},
  });
  const failing = globalThis.exposedByComponent["MaintenanceWindowForm.svelte"];
  await failing.submit(click);
  assert.match(failing.saveError(), /ends_at must be after starts_at/);
});

test("maintenance windows delete and surface server errors", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, ...(body ? { body: JSON.parse(body) } : {}) });
    if (path === "/api/maintenance-windows" && method === "GET") return { ok: true, status: 200, json: async () => maintenanceFixtures };
    if (path === "/api/maintenance-windows/w-past" && method === "DELETE") return { ok: true, status: 204, json: async () => null };
    return { ok: true, status: 200, json: async () => [] };
  };
  await renderView("MaintenanceWindows.svelte", { windows: maintenanceFixtures, loading: false }, { instances: instanceFixtures, now: testNow });
  const view = globalThis.exposedByComponent["MaintenanceWindows.svelte"];
  await view.deleteWindow(maintenanceFixtures[2]);
  assert.deepEqual(calls[0], { method: "DELETE", path: "/api/maintenance-windows/w-past" });
  assert.ok(calls.some((call) => call.method === "GET" && call.path === "/api/maintenance-windows"));

  globalThis.fetch = async () => ({ ok: false, status: 400, json: async () => ({ error: "maintenance window not found" }) });
  await renderView("MaintenanceWindows.svelte", { windows: maintenanceFixtures, loading: false }, { instances: instanceFixtures, now: testNow });
  const failing = globalThis.exposedByComponent["MaintenanceWindows.svelte"];
  await failing.deleteWindow(maintenanceFixtures[0]);
  assert.match(failing.actionError(), /maintenance window not found/);
});

test("evidence, schedules and maintenance strings exist in ES and EN", () => {
  const keys = [
    "incident.evidence", "incident.evidenceFailed", "evidence.action", "evidence.title", "evidence.desc",
    "evidence.from", "evidence.to", "evidence.download", "evidence.downloading", "evidence.done",
    "evidence.failed", "evidence.err.range", "evidence.err.order", "evidence.filtersNote",
    "schedules.title", "schedules.intro", "schedules.new", "schedules.loading", "schedules.loadFailed",
    "schedules.empty", "schedules.kind", "schedules.kind.principal", "schedules.kind.instance", "schedules.kind.risk",
    "schedules.cadence.daily", "schedules.cadence.weekly", "schedules.weekday.0", "schedules.weekday.6",
    "schedules.range", "schedules.format", "schedules.channels", "schedules.noChannels", "schedules.lastRun",
    "schedules.neverRun", "schedules.downloadLatest", "schedules.downloadFailed", "schedules.downloaded",
    "schedules.toggleAria", "schedules.deleteConfirm", "schedules.actionFailed", "schedules.saved",
    "schedules.formNewTitle", "schedules.formEditTitle", "schedules.fName", "schedules.fKind", "schedules.fInstance",
    "schedules.fPrincipal", "schedules.fPreset", "schedules.fRange", "schedules.fCadence", "schedules.fWeekday",
    "schedules.fTime", "schedules.fFormat", "schedules.fChannels", "schedules.fEnabled",
    "schedules.err.nameRequired", "schedules.err.nameLong", "schedules.err.kind", "schedules.err.range",
    "schedules.err.cadence", "schedules.err.weekdayRequired", "schedules.err.time", "schedules.err.format",
    "schedules.err.channelsMax", "schedules.err.channelsEmpty", "schedules.saveFailed",
    "maintenance.title", "maintenance.explanation", "maintenance.new", "maintenance.loading",
    "maintenance.loadFailed", "maintenance.empty", "maintenance.allInstances", "maintenance.state.active",
    "maintenance.state.upcoming", "maintenance.state.past", "maintenance.editTitle", "maintenance.newTitle",
    "maintenance.fInstance", "maintenance.fStarts", "maintenance.fEnds", "maintenance.fNote",
    "maintenance.fZoneNote", "maintenance.save", "maintenance.saving", "maintenance.saveFailed",
    "maintenance.deleteConfirm", "maintenance.deleteFailed", "maintenance.err.startRequired",
    "maintenance.err.startInvalid", "maintenance.err.endRequired", "maintenance.err.endInvalid",
    "maintenance.err.order", "maintenance.err.noteLong",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["incident.evidence"], "Descargar evidencia firmada");
  assert.equal(dictionaries.es["schedules.title"], "Informes programados");
  assert.equal(dictionaries.es["maintenance.title"], "Ventanas de mantenimiento");
  assert.equal(dictionaries.es["maintenance.err.order"], "El fin debe ser posterior al inicio.");
});

function dashboardProps(attention, extra = {}) {
  const data = {
    range: { from: "2026-05-01T00:00:00Z", to: "2026-05-01T12:00:00Z", bucket_seconds: 3600 },
    totals: { events: 0, failed: 0, failed_logins: 0, ddl: 0, permission_changes: 0 },
    previous: {},
    series: [],
    by_database: [],
    top_objects: [],
    top_applications: [],
    top_failed_principals: [],
    top_failed_hosts: [],
    recent_changes: [],
    fleet: { instances: 2, agents_online: 2, agents_offline: 0, instances_without_agent: 0, items: [] },
    incidents: { open: 0, ack: 0 },
    agents_by_version: [],
    instances_without_inventory: [],
  };
  if (attention !== undefined) data.attention = attention;
  return {
    data,
    loading: false,
    failed: false,
    now: Date.parse("2026-05-01T12:00:00Z"),
    range: "24h",
    instance: "",
    instanceOptions: [],
    freshnessText: "actualizado ahora",
    freshnessTitle: "actualizado ahora",
    onRange() {},
    onInstance() {},
    onRefresh() {},
    onRetry() {},
    onAudit() {},
    onFilterAudit() {},
    onOpenEvent() {},
    onOpenAlarms() {},
    onNavigate() {},
    agents: [],
    ...extra,
  };
}

function attentionFixture(overrides = {}) {
  return {
    items: [
      { kind: "agent", code: "agent_offline", severity: "critical", instance_id: "i1", instance_name: "SQL 01", count: 2, last_at: "2026-05-01T11:55:00Z" },
      { kind: "integrity", code: "integrity_invalid", severity: "critical", instance_id: "i2", instance_name: "SQL 02", count: 1, last_at: "2026-05-01T11:00:00Z" },
      { kind: "integrity", code: "integrity_missing_hours", severity: "warn", instance_id: "i2", instance_name: "SQL 02", count: 3, last_at: null },
      { kind: "delivery", code: "deliveries_failed", severity: "warn", instance_id: null, instance_name: null, count: 4, last_at: "2026-05-01T10:30:00Z" },
      { kind: "baseline", code: "baseline_changes", severity: "info", instance_id: null, instance_name: null, count: 1, last_at: null },
    ],
    integrity: {
      last_seal_at: "2026-05-01T11:15:00Z",
      missing_hours: 7,
      instances: [
        { instance_id: "i1", name: "SQL 01", last_seal_at: "2026-05-01T11:15:00Z", missing_hours: 0, valid: true },
        { instance_id: "i2", name: "SQL 02", last_seal_at: "2026-05-01T10:15:00Z", missing_hours: 7, valid: false },
      ],
    },
    deliveries: { failed: 4, last_failed_at: "2026-05-01T10:30:00Z" },
    baseline: { changes: 1, last_change_at: "2026-05-01T09:00:00Z" },
    maintenance_active: [
      { id: "m1", instance_id: "i1", instance_name: "SQL 01", starts_at: "2026-05-01T11:30:00Z", ends_at: "2026-05-01T13:30:00Z", note: "Ventana de prueba" },
      { id: "m2", instance_id: null, instance_name: null, starts_at: "2026-05-01T11:00:00Z", ends_at: "2026-05-01T12:30:00Z", note: "" },
    ],
    ...overrides,
  };
}

test("dashboard attention band lists items, widgets and active maintenance", async () => {
  const html = await renderView("Dashboard.svelte", {}, dashboardProps(attentionFixture()));
  has(
    html,
    "Requiere atención",
    "Agente sin conexión",
    "SQL 01",
    "×2",
    "hace 5 min",
    "Cadena de integridad inválida",
    "Horas sin sellar en integridad",
    "×3",
    "Entregas de notificación fallidas",
    "×4",
    "Cambios en la línea base",
    "Mantenimiento activo",
    "Ventana de prueba",
    "Todas",
    'datetime="2026-05-01T11:30:00Z"',
    "11:30",
    "Último sello",
    "Horas sin sellar",
    "Instancias inválidas",
    "SQL 02",
    "Entregas fallidas",
    "Línea base"
  );
  assert.ok(html.includes('class="att-item sev-critical"') || html.includes("att-item sev-critical"));
  assert.ok(html.includes("sev-warn"));
  assert.ok(html.includes("sev-info"));
  assert.match(html, /<button[^>]*class="att-row[ "]/);
  assert.match(html, /class="att-row static[ "]/);
  assert.match(html, /<button[^>]*class="att-maint-row[ "]/);
});

test("dashboard attention shows all clear only without items and active maintenance", async () => {
  const empty = attentionFixture({
    items: [],
    maintenance_active: [],
    integrity: { last_seal_at: null, missing_hours: 0, instances: [] },
    deliveries: { failed: 0, last_failed_at: null },
    baseline: { changes: 0, last_change_at: null },
  });
  const clear = await renderView("Dashboard.svelte", {}, dashboardProps(empty));
  has(clear, "Requiere atención", "Todo en orden — nada requiere atención");
  lacks(clear, "Mantenimiento activo");

  const maintenanceOnly = await renderView(
    "Dashboard.svelte",
    {},
    dashboardProps(attentionFixture({ items: [] }))
  );
  has(maintenanceOnly, "Mantenimiento activo", "Ventana de prueba");
  lacks(maintenanceOnly, "Todo en orden — nada requiere atención");
});

test("dashboard renders unchanged when an older control plane omits attention", async () => {
  const html = await renderView("Dashboard.svelte", {}, dashboardProps(undefined));
  has(html, "Actividad", "Salud de la auditoría", "Resumen de la ventana seleccionada");
  lacks(html, "Requiere atención", "Todo en orden — nada requiere atención", "Mantenimiento activo", "Último sello");
});

test("dashboard attention has English labels for en", async () => {
  const html = await renderView(
    "Dashboard.svelte",
    {},
    dashboardProps(attentionFixture()),
    "admin",
    "en"
  );
  has(
    html,
    "Attention required",
    "Agent offline",
    "Integrity chain invalid",
    "Missing integrity seal hours",
    "Failed notification deliveries",
    "Baseline changes",
    "Active maintenance",
    "All",
    "Latest seal",
    "Invalid instances"
  );
});

test("dashboard attention routes items to existing views and ignores baseline/unknown", async () => {
  const calls = [];
  const data = dashboardProps(
    attentionFixture({
      items: [
        { kind: "agent", code: "agent_offline", severity: "critical", instance_id: "i1", instance_name: "SQL 01", count: 1, last_at: null },
        { kind: "integrity", code: "integrity_invalid", severity: "critical", instance_id: "i2", instance_name: "SQL 02", count: 1, last_at: null },
        { kind: "delivery", code: "deliveries_failed", severity: "warn", instance_id: null, instance_name: null, count: 1, last_at: null },
        { kind: "baseline", code: "baseline_changes", severity: "info", instance_id: null, instance_name: null, count: 1, last_at: null },
        { kind: "future", code: "future_code", severity: "weird", instance_id: null, instance_name: null, count: 1, last_at: null },
      ],
    }),
    {
      onNavigate: (view) => calls.push(["navigate", view]),
      onOpenAgents: (id) => calls.push(["agents", id]),
      onOpenIntegrity: (id) => calls.push(["integrity", id]),
    }
  );
  await renderView("Dashboard.svelte", {}, data);
  const view = globalThis.exposedByComponent["Dashboard.svelte"];
  const items = view.attention().items;
  view.activateAttention(items[0]);
  view.activateAttention(items[1]);
  view.activateAttention(items[2]);
  view.activateAttention(items[3]);
  view.activateAttention(items[4]);
  view.openMaintenance();
  assert.deepEqual(calls, [
    ["agents", "i1"],
    ["integrity", "i2"],
    ["navigate", "settings"],
    ["navigate", "alarms"],
  ]);

  const fallbackCalls = [];
  await renderView(
    "Dashboard.svelte",
    {},
    dashboardProps(attentionFixture({ items: [data.data.attention.items[0], data.data.attention.items[1]] }), {
      onNavigate: (view) => fallbackCalls.push(view),
    })
  );
  const fallback = globalThis.exposedByComponent["Dashboard.svelte"];
  const fallbackItems = fallback.attention().items;
  fallback.activateAttention(fallbackItems[0]);
  fallback.activateAttention(fallbackItems[1]);
  assert.deepEqual(fallbackCalls, ["agents", "integrity"]);

  const nullInstanceCalls = [];
  const nullAttention = attentionFixture({
    items: [
      { kind: "integrity", code: "integrity_missing_hours", severity: "warn", instance_id: null, instance_name: null, count: 2, last_at: null },
    ],
  });
  await renderView("Dashboard.svelte", {}, dashboardProps(nullAttention, {
    onOpenIntegrity: (id) => nullInstanceCalls.push(id),
    onNavigate: (view) => nullInstanceCalls.push("view:" + view),
  }));
  const nullView = globalThis.exposedByComponent["Dashboard.svelte"];
  nullView.activateAttention(nullView.attention().items[0]);
  assert.deepEqual(nullInstanceCalls, [""]);
});

const backupScheduleFixture = {
  enabled: true, cadence: "weekly", weekday: 3, time_of_day: "02:30",
  destination: "D:\\SqlAuditBackups", retention_count: 7,
  passphrase_configured: true, timezone: "America/Tegucigalpa",
  last_run_at: "2026-05-01T08:30:00Z", last_status: "ok", last_error: "",
  last_file: "sqlaudit-backup-20260501-023000.sqlbackup",
};
const backupListFixture = {
  directory: "D:\\SqlAuditBackups",
  backups: [
    { name: "sqlaudit-backup-20260501-023000.sqlbackup", size_bytes: 1572864, created_at: "2026-05-01T08:30:00Z" },
    { name: "sqlaudit-backup-20260430-023000.sqlbackup", size_bytes: 512, created_at: "2026-04-30T08:30:00Z" },
  ],
};
const backupSeed = (extra = {}) => ({
  loaded: true,
  schedule: backupScheduleFixture,
  form: backupHelpers.backupFormFrom(backupScheduleFixture),
  backups: backupListFixture,
  ...extra,
});

test("backup settings show schedule form, passphrase status, timezone and backups for admins", async () => {
  const html = await renderView("BackupSettings.svelte", backupSeed(), {});
  has(html, "Copias de seguridad", "Habilitar copias de seguridad programadas", "Frecuencia",
    "semanal", "Día de la semana", "miércoles", "Hora (HH:MM)", "Carpeta de destino", "D:\\SqlAuditBackups",
    "Retención (copias)", "Guardar configuración de copias",
    "Frase de contraseña configurada en el servidor; las copias se cifran.",
    "Zona horaria de la plataforma: America/Tegucigalpa",
    "Última ejecución", "correcta", "sqlaudit-backup-20260501-023000.sqlbackup",
    "1,5 MB", "512 B", "actualizar", "Crear copia ahora",
    "Copias disponibles", "Carpeta: D:\\SqlAuditBackups", "archivo", "tamaño", "creada");
  assert.match(html, /type="time"/);
  assert.match(html, /value="02:30"/);
  has(html, "01/05/2026, 02:30:00", "30/04/2026, 02:30:00");
});

test("backup settings are read-only for viewers with an admin hint", async () => {
  const html = await renderView("BackupSettings.svelte", backupSeed(), {}, "viewer");
  has(html, "Copias de seguridad", "Requiere rol Administrador");
  lacks(html, "Crear copia ahora", "Guardar configuración de copias", "Habilitar copias de seguridad programadas");
});

test("backup settings hide a forbidden GET behind the admin hint", async () => {
  globalThis.fetch = async () => ({ ok: false, status: 403, json: async () => ({ error: "forbidden" }) });
  await renderView("BackupSettings.svelte", { loaded: false }, {});
  const view = globalThis.exposedByComponent["BackupSettings.svelte"];
  await view.loadSchedule();
  await view.loadBackups();
  assert.equal(view.forbidden(), true);
  assert.equal(view.loadError(), "");
  assert.equal(view.backupsError(), "");
  const blocked = await renderView("BackupSettings.svelte", { loaded: false, forbidden: true }, {});
  has(blocked, "Requiere rol Administrador");
  lacks(blocked, "error-banner");
});

test("backup settings validate, PUT the payload and surface server errors", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    return { ok: true, status: 200, json: async () => ({ ...backupScheduleFixture, retention_count: 5 }) };
  };
  await renderView("BackupSettings.svelte", backupSeed(), {});
  const view = globalThis.exposedByComponent["BackupSettings.svelte"];
  await view.save(click);
  assert.deepEqual(calls, [{
    method: "PUT", path: "/api/backup-schedule",
    body: {
      enabled: true, cadence: "weekly", weekday: 3, time_of_day: "02:30",
      destination: "D:\\SqlAuditBackups", retention_count: 7,
    },
  }]);
  assert.match(view.saveNotice(), /Configuración de copias guardada/);
  assert.equal(view.form().retention_count, 5);

  calls.length = 0;
  await renderView("BackupSettings.svelte", backupSeed({
    form: { enabled: true, cadence: "weekly", weekday: "", time_of_day: "25:00", destination: "relative", retention_count: 0 },
  }), {});
  const invalid = globalThis.exposedByComponent["BackupSettings.svelte"];
  await invalid.save(click);
  assert.equal(calls.length, 0);
  assert.deepEqual(invalid.errors(), {
    destination: "backup.err.destinationAbsolute",
    weekday: "backup.err.weekdayRequired",
    time_of_day: "backup.err.time",
    retention_count: "backup.err.retention",
  });

  globalThis.fetch = async () => ({ ok: false, status: 400, json: async () => ({ error: "destination does not exist" }) });
  await renderView("BackupSettings.svelte", backupSeed(), {});
  const failing = globalThis.exposedByComponent["BackupSettings.svelte"];
  await failing.save(click);
  assert.match(failing.saveError(), /destination does not exist/);
});

test("backing up now posts, reloads the list and surfaces conflicts", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET" } = {}) => {
    calls.push({ method, path });
    if (path === "/api/backups/run" && method === "POST") {
      return { ok: true, status: 200, json: async () => ({ name: "sqlaudit-backup-20260501-030000.sqlbackup", size_bytes: 2048, created_at: "2026-05-01T09:00:00Z" }) };
    }
    if (path === "/api/backups") return { ok: true, status: 200, json: async () => backupListFixture };
    if (path === "/api/backup-schedule") {
      return { ok: true, status: 200, json: async () => ({ ...backupScheduleFixture, last_run_at: "2026-05-01T09:00:00Z", last_file: "sqlaudit-backup-20260501-030000.sqlbackup" }) };
    }
    return { ok: true, status: 200, json: async () => ({}) };
  };
  await renderView("BackupSettings.svelte", backupSeed(), {});
  const view = globalThis.exposedByComponent["BackupSettings.svelte"];
  await view.runBackup();
  assert.deepEqual(calls[0], { method: "POST", path: "/api/backups/run" });
  assert.ok(calls.some((call) => call.method === "GET" && call.path === "/api/backups"));
  assert.ok(calls.some((call) => call.method === "GET" && call.path === "/api/backup-schedule"));
  assert.match(view.runNotice(), /Copia creada: sqlaudit-backup-20260501-030000\.sqlbackup/);

  globalThis.fetch = async () => ({ ok: false, status: 409, json: async () => ({ error: "backup already running" }) });
  await renderView("BackupSettings.svelte", backupSeed(), {});
  const conflict = globalThis.exposedByComponent["BackupSettings.svelte"];
  await conflict.runBackup();
  assert.match(conflict.runError(), /Ya hay una copia en curso/);
  assert.equal(conflict.runNotice(), "");
});

test("backup settings warn when the passphrase is missing and show the last error", async () => {
  const html = await renderView("BackupSettings.svelte", backupSeed({
    schedule: {
      ...backupScheduleFixture,
      passphrase_configured: false,
      last_status: "error",
      last_error: "open D:\\SqlAuditBackups: access denied",
      last_file: "",
    },
    backups: { directory: "D:\\SqlAuditBackups", backups: [] },
  }), {});
  has(html, "CONTROLD_BACKUP_PASSPHRASE", "Frase de contraseña no configurada",
    "open D:\\SqlAuditBackups: access denied", "Aún no hay copias.");
  assert.match(html, /backup-status-tag error/);
  lacks(html, "sqlaudit-backup-20260501-023000.sqlbackup");
});

test("settings view includes the backups section", async () => {
  const html = await renderView("SettingsView.svelte", { activeTab: "backup" }, {});
  has(html, "Copias de seguridad", 'aria-labelledby="settings-tab-backup"', "Copias automáticas de la base de datos");
});

test("backup strings exist in ES and EN with key parity", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  const keys = [
    "backup.title", "backup.intro", "backup.loadFailed", "backup.enabled", "backup.fCadence",
    "backup.cadence.daily", "backup.cadence.weekly", "backup.fWeekday", "backup.weekday.0", "backup.weekday.6",
    "backup.fTime", "backup.fDestination", "backup.fDestinationHelp", "backup.fRetention",
    "backup.fRetentionHelp", "backup.save", "backup.saving", "backup.saved", "backup.saveFailed",
    "backup.err.destinationRequired", "backup.err.destinationAbsolute", "backup.err.cadence",
    "backup.err.weekdayRequired", "backup.err.time", "backup.err.retention", "backup.passphraseTitle",
    "backup.passphraseOk", "backup.passphraseMissing", "backup.timezone", "backup.lastRun",
    "backup.neverRun", "backup.status.ok", "backup.status.error", "backup.status.never", "backup.lastError",
    "backup.lastFile", "backup.runNow", "backup.running", "backup.runDone", "backup.runFailed",
    "backup.runConflict", "backup.listTitle", "backup.refresh", "backup.listLoadFailed", "backup.empty",
    "backup.directory", "backup.caption", "backup.thName", "backup.thSize", "backup.thCreated",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["backup.title"], "Copias de seguridad");
  assert.equal(dictionaries.en["backup.title"], "Backups");
  assert.equal(dictionaries.es["backup.runNow"], "Crear copia ahora");
  assert.equal(dictionaries.en["backup.runNow"], "Back up now");
  assert.equal(dictionaries.es["backup.err.retention"], "La retención debe ser un número entero entre 1 y 50");
  assert.ok(dictionaries.en["backup.passphraseMissing"].includes("CONTROLD_BACKUP_PASSPHRASE"));
});

const securityTokensFixture = {
  tokens: [
    {
      id: "t1", name: "ci-key", scope: "read", created_at: "2026-05-01T10:00:00Z",
      expires_at: "2999-01-01T00:00:00Z", revoked_at: null, last_used_at: "2026-05-02T09:00:00Z",
    },
    {
      id: "t2", name: "ops", scope: "admin", created_at: "2026-04-01T10:00:00Z",
      expires_at: null, revoked_at: "2026-04-15T10:00:00Z", last_used_at: null,
    },
    {
      id: "t3", name: "old", scope: "read", created_at: "2026-01-01T10:00:00Z",
      expires_at: "2000-01-01T00:00:00Z", revoked_at: null, last_used_at: null,
    },
  ],
};
const securitySessionsFixture = {
  sessions: [
    {
      id: "s1", username: "ana", display_name: "Ana Pérez", role: "admin",
      created_at: "2026-05-01T10:00:00Z", expires_at: "2026-05-01T18:00:00Z",
      last_seen_at: "2026-05-01T11:00:00Z", current: true,
    },
    {
      id: "s2", username: "luis", display_name: "", role: "viewer",
      created_at: "2026-05-01T09:00:00Z", expires_at: null, last_seen_at: null, current: false,
    },
  ],
};
const securityAuditFixture = {
  entries: [
    { id: 5, at: "2026-05-01T12:00:00Z", actor: "admin", method: "POST", path: "/api/auth/tokens", status: 201 },
    { id: 4, at: "2026-05-01T11:00:00Z", actor: "ana", method: "DELETE", path: "/api/auth/sessions/s2", status: 200 },
  ],
  has_more: true,
};

test("token settings list tokens with scope, state and the one-time secret box", async () => {
  const html = await renderView("TokensSettings.svelte", {
    loaded: true, tokens: securityTokensFixture, secret: "sqlaudit_pat_abc123",
  }, {});
  has(html, "Tokens de API", "ci-key", "ops", "old", "Lectura", "Admin", "activo", "revocado", "caducado",
    "nunca", "Crear token", "actualizar", "nombre", "ámbito", "caducidad", "último uso", "estado",
    "acciones", "Rotar", "Revocar", "sqlaudit_pat_abc123", "no se mostrará de nuevo",
    "Copiar", "Descartar");
  const noSecret = await renderView("TokensSettings.svelte", {
    loaded: true, tokens: securityTokensFixture,
  }, {});
  lacks(noSecret, "no se mostrará de nuevo", "sqlaudit_pat_abc123");
  const confirming = await renderView("TokensSettings.svelte", {
    loaded: true, tokens: securityTokensFixture, confirmKey: "revoke:t1",
  }, {});
  has(confirming, "¿Revocar «ci-key»?", "cancelar");
});

test("token settings are read-only for viewers and hide a forbidden GET", async () => {
  const html = await renderView("TokensSettings.svelte", {
    loaded: true, tokens: securityTokensFixture,
  }, {}, "viewer");
  has(html, "Tokens de API", "Requiere rol Administrador");
  lacks(html, "Crear token", "Rotar", "Revocar", "ci-key");

  globalThis.fetch = async () => ({ ok: false, status: 403, json: async () => ({ error: "forbidden" }) });
  await renderView("TokensSettings.svelte", { loaded: false }, {});
  const view = globalThis.exposedByComponent["TokensSettings.svelte"];
  await view.loadTokens();
  assert.equal(view.forbidden(), true);
  assert.equal(view.loadError(), "");
  const blocked = await renderView("TokensSettings.svelte", { loaded: false, forbidden: true }, {});
  has(blocked, "Requiere rol Administrador");
  lacks(blocked, "error-banner");
});

test("token settings validate, create, show the secret once, rotate and revoke", async () => {
  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (path === "/api/auth/tokens" && method === "POST") {
      return {
        ok: true, status: 201,
        json: async () => ({ token: securityTokensFixture.tokens[0], secret: "sqlaudit_pat_new" }),
      };
    }
    if (path === "/api/auth/tokens" && method === "GET") {
      return { ok: true, status: 200, json: async () => securityTokensFixture };
    }
    if (path === "/api/auth/tokens/t1/rotate" && method === "POST") {
      return {
        ok: true, status: 200,
        json: async () => ({ token: securityTokensFixture.tokens[0], secret: "sqlaudit_pat_rot" }),
      };
    }
    if (path === "/api/auth/tokens/t1" && method === "DELETE") {
      return {
        ok: true, status: 200,
        json: async () => ({ token: { ...securityTokensFixture.tokens[0], revoked_at: "2026-05-03T10:00:00Z" } }),
      };
    }
    return { ok: true, status: 200, json: async () => [] };
  };

  await renderView("TokensSettings.svelte", {
    loaded: true, tokens: { tokens: [] }, name: " ", scope: "root",
    expiryMode: "days", expiresDays: "0",
  }, {});
  const invalid = globalThis.exposedByComponent["TokensSettings.svelte"];
  await invalid.createToken(click);
  assert.equal(calls.length, 0);
  assert.equal(invalid.errors().name, "security.err.nameRequired");
  assert.equal(invalid.errors().scope, "security.err.scope");
  assert.equal(invalid.errors().expires_days, "security.err.expiryDays");

  await renderView("TokensSettings.svelte", {
    loaded: true, tokens: { tokens: [] }, name: " CI ", scope: "admin",
    expiryMode: "days", expiresDays: "30",
  }, {});
  const view = globalThis.exposedByComponent["TokensSettings.svelte"];
  await view.createToken(click);
  assert.equal(calls[0].method, "POST");
  assert.equal(calls[0].path, "/api/auth/tokens");
  assert.equal(calls[0].body.name, "CI");
  assert.equal(calls[0].body.scope, "admin");
  assert.match(calls[0].body.expires_at, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/);
  const expiryMs = Date.parse(calls[0].body.expires_at);
  assert.ok(expiryMs > Date.now() + 29 * 86400000 && expiryMs < Date.now() + 31 * 86400000);
  assert.equal(view.secret(), "sqlaudit_pat_new");
  assert.match(view.notice(), /Token creado: CI/);
  assert.ok(calls.some((call) => call.method === "GET" && call.path === "/api/auth/tokens"));

  let copiedText = "";
  const navDesc = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", {
    value: { clipboard: { writeText: async (text) => { copiedText = text; } } },
    configurable: true,
  });
  try {
    await view.copySecret();
    assert.equal(copiedText, "sqlaudit_pat_new");
    assert.equal(view.copied(), "ok");
  } finally {
    if (navDesc) Object.defineProperty(globalThis, "navigator", navDesc);
  }
  view.dismissSecret();
  assert.equal(view.secret(), "");

  calls.length = 0;
  await view.rotateToken("t1");
  assert.equal(calls[0].method, "POST");
  assert.equal(calls[0].path, "/api/auth/tokens/t1/rotate");
  assert.equal(view.secret(), "sqlaudit_pat_rot");
  assert.match(view.notice(), /Token rotado: ci-key/);

  globalThis.fetch = async () => ({ ok: false, status: 409, json: async () => ({ error: "token is revoked" }) });
  await renderView("TokensSettings.svelte", { loaded: true, tokens: securityTokensFixture }, {});
  const conflict = globalThis.exposedByComponent["TokensSettings.svelte"];
  await conflict.rotateToken("t2");
  assert.match(conflict.actionError(), /revocado/);

  calls.length = 0;
  globalThis.fetch = async (path, { method = "GET" } = {}) => {
    calls.push({ method, path });
    if (method === "DELETE") {
      return {
        ok: true, status: 200,
        json: async () => ({ token: { ...securityTokensFixture.tokens[0], revoked_at: "2026-05-03T10:00:00Z" } }),
      };
    }
    if (path === "/api/auth/tokens") {
      return { ok: true, status: 200, json: async () => securityTokensFixture };
    }
    return { ok: true, status: 200, json: async () => ({}) };
  };
  await renderView("TokensSettings.svelte", { loaded: true, tokens: securityTokensFixture }, {});
  const revoker = globalThis.exposedByComponent["TokensSettings.svelte"];
  revoker.askConfirm("revoke:t1");
  assert.equal(revoker.confirmKey(), "revoke:t1");
  revoker.cancelConfirm();
  assert.equal(revoker.confirmKey(), "");
  await revoker.revokeToken("t1");
  assert.deepEqual(calls[0], { method: "DELETE", path: "/api/auth/tokens/t1" });
  assert.match(revoker.notice(), /Token revocado: ci-key/);
});

test("token settings show the empty list and a load error", async () => {
  const empty = await renderView("TokensSettings.svelte", {
    loaded: true, tokens: { tokens: [] },
  }, {});
  has(empty, "Aún no hay tokens de API.");
  lacks(empty, "Rotar", "Revocar");

  globalThis.fetch = async () => ({ ok: false, status: 500, json: async () => ({ error: "boom" }) });
  await renderView("TokensSettings.svelte", { loaded: false }, {});
  const view = globalThis.exposedByComponent["TokensSettings.svelte"];
  await view.loadTokens();
  assert.match(view.loadError(), /No se pudieron cargar los tokens: boom/);
});

test("session settings list active sessions, revoke and gate viewers", async () => {
  const html = await renderView("SessionsSettings.svelte", {
    loaded: true, sessions: securitySessionsFixture,
  }, {});
  has(html, "Sesiones activas", "Ana Pérez", "ana", "luis", "Administrador", "Lector",
    "sesión actual", "Revocar", "actualizar", "usuario", "rol", "creada", "caduca",
    "última actividad");
  assert.equal((html.match(/sesión actual/g) || []).length, 1);

  const viewerHtml = await renderView("SessionsSettings.svelte", {
    loaded: true, sessions: securitySessionsFixture,
  }, {}, "viewer");
  has(viewerHtml, "Sesiones activas", "Requiere rol Administrador");
  lacks(viewerHtml, "Revocar", "Ana Pérez");

  globalThis.fetch = async () => ({ ok: false, status: 403, json: async () => ({ error: "forbidden" }) });
  await renderView("SessionsSettings.svelte", { loaded: false }, {});
  const blocked = globalThis.exposedByComponent["SessionsSettings.svelte"];
  await blocked.loadSessions();
  assert.equal(blocked.forbidden(), true);
  assert.equal(blocked.loadError(), "");

  const calls = [];
  globalThis.fetch = async (path, { method = "GET" } = {}) => {
    calls.push({ method, path });
    if (method === "DELETE") return { ok: true, status: 200, json: async () => ({ revoked: true }) };
    return { ok: true, status: 200, json: async () => securitySessionsFixture };
  };
  await renderView("SessionsSettings.svelte", { loaded: true, sessions: securitySessionsFixture }, {});
  const view = globalThis.exposedByComponent["SessionsSettings.svelte"];
  await view.revokeSession("s2");
  assert.deepEqual(calls[0], { method: "DELETE", path: "/api/auth/sessions/s2" });
  assert.match(view.notice(), /Sesión revocada: luis/);

  globalThis.fetch = async (path, { method = "GET" } = {}) => {
    if (method === "DELETE") return { ok: false, status: 404, json: async () => ({ error: "session not found" }) };
    return { ok: true, status: 200, json: async () => securitySessionsFixture };
  };
  await renderView("SessionsSettings.svelte", { loaded: true, sessions: securitySessionsFixture }, {});
  const missing = globalThis.exposedByComponent["SessionsSettings.svelte"];
  await missing.revokeSession("gone");
  assert.match(missing.actionError(), /ya no existe/);
});

test("audit settings render entries and load more with before_id cursor", async () => {
  const page1 = securityAuditFixture;
  const page2 = {
    entries: [
      { id: 3, at: "2026-05-01T10:00:00Z", actor: "admin", method: "GET", path: "/api/auth/audit", status: 200 },
    ],
    has_more: false,
  };
  const html = await renderView("AuditLogSettings.svelte", {
    loaded: true, entries: page1.entries, hasMore: true,
  }, {});
  has(html, "Registro de auditoría de administración", "admin", "POST", "/api/auth/tokens",
    "201", "Cargar más", "actualizar", "hora", "actor", "método", "ruta", "estado");

  const calls = [];
  globalThis.fetch = async (path) => {
    calls.push(path);
    if (path === "/api/auth/audit?limit=100") return { ok: true, status: 200, json: async () => page1 };
    if (path === "/api/auth/audit?limit=100&before_id=4") return { ok: true, status: 200, json: async () => page2 };
    return { ok: false, status: 404, json: async () => ({ error: "not found" }) };
  };
  await renderView("AuditLogSettings.svelte", {
    loaded: true, entries: page1.entries, hasMore: true,
  }, {});
  const view = globalThis.exposedByComponent["AuditLogSettings.svelte"];
  await view.loadMore();
  assert.deepEqual(calls, ["/api/auth/audit?limit=100&before_id=4"]);
  assert.equal(view.entries().length, 3);
  assert.equal(view.hasMore(), false);

  calls.length = 0;
  await view.refresh();
  assert.deepEqual(calls, ["/api/auth/audit?limit=100"]);
  assert.equal(view.entries().length, 2);
  assert.equal(view.hasMore(), true);

  const viewerHtml = await renderView("AuditLogSettings.svelte", {
    loaded: true, entries: page1.entries, hasMore: true,
  }, {}, "viewer");
  has(viewerHtml, "Registro de auditoría de administración", "Requiere rol Administrador");
  lacks(viewerHtml, "Cargar más", "/api/auth/tokens");

  const empty = await renderView("AuditLogSettings.svelte", {
    loaded: true, entries: [], hasMore: false,
  }, {});
  has(empty, "Aún no hay acciones de administración registradas.");
  lacks(empty, "Cargar más");

  globalThis.fetch = async () => ({ ok: false, status: 500, json: async () => ({ error: "boom" }) });
  await renderView("AuditLogSettings.svelte", { loaded: false }, {});
  const failing = globalThis.exposedByComponent["AuditLogSettings.svelte"];
  await failing.loadAudit();
  assert.match(failing.loadError(), /No se pudo cargar el registro de auditoría: boom/);
});

test("settings view includes the security area", async () => {
  const html = await renderView("SettingsView.svelte", { activeTab: "tokens" }, {});
  has(html, "Acceso y seguridad", "Tokens de API", "Sesiones activas", "MFA", "Directorio (LDAP)", "Auditoría administrativa",
    'aria-labelledby="settings-tab-tokens"');
});

test("settings rail groups web sections and renders only the active pane", async () => {
  const html = await renderView("SettingsView.svelte", {}, {});
  has(html, "<nav", 'aria-label="Secciones de Ajustes"', "General", "Datos", "Copias de seguridad",
    "Acceso y seguridad", "Avisos y canales", "Servidor", "Almacenamiento", "Zona horaria", "Archivo",
    "Copia manual", "Copias programadas", "Directorio (LDAP)", "MFA", "Tokens de API", "Sesiones activas",
    "Auditoría administrativa", "Correo (SMTP)", "Canales de notificación", "Historial de envíos", "Salud de la auditoría",
    "Certificado TLS del portal", 'title="Servidor"');
  assert.match(html, /<button[^>]*aria-current="true"[^>]*>[\s\S]*?<svg class="icon"[\s\S]*?<\/svg>\s*(?:<\/span>\s*)?Servidor\s*<\/button>/);
  assert.equal((html.match(/aria-current="true"/g) || []).length, 1);
  const pane = paneOf(html);
  has(pane, 'id="settings-pane"', 'aria-labelledby="settings-tab-server"', "Plano de control", "Base de la API");
  lacks(pane, "Copias automáticas de la base de datos", "Los días anteriores a la ventana en caliente",
    "La copia se cifra con la contraseña", "Tokens de API con ámbito para automatización",
    "Destinos reutilizables para reglas de alarma", "Cada notificación enviada por alarmas",
    "Todas las pantallas, informes y notificaciones");
});

test("settings rail and mobile selector render an icon for every tab and the active tab", async () => {
  const html = await renderView("SettingsView.svelte", { activeTab: "mfa" }, {});
  const navStart = html.indexOf('<nav class="settings-nav"');
  const navEnd = html.indexOf("</nav>", navStart);
  assert.ok(navStart >= 0 && navEnd > navStart, "missing settings nav");
  const nav = html.slice(navStart, navEnd);
  const buttons = nav.match(/<button[^>]*class="settings-nav-item[^>]*>[\s\S]*?<\/button>/g) || [];
  assert.equal(buttons.length, 16);
  for (const button of buttons) {
    assert.match(button, /<svg class="icon"[^>]*aria-hidden="true"/);
    assert.match(button, /<(path|rect|circle|polyline|line)\b/);
  }
  const mfa = buttons.find((button) => button.includes('id="settings-tab-mfa"'));
  assert.ok(mfa, "missing mfa rail button");
  assert.match(mfa, /<path d="M20 13c[^>]*\/>/);

  const mobileStart = html.indexOf('class="settings-mobile-nav"');
  assert.ok(mobileStart >= 0, "missing mobile nav");
  const mobile = html.slice(mobileStart, navStart);
  has(mobile, "settings-mobile-icon", 'aria-hidden="true"');
  assert.match(mobile, /<svg class="icon"[^>]*>[\s\S]*?<path d="M20 13c/);

  const serverHtml = await renderView("SettingsView.svelte", {}, {});
  const serverMobile = serverHtml.slice(serverHtml.indexOf('class="settings-mobile-nav"'), serverHtml.indexOf('<nav class="settings-nav"'));
  const serverIcon = serverMobile.match(/<svg class="icon"[\s\S]*?<\/svg>/)?.[0] || "";
  const mfaIcon = mobile.match(/<svg class="icon"[\s\S]*?<\/svg>/)?.[0] || "";
  assert.ok(serverIcon.length > 0, "missing active server mobile icon");
  assert.ok(mfaIcon.length > 0, "missing active mfa mobile icon");
  assert.notEqual(serverIcon, mfaIcon);
});

test("each settings tab renders its existing section component in the active pane", async () => {
  const renderTab = async (tab, expected, extra = {}) => {
    const html = await renderView("SettingsView.svelte", { activeTab: tab, ...extra }, {});
    const pane = paneOf(html);
    has(pane, 'aria-labelledby="settings-tab-' + tab + '"');
    expected.forEach((part) => assert.ok(pane.includes(part), tab + " missing: " + part));
    return pane;
  };
  await renderTab("server", ["Plano de control", "Base de la API"]);
  await renderTab("portal-tls", ["Certificado TLS del portal", "Certificado que sirve la consola"]);
  await renderTab("storage", ["Tamaño de la base de datos", "Días en caliente (retención)"], {
    loading: false, storage: { db_bytes: 1024, wal_bytes: 2048, events: 5 },
  });
  const previousZone = { ...platformZone };
  try {
    platformZone.zone = "America/Tegucigalpa";
    platformZone.status = "ready";
    await renderTab("zone", ["Zona horaria", "Todas las pantallas, informes y notificaciones muestran las horas en esta zona."]);
  } finally {
    Object.assign(platformZone, previousZone);
  }
  await renderTab("archive", ["Archivo", "Los días anteriores a la ventana en caliente"]);
  await renderTab("manual-backup", ["Copia de seguridad", "La copia se cifra con la contraseña"]);
  await renderTab("backup", ["Copias de seguridad", "Copias automáticas de la base de datos"]);
  await renderTab("ldap", ["Directorio (LDAP)", "ldap-panel"]);
  await renderTab("mfa", ["Autenticación en dos pasos (MFA)", "Verificación TOTP opcional"]);
  await renderTab("tokens", ["Tokens de API", "Tokens de API con ámbito para automatización."]);
  await renderTab("sessions", ["Sesiones activas", "Sesiones de directorio (LDAP) abiertas en la consola."]);
  await renderTab("audit", ["Registro de auditoría de administración", "Acciones de administración en el plano de control"]);
  await renderTab("smtp", ["Correo (SMTP)"]);
  await renderTab("channels", ["Canales de notificación", "Destinos reutilizables para reglas de alarma", "Nuevo canal"]);
  await renderTab("deliveries", ["Historial de envíos", "Cada notificación enviada por alarmas"]);
  await renderTab("health", ["Salud de la auditoría", "Canales que se avisan cuando la salud de la auditoría"]);
});

test("settings tab switching and hash sync update the active tab and URL", async () => {
  const calls = [];
  const previousWindow = globalThis.window;
  globalThis.window = {
    location: { pathname: "/", search: "?view=settings", hash: "#settings/server" },
    history: { replaceState: (...args) => calls.push(args) },
    addEventListener() {},
    removeEventListener() {},
  };
  try {
    await renderView("SettingsView.svelte", {}, {});
    const view = globalThis.exposedByComponent["SettingsView.svelte"];
    assert.equal(view.activeTab(), "server");
    view.selectTab("tokens");
    assert.equal(view.activeTab(), "tokens");
    assert.equal(calls.length, 1);
    assert.equal(calls[0][2], "/?view=settings#settings/tokens");

    globalThis.window.location.hash = "#settings/audit";
    view.syncFromHash();
    assert.equal(view.activeTab(), "audit");
    assert.equal(calls.length, 1);

    globalThis.window.location.hash = "#settings/unknown";
    view.syncFromHash();
    assert.equal(view.activeTab(), "server");
    assert.equal(calls.at(-1)[2], "/?view=settings#settings/server");

    view.selectTab("not-a-tab");
    assert.equal(view.activeTab(), "server");
  } finally {
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  }
});

test("settings shortcuts help opens, lists real web shortcuts and closes with Escape or outside click", async () => {
  const closed = await renderView("SettingsView.svelte", {}, {});
  has(closed, "Atajos", 'aria-haspopup="dialog"', 'aria-expanded="false"', 'aria-controls="settings-shortcuts-dialog"');
  lacks(closed, 'id="settings-shortcuts-dialog"', "Atajos de teclado");
  const open = await renderView("SettingsView.svelte", { shortcutsOpen: true }, {});
  has(open, 'aria-expanded="true"', 'id="settings-shortcuts-dialog"', 'role="dialog"',
    'aria-labelledby="settings-shortcuts-title"', "Atajos de teclado", "Cerrar atajos", "Ctrl", "K",
    "Abrir la paleta de comandos", "Mostrar u ocultar la barra lateral",
    "Moverse entre las secciones de Ajustes", "Primera o última sección de Ajustes");
  const view = globalThis.exposedByComponent["SettingsView.svelte"];
  assert.equal(view.shortcutsOpen(), true);
  view.shortcutsKeydown({ key: "Escape", preventDefault() {}, stopPropagation() {} });
  assert.equal(view.shortcutsOpen(), false);
  view.toggleShortcuts();
  assert.equal(view.shortcutsOpen(), true);
  view.onWindowClick({ target: {} });
  assert.equal(view.shortcutsOpen(), false);
});

test("settings navigation has a mobile select and a 900px breakpoint", async () => {
  const html = await renderView("SettingsView.svelte", {}, {});
  has(html, 'class="settings-mobile-nav"', 'id="settings-mobile-select"',
    '<optgroup label="Copias de seguridad"', '<optgroup label="Acceso y seguridad"');
  const css = readFileSync(new URL("../src/app.css", import.meta.url), "utf8");
  assert.match(css, /@media \(max-width: 900px\)[\s\S]*?\.settings-mobile-nav\s*\{[\s\S]*?display:\s*block/);
  assert.match(css, /\.settings-mobile-select\s*\{[\s\S]*?min-height:\s*44px/);
  assert.match(css, /@media \(prefers-reduced-motion: reduce\)/);
});

test("settings navigation labels and subtitle are translated to English", async () => {
  const html = await renderView("SettingsView.svelte", {}, {}, "admin", "en");
  has(html, 'aria-label="Settings sections"', "Access &amp; security", "Alerts &amp; channels", "Manual backup", "Scheduled backups");
  lacks(html, "Acceso y seguridad");
});

const tlsCertificateFixture = {
  subject: "CN=portal.example.local",
  issuer: "CN=Internal CA",
  dns_names: ["portal.example.local", "portal"],
  not_before: "2026-01-01T00:00:00Z",
  not_after: "2030-01-01T00:00:00Z",
  fingerprint_sha256: "AA:BB:CC:DD",
  days_remaining: 45,
};
const tlsManagedFixture = { managed: true, host_matches: true, certificate: tlsCertificateFixture };

test("portal TLS settings render certificate metadata, expiry warning and host mismatch", async () => {
  const html = await renderView("PortalTlsSettings.svelte", { loaded: true, tls: tlsManagedFixture }, {});
  has(html, "Certificado TLS del portal", "Certificado actual", "portal.example.local", "CN=Internal CA",
    "Nombres alternativos (SAN)", 'datetime="2030-01-01T00:00:00Z"', "AA:BB:CC:DD",
    "Quedan 45 días", "tls-days days-ok", "actualizar", 'type="file"',
    'accept=".pem,.crt,.cer,.key"', "Cadena de certificados (PEM)", "Clave privada (PEM)");
  lacks(html, "El certificado no coincide", "menos de 30 días");

  const soon = await renderView("PortalTlsSettings.svelte", {
    loaded: true,
    tls: {
      ...tlsManagedFixture,
      host_matches: false,
      certificate: { ...tlsCertificateFixture, days_remaining: 12 },
    },
  }, {});
  has(soon, "Quedan 12 días", "tls-days days-warn", "El certificado caduca en menos de 30 días",
    "El certificado no coincide con el host solicitado");

  const expired = await renderView("PortalTlsSettings.svelte", {
    loaded: true,
    tls: { ...tlsManagedFixture, certificate: { ...tlsCertificateFixture, days_remaining: -1 } },
  }, {});
  has(expired, "Caducado", "tls-days days-expired");
});

test("portal TLS settings show the not-managed note and no upload form", async () => {
  const html = await renderView("PortalTlsSettings.svelte", {
    loaded: true,
    tls: { managed: false, reason: "controld does not terminate TLS" },
  }, {});
  has(html, "Certificado TLS del portal", "TLS no lo sirve controld (IIS o HTTP local)",
    "Detalle del servidor: controld does not terminate TLS");
  lacks(html, 'type="file"', "Cadena de certificados", "Clave privada", "Actualizar certificado");
});

test("portal TLS form reads files, sends cert and key as JSON and clears them after success", async () => {
  const calls = [];
  const certPem = "-----BEGIN CERTIFICATE-----\nCERT\n-----END CERTIFICATE-----\n";
  const keyPem = "-----BEGIN PRIVATE KEY-----\nKEY\n-----END PRIVATE KEY-----\n";
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (path === "/api/settings/tls" && method === "PUT") {
      return { ok: true, status: 200, json: async () => ({ ok: true, host_matches: true, certificate: tlsCertificateFixture }) };
    }
    if (path === "/api/settings/tls" && method === "GET") {
      return {
        ok: true,
        status: 200,
        json: async () => ({
          managed: true,
          host_matches: true,
          certificate: { ...tlsCertificateFixture, days_remaining: 1 },
        }),
      };
    }
    return { ok: false, status: 404, json: async () => ({ error: "not found" }) };
  };
  await renderView("PortalTlsSettings.svelte", { loaded: true, tls: tlsManagedFixture }, {});
  const view = globalThis.exposedByComponent["PortalTlsSettings.svelte"];
  await view.onCertFile({ currentTarget: { files: [{ text: async () => certPem }] } });
  await view.onKeyFile({ currentTarget: { files: [{ text: async () => keyPem }] } });
  assert.equal(view.certPem(), certPem);
  assert.equal(view.keyPem(), keyPem);
  calls.length = 0;
  await view.submit({ preventDefault() {} });
  assert.deepEqual(calls[0], {
    method: "PUT",
    path: "/api/settings/tls",
    body: { cert_pem: certPem, key_pem: keyPem },
  });
  assert.ok(calls.some((call) => call.method === "GET" && call.path === "/api/settings/tls"));
  assert.equal(view.certPem(), "");
  assert.equal(view.keyPem(), "");
  assert.match(view.notice(), /Certificado TLS del portal actualizado/);
  assert.equal(view.actionError(), "");
  assert.equal(view.tls().certificate.days_remaining, 1);
});

test("portal TLS form validates empty fields and maps backend errors with a generic fallback", async () => {
  await renderView("PortalTlsSettings.svelte", { loaded: true, tls: tlsManagedFixture }, {});
  const view = globalThis.exposedByComponent["PortalTlsSettings.svelte"];
  await view.submit({ preventDefault() {} });
  assert.equal(view.errors().cert, "tls.err.certRequired");
  assert.equal(view.errors().key, "tls.err.keyRequired");

  const calls = [];
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    return { ok: false, status: 400, json: async () => ({ error: "certificate and key do not match" }) };
  };
  await view.onCertFile({ currentTarget: { files: [{ text: async () => "CERT" }] } });
  await view.onKeyFile({ currentTarget: { files: [{ text: async () => "KEY" }] } });
  await view.submit({ preventDefault() {} });
  assert.equal(calls.length, 1);
  assert.match(view.actionError(), /El certificado y la clave privada no coinciden/);
  assert.equal(view.keyPem(), "KEY");

  globalThis.fetch = async () => ({ ok: false, status: 500, json: async () => ({ error: "unexpected failure" }) });
  await view.submit({ preventDefault() {} });
  assert.match(view.actionError(), /unexpected failure/);
});

test("security strings exist in ES and EN with key parity", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  const keys = [
    "security.title", "security.intro", "security.refresh", "security.scope.read", "security.scope.admin",
    "security.tokens.title", "security.tokens.intro", "security.tokens.loadFailed",
    "security.tokens.listTitle", "security.tokens.empty", "security.tokens.caption",
    "security.tokens.thName", "security.tokens.thScope", "security.tokens.thCreated",
    "security.tokens.thExpires", "security.tokens.thLastUsed", "security.tokens.thState",
    "security.tokens.thActions", "security.tokens.neverUsed", "security.tokens.state.active",
    "security.tokens.state.revoked", "security.tokens.state.expired", "security.tokens.createTitle",
    "security.tokens.fName", "security.tokens.fNameHelp", "security.tokens.namePlaceholder",
    "security.tokens.fScope", "security.tokens.fExpiry", "security.tokens.expiry.never",
    "security.tokens.expiry.days", "security.tokens.expiry.date", "security.tokens.fExpiryDays",
    "security.tokens.fExpiryDate", "security.tokens.create", "security.tokens.creating",
    "security.tokens.created", "security.tokens.createFailed", "security.tokens.rotate",
    "security.tokens.confirmRotate", "security.tokens.rotated", "security.tokens.rotateFailed",
    "security.tokens.rotateConflict", "security.tokens.revoke", "security.tokens.confirmRevoke",
    "security.tokens.revokedNotice", "security.tokens.revokeFailed", "security.secret.title",
    "security.secret.warning", "security.secret.copy", "security.secret.dismiss",
    "security.err.nameRequired", "security.err.nameTooLong", "security.err.scope",
    "security.err.expiryDays", "security.err.expiryInvalid", "security.err.expiryPast",
    "security.sessions.title", "security.sessions.intro", "security.sessions.loadFailed",
    "security.sessions.empty", "security.sessions.caption", "security.sessions.thUser",
    "security.sessions.thRole", "security.sessions.thCreated", "security.sessions.thExpires",
    "security.sessions.thLastSeen", "security.sessions.never", "security.sessions.thActions", "security.sessions.current",
    "security.sessions.revoke", "security.sessions.confirmRevoke", "security.sessions.confirmCurrent",
    "security.sessions.revoked", "security.sessions.revokeFailed", "security.sessions.notFound",
    "security.audit.title", "security.audit.intro", "security.audit.loadFailed",
    "security.audit.empty", "security.audit.caption", "security.audit.thTime",
    "security.audit.thActor", "security.audit.thMethod", "security.audit.thPath",
    "security.audit.thStatus", "security.audit.loadMore", "security.audit.loadingMore",
    "security.audit.end",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["security.title"], "Seguridad");
  assert.equal(dictionaries.en["security.title"], "Security");
  assert.equal(dictionaries.es["security.scope.read"], "Lectura");
  assert.equal(dictionaries.en["security.scope.read"], "Read");
  assert.equal(dictionaries.es["security.tokens.state.revoked"], "revocado");
  assert.equal(dictionaries.en["security.tokens.state.revoked"], "revoked");
  assert.equal(dictionaries.es["security.sessions.current"], "sesión actual");
  assert.equal(dictionaries.en["security.sessions.current"], "current session");
});

const mfaEnrollmentFixture = {
  secret: "JBSWY3DPEHPK3PXP",
  otpauth_uri: "otpauth://totp/SQLAudit:ana?secret=JBSWY3DPEHPK3PXP&issuer=SQLAudit",
  recovery_codes: ["c1d2e3f4a5", "b6c7d8e9f0", "11a2b3c4d5", "e6f7a8b9c0", "0a1b2c3d4e",
    "f5e6d7c8b9", "a0b1c2d3e4", "5f6e7d8c9b", "c0d1e2f3a4", "9b8a7c6d5e"],
};

test("login MFA step requests a code, resubmits the login with it and resets on cancel", async () => {
  const calls = [];
  let reply = { status: 401, body: { error: "mfa_required" } };
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    const current = reply;
    return { ok: current.status >= 200 && current.status < 300, status: current.status, json: async () => current.body };
  };

  const mfaHtml = await renderView("Login.svelte", {
    mfaStep: true, username: "ana", password: "secret", code: "", rejected: "",
  }, {});
  has(mfaHtml, "Código de verificación", "Verificar", 'id="login-code"', "Volver",
    "código de 6 dígitos");
  lacks(mfaHtml, "Contraseña", 'id="login-user"', 'id="login-pass"', "entrar ⏎", "Usar token de administrador");

  const tokenHtml = await renderView("Login.svelte", { mode: "token" }, {});
  has(tokenHtml, "Token de administrador", "desbloquear ⏎");
  lacks(tokenHtml, "Código de verificación", "Verificar");

  await renderView("Login.svelte", { mode: "directory", username: "ana", password: "secret" }, {});
  const view = globalThis.exposedByComponent["Login.svelte"];
  await view.submitDirectory();
  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0], {
    method: "POST", path: "/api/auth/login", body: { username: "ana", password: "secret" },
  });
  assert.equal(view.mfaStep(), true);
  assert.equal(view.code(), "");
  assert.equal(view.password(), "secret");
  assert.equal(view.rejected(), "");

  view.setCode(" 654321 ");
  reply = { status: 401, body: { error: "mfa_invalid" } };
  await view.submitDirectory();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1].body, { username: "ana", password: "secret", code: "654321" });
  assert.equal(view.mfaStep(), true);
  assert.equal(view.code(), "");
  assert.equal(view.rejected(), "Código de verificación incorrecto");

  view.setCode("123456");
  reply = { status: 200, body: { token: "tok-mfa" } };
  await view.submitDirectory();
  assert.equal(calls.length, 3);
  assert.deepEqual(calls[2].body, { username: "ana", password: "secret", code: "123456" });
  assert.equal(view.mfaStep(), false);
  assert.equal(view.password(), "");
  assert.equal(auth.token, "tok-mfa");
  auth.token = "";

  await renderView("Login.svelte", { mode: "directory", mfaStep: true, username: "ana", password: "secret", code: "123456" }, {});
  const cancelled = globalThis.exposedByComponent["Login.svelte"];
  await cancelled.cancelMfa();
  assert.equal(cancelled.mfaStep(), false);
  assert.equal(cancelled.code(), "");
  assert.equal(cancelled.password(), "secret");
});

test("MFA settings hide the controls for non-LDAP sessions and render each status", async () => {
  auth.method = "admin_token";
  try {
    const adminHtml = await renderView("MfaSettings.svelte", { loaded: false }, {});
    has(adminHtml, "Autenticación en dos pasos (MFA)", "Solo disponible para sesiones de directorio (LDAP).");
    lacks(adminHtml, "Activar", "Confirmar", "Desactivar", "Código de verificación");
  } finally {
    auth.method = "ldap";
  }
  try {
    const none = await renderView("MfaSettings.svelte", {
      loaded: true, mfa: { enrolled: false, pending: false },
    }, {});
    has(none, "No activada", "Activar", "Confirmar", "Código de verificación", "Contraseña de la cuenta",
      'type="password"');
    lacks(none, "Desactivar", "Pendiente");

    const pending = await renderView("MfaSettings.svelte", {
      loaded: true, mfa: { enrolled: false, pending: true },
    }, {});
    has(pending, "Pendiente", "Contraseña de la cuenta", 'type="password"');

    const active = await renderView("MfaSettings.svelte", {
      loaded: true, mfa: { enrolled: true, pending: false },
    }, {});
    has(active, "Activa", "Desactivar", "Código de verificación", "Contraseña de la cuenta",
      'type="password"');
    lacks(active, "No activada", "Pendiente", "Activar", "Confirmar");
  } finally {
    auth.method = "";
  }
});

test("MFA settings show the secret, otpauth URI and recovery codes once with copy buttons", async () => {
  auth.method = "ldap";
  try {
    const html = await renderView("MfaSettings.svelte", {
      loaded: true, mfa: { enrolled: false, pending: true }, enrollment: mfaEnrollmentFixture,
    }, {});
    has(html, "no se mostrarán de nuevo", mfaEnrollmentFixture.secret,
      "otpauth://totp/SQLAudit:ana?secret=JBSWY3DPEHPK3PXP&amp;issuer=SQLAudit",
      ...mfaEnrollmentFixture.recovery_codes, "Copiar secreto", "Copiar URI", "Copiar códigos", "Descartar");

    const view = globalThis.exposedByComponent["MfaSettings.svelte"];
    const copied = [];
    const navDesc = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    Object.defineProperty(globalThis, "navigator", {
      value: { clipboard: { writeText: async (value) => { copied.push(value); } } },
      configurable: true,
    });
    try {
      await view.copySecret();
      assert.equal(copied[0], mfaEnrollmentFixture.secret);
      assert.equal(view.copied(), "secret");
      await view.copyUri();
      assert.equal(copied[1], mfaEnrollmentFixture.otpauth_uri);
      assert.equal(view.copied(), "uri");
      await view.copyCodes();
      assert.equal(copied[2], mfaEnrollmentFixture.recovery_codes.join("\n"));
      assert.equal(view.copied(), "codes");
    } finally {
      if (navDesc) Object.defineProperty(globalThis, "navigator", navDesc);
    }
    view.dismissEnrollment();
    assert.equal(view.enrollment(), null);
    assert.equal(view.copied(), "");
    const afterDismiss = await renderView("MfaSettings.svelte", {
      loaded: true, mfa: { enrolled: false, pending: true }, enrollment: null,
    }, {});
    lacks(afterDismiss, mfaEnrollmentFixture.secret, mfaEnrollmentFixture.otpauth_uri, "no se mostrarán de nuevo");
  } finally {
    auth.method = "";
  }
});

const MFA_SESSION_CHANGED_ES = "La sesión se cerró porque cambió la MFA. Vuelve a iniciar sesión.";

test("MFA settings confirm posts the password and signs out after changing MFA", async () => {
  auth.method = "ldap";
  auth.token = "tok-session";
  auth.notice = "";
  const calls = [];
  const reply = (status, body, headers = {}) => ({
    ok: status >= 200 && status < 300,
    status,
    headers: { get: (name) => headers[name] ?? null },
    json: async () => body,
  });
  let state = { enrolled: false, pending: false };
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (path === "/api/auth/mfa" && method === "GET") {
      return reply(200, state);
    }
    if (path === "/api/auth/mfa/enroll" && method === "POST") {
      state = { enrolled: false, pending: true };
      return reply(200, mfaEnrollmentFixture);
    }
    if (path === "/api/auth/mfa/confirm" && method === "POST") {
      state = { enrolled: true, pending: false };
      return reply(200, { enrolled: true });
    }
    return reply(200, {});
  };
  try {
    await renderView("MfaSettings.svelte", { loaded: false, mfa: { enrolled: false, pending: false } }, {});
    const view = globalThis.exposedByComponent["MfaSettings.svelte"];
    await view.loadMfa();
    assert.deepEqual(calls.at(-1), { method: "GET", path: "/api/auth/mfa", body: undefined });
    assert.deepEqual(view.mfa(), { enrolled: false, pending: false });

    await view.enrollMfa();
    assert.ok(calls.some((call) => call.method === "POST" && call.path === "/api/auth/mfa/enroll"));
    assert.equal(view.enrollment().secret, mfaEnrollmentFixture.secret);
    assert.equal(view.enrollment().recovery_codes.length, 10);
    assert.deepEqual(view.mfa(), { enrolled: false, pending: true });

    await view.confirmMfa(click);
    assert.equal(view.errors().confirm, "security.err.mfaCodeRequired");
    assert.ok(!calls.some((call) => call.path === "/api/auth/mfa/confirm"));

    view.setConfirmCode(" 123456 ");
    await view.confirmMfa(click);
    assert.equal(view.errors().confirmPassword, "security.err.mfaPasswordRequired");
    assert.ok(!calls.some((call) => call.path === "/api/auth/mfa/confirm"));

    view.setConfirmPassword(" pw-confirm ");
    await view.confirmMfa(click);
    const confirmCall = calls.find((call) => call.path === "/api/auth/mfa/confirm");
    assert.deepEqual(confirmCall, {
      method: "POST",
      path: "/api/auth/mfa/confirm",
      body: { code: "123456", password: " pw-confirm " },
    });
    assert.equal(view.confirmPassword(), "", "password is cleared after sending");
    assert.equal(view.enrollment(), null);
    assert.equal(auth.token, "", "session is cleared after MFA confirm");
    assert.equal(auth.method, "");
    assert.equal(auth.notice, MFA_SESSION_CHANGED_ES);
    assert.equal(calls.at(-1).path, "/api/auth/mfa/confirm", "no refresh with a dead session");
    const loginHtml = await renderView("Login.svelte", {}, {});
    assert.ok(loginHtml.includes(MFA_SESSION_CHANGED_ES), "sign-in screen shows the MFA notice");
  } finally {
    auth.method = "";
    auth.token = "";
    auth.notice = "";
  }
});

test("MFA settings disable re-auth keeps the session on failure and signs out on success", async () => {
  auth.method = "ldap";
  auth.token = "tok-session";
  auth.notice = "";
  const calls = [];
  const reply = (status, body, headers = {}) => ({
    ok: status >= 200 && status < 300,
    status,
    headers: { get: (name) => headers[name] ?? null },
    json: async () => body,
  });
  let disableReply = null;
  globalThis.fetch = async (path, { method = "GET", body } = {}) => {
    calls.push({ method, path, body: body && JSON.parse(body) });
    if (path === "/api/auth/mfa" && method === "GET") {
      return reply(200, { enrolled: true, pending: false });
    }
    if (path === "/api/auth/mfa/disable" && method === "POST") {
      if (disableReply) return disableReply;
      return reply(200, { enrolled: false });
    }
    return reply(200, {});
  };
  try {
    await renderView("MfaSettings.svelte", {
      loaded: true, mfa: { enrolled: true, pending: false },
    }, {});
    const view = globalThis.exposedByComponent["MfaSettings.svelte"];

    disableReply = reply(400, { error: "invalid code" });
    view.setDisableCode("000000");
    view.setDisablePassword("pw-disable");
    await view.disableMfa(click);
    assert.equal(view.actionError(), "Código de verificación incorrecto");
    assert.equal(auth.token, "tok-session", "an invalid code keeps the session");
    assert.deepEqual(view.mfa(), { enrolled: true, pending: false });

    disableReply = reply(401, { error: "invalid username or password" });
    view.setDisableCode("000000");
    view.setDisablePassword(" bad ");
    await view.disableMfa(click);
    assert.equal(view.actionError(), "Contraseña de la cuenta incorrecta");
    assert.equal(view.disablePassword(), "", "password is cleared after a rejected attempt");
    assert.equal(auth.token, "tok-session", "a wrong password must not sign the session out");
    assert.equal(auth.method, "ldap", "a wrong password must not sign the session out");
    assert.deepEqual(view.mfa(), { enrolled: true, pending: false });

    disableReply = reply(429, { error: "too many failed attempts; try again later" }, { "Retry-After": "90" });
    view.setDisableCode("000000");
    view.setDisablePassword("pw-disable");
    await view.disableMfa(click);
    assert.equal(
      view.actionError(),
      "Demasiados intentos fallidos. Inténtalo de nuevo en 1 min 30 s",
    );
    assert.equal(auth.token, "tok-session", "a lockout keeps the session");
    assert.deepEqual(view.mfa(), { enrolled: true, pending: false });

    disableReply = null;
    view.setDisableCode(" 654321 ");
    view.setDisablePassword(" pw-disable ");
    await view.disableMfa(click);
    const disableCall = calls.filter((call) => call.path === "/api/auth/mfa/disable").at(-1);
    assert.deepEqual(disableCall, {
      method: "POST",
      path: "/api/auth/mfa/disable",
      body: { code: "654321", password: " pw-disable " },
    });
    assert.equal(view.disablePassword(), "", "password is cleared after success");
    assert.equal(auth.token, "", "session is cleared after MFA disable");
    assert.equal(auth.method, "");
    assert.equal(auth.notice, MFA_SESSION_CHANGED_ES);
    assert.equal(calls.at(-1).path, "/api/auth/mfa/disable", "no refresh with a dead session");

    auth.method = "ldap";
    auth.token = "tok-session";
    auth.notice = "";
    globalThis.fetch = async (path, { method = "GET" } = {}) => {
      calls.push({ method, path });
      if (path === "/api/auth/mfa/enroll" && method === "POST") {
        return { ok: false, status: 409, json: async () => ({ error: "mfa is already enrolled" }) };
      }
      if (path === "/api/auth/mfa" && method === "GET") {
        return { ok: false, status: 403, json: async () => ({ error: "mfa requires a directory session" }) };
      }
      return { ok: true, status: 200, json: async () => ({}) };
    };
    await renderView("MfaSettings.svelte", { loaded: false, mfa: { enrolled: false, pending: false } }, {});
    const blocked = globalThis.exposedByComponent["MfaSettings.svelte"];
    await blocked.loadMfa();
    assert.equal(blocked.unavailable(), true);
    assert.equal(blocked.loadError(), "");

    await renderView("MfaSettings.svelte", { loaded: true, mfa: { enrolled: false, pending: false } }, {});
    const conflict = globalThis.exposedByComponent["MfaSettings.svelte"];
    await conflict.enrollMfa();
    assert.equal(conflict.actionError(), "MFA ya está activada");
  } finally {
    auth.method = "";
    auth.token = "";
    auth.notice = "";
  }
});

test("login MFA strings exist in ES and EN", () => {
  const keys = ["login.mfaCodeLabel", "login.mfaVerify", "login.mfaInvalid", "login.mfaBack", "login.mfaHint"];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["login.mfaCodeLabel"], "Código de verificación");
  assert.equal(dictionaries.en["login.mfaCodeLabel"], "Verification code");
});

test("live status indicator renders connected, reconnecting and offline labels", async () => {
  const connected = await renderView("LiveStatus.svelte", {}, { status: "connected" });
  has(connected, 'class="live-status connected"', 'role="status"', 'aria-live="polite"', 'data-live-state="connected"', "En vivo");
  const reconnecting = await renderView("LiveStatus.svelte", {}, { status: "reconnecting" });
  has(reconnecting, 'class="live-status reconnecting"', 'data-live-state="reconnecting"', "Reconectando…");
  const offline = await renderView("LiveStatus.svelte", {}, { status: "offline" }, "admin", "en");
  has(offline, 'class="live-status offline"', 'data-live-state="offline"', "Offline");
});

test("toast center renders aria-live roles, dismiss buttons, counts and destination views", async () => {
  const toasts = [
    {
      id: "t1",
      kind: "alert",
      titleKey: "toast.incidentOpened",
      messageKey: "toast.incidentOpenedMsg",
      vars: { rule: "Fuerza bruta", status: "open" },
      view: "alarms",
      count: 2,
    },
    {
      id: "t2",
      kind: "ok",
      titleKey: "toast.backupFinished",
      messageKey: "toast.backupFinishedMsg",
      vars: { file: "controls.db" },
      view: "settings",
      count: 1,
    },
  ];
  const html = await renderView("ToastCenter.svelte", {}, {
    toasts,
    onDismiss: () => {},
    onActivate: () => {},
  });
  has(
    html,
    'class="toast-center"',
    'aria-live="polite"',
    'aria-label="Notificaciones"',
    'role="alert"',
    'role="status"',
    "Incidente abierto",
    "Fuerza bruta · open",
    "×2",
    'aria-label="Descartar Incidente abierto"',
    'data-view="alarms"',
    "Copia de seguridad completada",
    "controls.db",
    'aria-label="Descartar Copia de seguridad completada"',
    'data-view="settings"'
  );
});

test("realtime status and toast strings exist in ES and EN with key parity", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  const keys = [
    "realtime.live",
    "realtime.reconnecting",
    "realtime.offline",
    "realtime.title.connected",
    "realtime.title.reconnecting",
    "realtime.title.offline",
    "topbar.autoLabelLive",
    "topbar.autoTitleLive",
    "palette.autoOnLive",
    "hint.logsLive",
    "toast.regionAria",
    "toast.count",
    "toast.incidentOpened",
    "toast.incidentOpenedMsg",
    "toast.incidentClosed",
    "toast.incidentClosedMsg",
    "toast.backupFailed",
    "toast.backupFailedMsg",
    "toast.backupFinished",
    "toast.backupFinishedMsg",
    "toast.agentOffline",
    "toast.agentOfflineMsg",
    "toast.integrityFailed",
    "toast.integrityFailedMsg",
    "toast.archiveUpdated",
    "toast.archiveUpdatedMsg",
    "toast.reportGenerated",
    "toast.reportGeneratedMsg",
    "toast.resync",
    "toast.resyncMsg",
    "toast.dismiss",
  ];
  for (const locale of ["es", "en"]) {
    for (const key of keys) {
      assert.equal(typeof dictionaries[locale][key], "string", locale + " missing " + key);
      assert.ok(dictionaries[locale][key].length > 0, locale + " empty " + key);
    }
  }
  assert.equal(dictionaries.es["realtime.live"], "En vivo");
  assert.equal(dictionaries.en["realtime.live"], "Live");
  assert.equal(dictionaries.es["toast.incidentOpened"], "Incidente abierto");
  assert.equal(dictionaries.en["toast.incidentOpened"], "Incident opened");
});
