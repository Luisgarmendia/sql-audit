<script>
  import { onMount } from "svelte";
  import { apiJSON } from "./lib/api.js";
  import { AUTO_REFRESH_MS, VIEWS } from "./lib/constants.js";
  import { clearError, errorState, reportError } from "./lib/errors.svelte.js";
  import Overview from "./lib/Overview.svelte";
  import Filters from "./lib/Filters.svelte";
  import EventsTable from "./lib/EventsTable.svelte";
  import InstancesTable from "./lib/InstancesTable.svelte";
  import DatabasesTable from "./lib/DatabasesTable.svelte";
  import AgentsTable from "./lib/AgentsTable.svelte";

  const VIEW_TITLES = {
    global: "Global audit",
    instances: "Instances",
    databases: "Databases",
    agents: "Agents",
  };

  const VIEW_SUBTITLES = {
    instances: "Registered database instances — click a row to inspect its events",
    databases: "Databases seen in audit events — click a row to drill into instance and database",
    agents: "Agent fleet status and last heartbeat",
  };

  let view = $state("global");
  let filters = $state({ instance: "", database: "", category: "" });
  let overview = $state(null);
  let instances = $state([]);
  let databases = $state([]);
  let events = $state(null);
  let instanceRows = $state(null);
  let databaseRows = $state(null);
  let agentRows = $state(null);

  let viewSeq = 0;
  let viewAbort = null;
  let overviewSeq = 0;
  let optionsSeq = 0;

  let subtitle = $derived.by(() => {
    if (view !== "global") return VIEW_SUBTITLES[view];
    const parts = [];
    if (filters.instance) parts.push("Instance " + filters.instance);
    if (filters.database) parts.push("Database " + filters.database);
    if (filters.category) parts.push("Category " + filters.category);
    return parts.length ? parts.join(" · ") : "All instances";
  });

  let instanceOptions = $derived.by(() => {
    const options = instances.map((inst) => ({
      value: inst.id,
      label: inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id,
    }));
    if (filters.instance && !options.some((opt) => opt.value === filters.instance)) {
      options.push({ value: filters.instance, label: filters.instance });
    }
    return options;
  });

  let databaseOptions = $derived.by(() => {
    let dbs = databases;
    if (filters.instance) {
      dbs = dbs.filter((db) => db.instance_id === filters.instance);
    }
    const names = Array.from(new Set(dbs.map((db) => db.database_name))).sort();
    if (filters.database && !names.includes(filters.database)) {
      names.push(filters.database);
    }
    return names;
  });

  async function loadOverview() {
    const seq = ++overviewSeq;
    try {
      const data = await apiJSON("/api/overview");
      if (seq !== overviewSeq) return;
      overview = {
        event_count: data.event_count || 0,
        events_by_category: data.events_by_category || {},
        active_agents: data.active_agents || 0,
      };
    } catch (err) {
      if (seq !== overviewSeq || err?.name === "AbortError") return;
      reportError("Failed to load overview", err);
    }
  }

  async function loadOptions() {
    const seq = ++optionsSeq;
    try {
      const [instanceList, databaseList] = await Promise.all([
        apiJSON("/api/instances"),
        apiJSON("/api/databases"),
      ]);
      if (seq !== optionsSeq) return;
      instances = instanceList;
      databases = databaseList;
    } catch (err) {
      if (seq !== optionsSeq || err?.name === "AbortError") return;
      reportError("Failed to load filter options", err);
    }
  }

  async function loadViewData() {
    const seq = ++viewSeq;
    viewAbort?.abort();
    const controller = new AbortController();
    viewAbort = controller;
    const requestedView = view;
    try {
      switch (requestedView) {
        case "instances": {
          const rows = await apiJSON("/api/instances", { signal: controller.signal });
          if (seq !== viewSeq) return;
          instanceRows = rows;
          break;
        }
        case "databases": {
          const rows = await apiJSON("/api/databases", { signal: controller.signal });
          if (seq !== viewSeq) return;
          databaseRows = rows;
          break;
        }
        case "agents": {
          const rows = await apiJSON("/api/agents", { signal: controller.signal });
          if (seq !== viewSeq) return;
          agentRows = rows;
          break;
        }
        default: {
          const params = new URLSearchParams();
          if (filters.instance) params.set("instance", filters.instance);
          if (filters.database) params.set("database", filters.database);
          if (filters.category) params.set("category", filters.category);
          const qs = params.toString();
          const rows = await apiJSON("/api/events" + (qs ? "?" + qs : ""), {
            signal: controller.signal,
          });
          if (seq !== viewSeq) return;
          events = rows;
        }
      }
    } catch (err) {
      if (seq !== viewSeq || err?.name === "AbortError") return;
      const contexts = {
        instances: "Failed to load instances",
        databases: "Failed to load databases",
        agents: "Failed to load agents",
      };
      reportError(contexts[requestedView] || "Failed to load events", err);
    }
  }

  async function refreshAll() {
    clearError();
    await Promise.all([loadOverview(), loadOptions(), loadViewData()]);
  }

  function setView(nextView) {
    view = nextView;
    clearError();
    loadViewData();
  }

  function changeInstance(value) {
    filters.instance = value;
    if (
      filters.instance &&
      filters.database &&
      !databases.some(
        (db) => db.instance_id === filters.instance && db.database_name === filters.database
      )
    ) {
      filters.database = "";
    }
    clearError();
    loadViewData();
  }

  function changeDatabase(value) {
    filters.database = value;
    clearError();
    loadViewData();
  }

  function changeCategory(value) {
    filters.category = value;
    clearError();
    loadViewData();
  }

  function clearFilters() {
    filters.instance = "";
    filters.database = "";
    filters.category = "";
    clearError();
    loadViewData();
  }

  function drillTo(instance, database) {
    view = "global";
    filters.instance = instance || "";
    filters.database = database || "";
    filters.category = "";
    refreshAll();
  }

  onMount(() => {
    refreshAll();
    const timer = setInterval(refreshAll, AUTO_REFRESH_MS);
    return () => clearInterval(timer);
  });
</script>

<div class="app">
  <aside class="sidebar">
    <div class="brand">
      <span class="brand-mark">SQL</span>
      <div>
        <h1>SQL Audit</h1>
        <p class="muted">Control Plane</p>
      </div>
    </div>
    <nav class="nav" aria-label="Views">
      {#each VIEWS as item (item.id)}
        <button
          type="button"
          class="nav-item"
          class:active={view === item.id}
          onclick={() => setView(item.id)}
        >{item.label}</button>
      {/each}
    </nav>
    <p class="sidebar-note">Auto-refresh every 10s</p>
  </aside>

  <main class="main">
    <header class="topbar">
      <div>
        <h2>{VIEW_TITLES[view]}</h2>
        <p class="muted">{subtitle}</p>
      </div>
      <button type="button" class="refresh-btn" onclick={() => refreshAll()}>Refresh</button>
    </header>

    <Overview {overview} />

    {#if view === "global"}
      <Filters
        {filters}
        {instanceOptions}
        {databaseOptions}
        onInstanceChange={changeInstance}
        onDatabaseChange={changeDatabase}
        onCategoryChange={changeCategory}
        onClear={clearFilters}
      />
    {/if}

    <section id="content" class="content" aria-live="polite">
      {#if errorState.message}
        <div class="empty error error-banner" role="alert">{errorState.message}</div>
      {/if}
      {#if view === "global" && events !== null}
        <EventsTable rows={events} />
      {:else if view === "instances" && instanceRows !== null}
        <InstancesTable rows={instanceRows} onDrill={drillTo} />
      {:else if view === "databases" && databaseRows !== null}
        <DatabasesTable rows={databaseRows} onDrill={drillTo} />
      {:else if view === "agents" && agentRows !== null}
        <AgentsTable rows={agentRows} />
      {/if}
    </section>
  </main>
</div>
