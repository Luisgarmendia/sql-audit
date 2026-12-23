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
  "NoiseView.svelte": { rules: "rules", rulesLoading: "loading", pending: "pending" },
  "ExclusionBuilder.svelte": { preview: "preview", confirming: "confirming", saveError: "saveError" },
  "EventDrawer.svelte": { excluding: "excluding" },
  "DatabasesView.svelte": { inventoryDatabases: "inventory", inventoryLoading: "loading", selectedDb: "selected", tables: "tables" },
  "AgentActions.svelte": { data: "orders?.[agent.id]", confirming: "confirming", loadError: "loadError" },
  "RecommendedAlerts.svelte": { templates: "templates", supported: "supported" },
};

function seeded(file) {
  let source = readFileSync(file, "utf8").replaceAll("\r\n", "\n");
  for (const [name, seed] of Object.entries(SEEDS[file.pathname.split("/").pop()] ?? {})) {
    const declaration = new RegExp(`let ${name} = \\$state\\((.*)\\);`);
    assert.match(source, declaration, name);
    source = source.replace(declaration, (_, initial) => `let ${name} = $state(globalThis.seed.${seed} ?? ${initial});`);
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
const { setLocale } = await load("i18n.svelte.js");

async function renderView(name, seed, props = {}, role = "admin") {
  const { render } = await import("svelte/server");
  const { default: component } = await import(await moduleURL(new URL(name, lib)));
  globalThis.seed = seed;
  auth.role = role;
  setLocale("es");
  return render(component, { props }).body.replace(/<!--.*?-->/g, "");
}

const has = (html, ...parts) => parts.forEach((part) => assert.ok(html.includes(part), "missing: " + part));
const lacks = (html, ...parts) => parts.forEach((part) => assert.ok(!html.includes(part), "unexpected: " + part));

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
    const html = await renderView("NoiseView.svelte", { rules: [rule(n)], loading: false });
    assert.equal(count(html, 'class="excl-cond"'), n);
    has(html, "Usuario", "ana", "luis", "marta", "2026", "no se guardan", "no se pueden recuperar");
    if (n > 1) has(html, "Máquina", "PC-01", "ventas");
  }
  const viewer = await renderView("NoiseView.svelte", { rules: [rule(3)], loading: false }, {}, "viewer");
  has(viewer, "PC-01");
  assert.match(viewer, /<button[^>]*disabled[^>]*>editar/i);
});

test("the one-click panel warns and offers more criteria", async () => {
  const pending = { field: "principal", value: "sa", pattern: "sa", loading: false, matched: 3, total: 9, warnings: [{ code: "failed_logins", count: 2 }], alarm_rules: [{ id: "a", name: "Fuerza bruta", events: 2 }] };
  const html = await renderView("NoiseView.svelte", { rules: [], loading: false, pending });
  has(html, "Añadir más criterios", "excluir de todos modos", "2 inicios de sesión fallidos", "Fuerza bruta", "no se pueden recuperar");
  has(await renderView("NoiseView.svelte", { rules: [], loading: false, pending: { ...pending, warnings: [], alarm_rules: [] } }), "confirmar exclusión");
});

test("the rule editor shows 1, 3 and 20 conditions", async () => {
  for (const n of [1, 3, 20]) {
    const html = await renderView("ExclusionBuilder.svelte", {}, { initial: conds(n) });
    assert.equal(count(html, 'class="excl-row"'), n);
    has(html, "Se excluye solo si se cumplen TODOS los criterios", "Usuario es ana", "no se pueden recuperar", "Dirección IP", "Máquina");
    if (n > 1) has(html, "Usuario es ana y Base es ventas y Máquina es PC-01", "se puede falsificar");
    else lacks(html, "se puede falsificar");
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
