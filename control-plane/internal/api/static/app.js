"use strict";

const CATEGORIES = ["login", "ddl", "dml", "permission", "admin"];
const AUTO_REFRESH_MS = 10000;

const state = {
  view: "global",
  instance: "",
  database: "",
  category: "",
};

let instancesCache = [];
let databasesCache = [];

function esc(value) {
  return String(value == null ? "" : value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function fmtNumber(value) {
  if (typeof value !== "number" || Number.isNaN(value)) return "0";
  return value.toLocaleString();
}

function fmtTime(value) {
  if (!value) return "—";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  return d.toLocaleString();
}

async function apiJSON(path) {
  const res = await fetch(path, { headers: { Accept: "application/json" } });
  let body = null;
  try {
    body = await res.json();
  } catch (_) {
    body = null;
  }
  if (!res.ok) {
    const msg = body && body.error ? body.error : "request failed with status " + res.status;
    throw new Error(msg);
  }
  return body;
}

function setText(id, value) {
  const el = document.getElementById(id);
  if (el) el.textContent = value;
}

async function loadOverview() {
  try {
    const data = await apiJSON("/api/overview");
    setText("overview-total", fmtNumber(data.event_count || 0));
    const byCat = data.events_by_category || {};
    for (const cat of CATEGORIES) {
      setText("overview-" + cat, fmtNumber(byCat[cat] || 0));
    }
    setText("overview-agents", fmtNumber(data.active_agents || 0));
  } catch (err) {
    console.error("overview refresh failed", err);
  }
}

function rebuildInstanceOptions() {
  const sel = document.getElementById("filter-instance");
  const current = state.instance;
  const options = ['<option value="">All instances</option>'];
  for (const inst of instancesCache) {
    const label = inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id;
    options.push('<option value="' + esc(inst.id) + '">' + esc(label) + "</option>");
  }
  if (current && !instancesCache.some((i) => i.id === current)) {
    options.push('<option value="' + esc(current) + '">' + esc(current) + "</option>");
  }
  sel.innerHTML = options.join("");
  sel.value = current;
}

function rebuildDatabaseOptions() {
  const sel = document.getElementById("filter-database");
  const current = state.database;
  let dbs = databasesCache;
  if (state.instance) {
    dbs = dbs.filter((d) => d.instance_id === state.instance);
  }
  const names = Array.from(new Set(dbs.map((d) => d.database_name))).sort();
  const options = ['<option value="">All databases</option>'];
  for (const name of names) {
    options.push('<option value="' + esc(name) + '">' + esc(name) + "</option>");
  }
  if (current && !names.includes(current)) {
    options.push('<option value="' + esc(current) + '">' + esc(current) + "</option>");
  }
  sel.innerHTML = options.join("");
  sel.value = current;
}

function syncFilterSelects() {
  document.getElementById("filter-instance").value = state.instance;
  document.getElementById("filter-database").value = state.database;
  document.getElementById("filter-category").value = state.category;
}

async function loadFilterOptions() {
  const [instances, databases] = await Promise.all([
    apiJSON("/api/instances"),
    apiJSON("/api/databases"),
  ]);
  instancesCache = instances;
  databasesCache = databases;
  rebuildInstanceOptions();
  rebuildDatabaseOptions();
  syncFilterSelects();
}

function eventRow(e) {
  const db = e.database_name == null
    ? '<span class="muted">—</span>'
    : esc(e.database_name);
  const host = e.client_host == null
    ? '<span class="muted">—</span>'
    : esc(e.client_host);
  const success = e.success
    ? '<span class="badge ok">success</span>'
    : '<span class="badge fail">failed</span>';
  return (
    "<tr>" +
    '<td class="nowrap" title="' + esc(e.occurred_at) + '">' + esc(fmtTime(e.occurred_at)) + "</td>" +
    '<td class="mono">' + esc(e.instance_id) + "</td>" +
    "<td>" + db + "</td>" +
    '<td><span class="badge cat">' + esc(e.category) + "</span></td>" +
    '<td class="mono">' + esc(e.action) + "</td>" +
    '<td class="mono">' + esc(e.principal) + "</td>" +
    "<td>" + success + "</td>" +
    "<td>" + host + "</td>" +
    "</tr>"
  );
}

function renderEvents(events) {
  if (!events || events.length === 0) {
    return '<div class="empty">No events yet</div>';
  }
  return (
    '<div class="table-wrap"><table class="data">' +
    "<thead><tr>" +
    "<th>Occurred at</th><th>Instance</th><th>Database</th><th>Category</th>" +
    "<th>Action</th><th>Principal</th><th>Success</th><th>Client host</th>" +
    "</tr></thead><tbody>" +
    events.map(eventRow).join("") +
    "</tbody></table></div>"
  );
}

async function loadEvents() {
  const content = document.getElementById("content");
  const params = new URLSearchParams();
  if (state.instance) params.set("instance", state.instance);
  if (state.database) params.set("database", state.database);
  if (state.category) params.set("category", state.category);
  const qs = params.toString();
  try {
    const events = await apiJSON("/api/events" + (qs ? "?" + qs : ""));
    content.innerHTML = renderEvents(events);
  } catch (err) {
    content.innerHTML = '<div class="empty error">Failed to load events: ' + esc(err.message) + "</div>";
  }
}

async function loadInstances() {
  const content = document.getElementById("content");
  try {
    const rows = await apiJSON("/api/instances");
    if (!rows || rows.length === 0) {
      content.innerHTML = '<div class="empty">No instances registered yet</div>';
      return;
    }
    const body = rows.map((i) =>
      '<tr class="clickable" data-drill-instance="' + esc(i.id) + '">' +
      '<td class="mono">' + esc(i.id) + "</td>" +
      "<td>" + esc(i.name || "—") + "</td>" +
      '<td class="mono">' + esc(i.engine || "—") + "</td>" +
      '<td class="mono">' + esc(i.host || "—") + "</td>" +
      '<td class="num">' + fmtNumber(i.event_count || 0) + "</td>" +
      "</tr>"
    ).join("");
    content.innerHTML =
      '<div class="table-wrap"><table class="data clickable-rows">' +
      "<thead><tr><th>Instance</th><th>Name</th><th>Engine</th><th>Host</th>" +
      '<th class="num">Events</th></tr></thead><tbody>' + body + "</tbody></table></div>";
  } catch (err) {
    content.innerHTML = '<div class="empty error">Failed to load instances: ' + esc(err.message) + "</div>";
  }
}

async function loadDatabases() {
  const content = document.getElementById("content");
  try {
    const rows = await apiJSON("/api/databases");
    if (!rows || rows.length === 0) {
      content.innerHTML = '<div class="empty">No databases seen yet</div>';
      return;
    }
    const body = rows.map((d) =>
      '<tr class="clickable" data-drill-instance="' + esc(d.instance_id) +
      '" data-drill-database="' + esc(d.database_name) + '">' +
      '<td class="mono">' + esc(d.instance_id) + "</td>" +
      '<td class="mono">' + esc(d.database_name) + "</td>" +
      '<td class="num">' + fmtNumber(d.event_count || 0) + "</td>" +
      "</tr>"
    ).join("");
    content.innerHTML =
      '<div class="table-wrap"><table class="data clickable-rows">' +
      '<thead><tr><th>Instance</th><th>Database</th><th class="num">Events</th></tr></thead>' +
      "<tbody>" + body + "</tbody></table></div>";
  } catch (err) {
    content.innerHTML = '<div class="empty error">Failed to load databases: ' + esc(err.message) + "</div>";
  }
}

async function loadAgents() {
  const content = document.getElementById("content");
  try {
    const rows = await apiJSON("/api/agents");
    if (!rows || rows.length === 0) {
      content.innerHTML = '<div class="empty">No agents registered yet</div>';
      return;
    }
    const body = rows.map((a) => {
      const cls = a.status === "online" ? "online" : "offline";
      return (
        "<tr>" +
        '<td class="mono">' + esc(a.id) + "</td>" +
        '<td class="mono">' + esc(a.instance_id) + "</td>" +
        '<td><span class="badge ' + cls + '">' + esc(a.status || "unknown") + "</span></td>" +
        '<td class="nowrap" title="' + esc(a.last_seen_at || "") + '">' +
        esc(a.last_seen_at ? fmtTime(a.last_seen_at) : "Never") + "</td>" +
        '<td class="mono">' + esc(a.version || "—") + "</td>" +
        "</tr>"
      );
    }).join("");
    content.innerHTML =
      '<div class="table-wrap"><table class="data">' +
      "<thead><tr><th>Agent</th><th>Instance</th><th>Status</th><th>Last seen</th>" +
      "<th>Version</th></tr></thead><tbody>" + body + "</tbody></table></div>";
  } catch (err) {
    content.innerHTML = '<div class="empty error">Failed to load agents: ' + esc(err.message) + "</div>";
  }
}

function globalSubtitle() {
  const parts = [];
  if (state.instance) parts.push("Instance " + state.instance);
  if (state.database) parts.push("Database " + state.database);
  if (state.category) parts.push("Category " + state.category);
  return parts.length ? parts.join(" · ") : "All instances";
}

function updateViewChrome() {
  document.querySelectorAll(".nav-item").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.view === state.view);
  });
  const filters = document.getElementById("filters");
  filters.hidden = state.view !== "global";
  const titles = {
    global: ["Global audit", globalSubtitle()],
    instances: ["Instances", "Registered database instances — click a row to inspect its events"],
    databases: ["Databases", "Databases seen in audit events — click a row to drill into instance and database"],
    agents: ["Agents", "Agent fleet status and last heartbeat"],
  };
  const current = titles[state.view] || titles.global;
  setText("view-title", current[0]);
  setText("view-subtitle", current[1]);
}

function loadCurrentView() {
  switch (state.view) {
    case "instances":
      return loadInstances();
    case "databases":
      return loadDatabases();
    case "agents":
      return loadAgents();
    default:
      return loadEvents();
  }
}

async function refreshAll() {
  const results = await Promise.allSettled([loadOverview(), loadFilterOptions()]);
  if (results[0].status === "rejected") console.error("overview refresh failed", results[0].reason);
  if (results[1].status === "rejected") console.error("filter options refresh failed", results[1].reason);
  await loadCurrentView();
}

async function drillTo(instance, database) {
  state.view = "global";
  state.instance = instance || "";
  state.database = database || "";
  state.category = "";
  rebuildInstanceOptions();
  rebuildDatabaseOptions();
  syncFilterSelects();
  updateViewChrome();
  await refreshAll();
}

function init() {
  document.querySelectorAll(".nav-item").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.view = btn.dataset.view;
      updateViewChrome();
      loadCurrentView();
    });
  });

  document.getElementById("filter-instance").addEventListener("change", (ev) => {
    state.instance = ev.target.value;
    if (state.instance && state.database && !databasesCache.some(
      (d) => d.instance_id === state.instance && d.database_name === state.database
    )) {
      state.database = "";
    }
    rebuildDatabaseOptions();
    updateViewChrome();
    loadEvents();
  });

  document.getElementById("filter-database").addEventListener("change", (ev) => {
    state.database = ev.target.value;
    updateViewChrome();
    loadEvents();
  });

  document.getElementById("filter-category").addEventListener("change", (ev) => {
    state.category = ev.target.value;
    updateViewChrome();
    loadEvents();
  });

  document.getElementById("clear-filters").addEventListener("click", () => {
    state.instance = "";
    state.database = "";
    state.category = "";
    rebuildInstanceOptions();
    rebuildDatabaseOptions();
    syncFilterSelects();
    updateViewChrome();
    loadEvents();
  });

  document.getElementById("refresh-btn").addEventListener("click", () => {
    refreshAll();
  });

  document.getElementById("content").addEventListener("click", (ev) => {
    const row = ev.target.closest("tr[data-drill-instance]");
    if (!row) return;
    drillTo(row.dataset.drillInstance || "", row.dataset.drillDatabase || "");
  });

  updateViewChrome();
  refreshAll();
  setInterval(refreshAll, AUTO_REFRESH_MS);
}

init();
