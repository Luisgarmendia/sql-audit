<script>
  import { onMount, tick } from "svelte";
  import { apiJSON } from "./lib/api.js";
  import { clearToken } from "./lib/auth.svelte.js";
  import { AUTO_REFRESH_MS, NAV_ITEMS, PAGE_SIZE, RANGES } from "./lib/constants.js";
  import { clearError, errorState, reportError } from "./lib/errors.svelte.js";
  import { fmtNumber, fmtRelative, rangeBounds } from "./lib/format.js";
  import { buildQuery, DEFAULT_FILTERS, parseUrlState } from "./lib/url.js";
  import AgentsTable from "./lib/AgentsTable.svelte";
  import AlarmsView from "./lib/AlarmsView.svelte";
  import Dashboard from "./lib/Dashboard.svelte";
  import ServerPanel from "./lib/ServerPanel.svelte";
  import CommandPalette from "./lib/CommandPalette.svelte";
  import DatabasesTable from "./lib/DatabasesTable.svelte";
  import EventsTable from "./lib/EventsTable.svelte";
  import Filters from "./lib/Filters.svelte";
  import InstancesTable from "./lib/InstancesTable.svelte";
  import NavPanel from "./lib/NavPanel.svelte";
  import NoiseView from "./lib/NoiseView.svelte";
  import SqlScripts from "./lib/SqlScripts.svelte";
  import Overview from "./lib/Overview.svelte";

  const initial = parseUrlState(typeof window !== "undefined" ? window.location.search : "");

  let view = $state(initial.view);
  let filters = $state({ ...initial.filters });
  let page = $state(initial.page);

  let overview = $state(null);
  let overviewLoading = $state(true);
  let dashboard = $state(null);
  let dashboardLoading = $state(initial.view === "dashboard");
  let dashboardFailed = $state(false);
  let pendingExpandId = null;
  let instances = $state(null);
  let databases = $state(null);
  let optionsLoading = $state(true);
  let events = $state(null);
  let eventsLoading = $state(initial.view === "audit");
  let agentRows = $state(null);
  let agentsLoading = $state(true);

  let serverPanel = $state(null); // null | { mode: "add" } | { mode: "prepare", instance } | { mode: "edit", instance }
  let instanceNotice = $state("");
  let selectedInstanceId = $state(null);
  let ruleFormOpen = $state(false);
  let scriptsFor = $state(null); // instance whose SQL scripts panel is open
  let alarmsTick = $state(0);
  let alarmSummary = $state({ open: null, ack: null, rules: null });

  let lastUpdatedAt = $state(null);
  let nowMs = $state(Date.now());
  let autoRefresh = $state(true);

  let selectedId = $state(null);
  let expandedId = $state(null);
  let detail = $state(null);
  let detailLoading = $state(false);
  let detailError = $state("");

  let paletteOpen = $state(false);
  let paletteReturnFocus = null;
  let searchEl = $state();
  let paletteButtonEl = $state();

  let searchTimer = null;

  let eventsSeq = 0;
  let eventsAbort = null;
  let dashboardSeq = 0;
  let dashboardAbort = null;
  let overviewSeq = 0;
  let overviewAbort = null;
  let optionsSeq = 0;
  let optionsAbort = null;
  let agentsSeq = 0;
  let agentsAbort = null;
  let detailSeq = 0;
  let detailAbort = null;

  let mainError = $derived(Boolean(errorState.message) && errorState.source !== "detail");
  let busy = $derived(dashboardLoading || eventsLoading || overviewLoading || optionsLoading || agentsLoading);
  let stale = $derived(
    mainError ||
      (autoRefresh &&
        lastUpdatedAt !== null &&
        nowMs - lastUpdatedAt > AUTO_REFRESH_MS * 2 + 5000)
  );

  let freshnessText = $derived.by(() => {
    if (lastUpdatedAt === null) {
      if (mainError) return "unavailable";
      return busy ? "loading…" : "not updated";
    }
    const updated = "updated " + fmtRelative(new Date(lastUpdatedAt).toISOString(), nowMs);
    return stale ? "stale · " + updated : updated;
  });

  let brandPath = $derived.by(() => {
    if (view !== "audit") return "/global/" + view;
    if (!filters.instance) return "/global/audit";
    return "/" + filters.instance + (filters.database ? "/" + filters.database : "") + "/audit";
  });

  let selectedInstance = $derived.by(() => {
    const list = instances || [];
    return list.find((inst) => inst.id === selectedInstanceId) || list[0] || null;
  });

  let instanceOptions = $derived.by(() => {
    const options = (instances || []).map((inst) => ({
      value: inst.id,
      label: inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id,
    }));
    if (filters.instance && !options.some((option) => option.value === filters.instance)) {
      options.push({ value: filters.instance, label: filters.instance });
    }
    return options;
  });

  let databaseOptions = $derived.by(() => {
    const all = databases || [];
    const scoped = filters.instance ? all.filter((db) => db.instance_id === filters.instance) : all;
    const names = Array.from(
      new Set(scoped.map((db) => db.database_name).filter(Boolean))
    ).sort((a, b) => a.localeCompare(b));
    if (filters.database && !names.includes(filters.database)) names.push(filters.database);
    return names;
  });

  let rangeLabel = $derived.by(() => {
    const range = RANGES.find((item) => item.value === filters.range);
    return range ? range.label : filters.range;
  });

  let windowText = $derived.by(() => {
    if (filters.range === "custom") {
      const from = filters.from
        ? filters.from.replace("T", " ").replace(/\.\d+Z$/, "Z")
        : "…";
      const to = filters.to ? filters.to.replace("T", " ").replace(/\.\d+Z$/, "Z") : "now";
      return from + " → " + to;
    }
    return rangeLabel;
  });

  let activeFilterText = $derived.by(() => {
    const parts = [];
    if (filters.category) parts.push("category=" + filters.category);
    if (filters.q.trim()) parts.push('query="' + filters.q.trim() + '"');
    if (filters.instance) parts.push("instance=" + filters.instance);
    if (filters.database) parts.push("database=" + filters.database);
    if (filters.outcome !== "any") parts.push("outcome=" + filters.outcome);
    return parts.length ? parts.join(", ") : "none";
  });

  let hasActiveFilters = $derived(
    Boolean(filters.q.trim()) ||
      filters.range !== "all" ||
      Boolean(filters.instance) ||
      Boolean(filters.database) ||
      Boolean(filters.category) ||
      filters.outcome !== "any"
  );

  let listTitle = $derived.by(() => {
    if (view === "dashboard") return "dashboard · last " + filters.range;
    if (view === "audit") return "events · " + rangeLabel;
    if (view === "instances") return "instances · " + (instances ? fmtNumber(instances.length) : "…");
    if (view === "databases") return "databases · " + (databases ? fmtNumber(databases.length) : "…");
    if (view === "agents") return "agents · " + (agentRows ? fmtNumber(agentRows.length) : "…");
    if (view === "alarms") return "alarms";
    if (view === "noise") return "noise / exclusions · last " + filters.range;
    return view;
  });

  let selectedIndex = $derived.by(() => {
    if (!events || !selectedId) return -1;
    return events.items.findIndex((item) => item.id === selectedId);
  });

  let selectedEvent = $derived.by(() =>
    events && selectedIndex >= 0 ? events.items[selectedIndex] : null
  );

  let scopeLabel = $derived.by(() => {
    if (!filters.instance) return "audit/global";
    return "audit/" + filters.instance + (filters.database ? "/" + filters.database : "");
  });

  let totalPages = $derived(
    events ? Math.max(1, Math.ceil((events.total || 0) / (events.limit || PAGE_SIZE))) : 1
  );

  let pageStart = $derived(
    events && events.total > 0 ? (page - 1) * (events.limit || PAGE_SIZE) + 1 : 0
  );

  let pageEnd = $derived(
    events ? Math.min(page * (events.limit || PAGE_SIZE), events.total) : 0
  );

  let shownText = $derived(
    events ? events.items.length + "/" + fmtNumber(events.total) : "—"
  );

  let rowText = $derived(
    selectedIndex >= 0 && events ? selectedIndex + 1 + "/" + events.items.length : "—"
  );

  let agentOnlineCount = $derived((agentRows || []).filter((agent) => agent.online).length);
  let agentOfflineCount = $derived(
    Math.max(0, (agentRows ? agentRows.length : 0) - agentOnlineCount)
  );

  let paletteCommands = $derived.by(() => {
    const cmds = [];
    for (const item of NAV_ITEMS) {
      cmds.push({
        id: "view-" + item.id,
        label: "switch to " + item.label,
        desc: view === item.id ? "current view" : "view=" + item.id,
        shortcut: "view=" + item.id,
        run: () => {
          navigate(item.id);
          focusPaletteButton();
        },
      });
    }
    cmds.push(
      {
        id: "add-server",
        label: "add server / prepare agent",
        desc: "register a SQL Server instance",
        shortcut: "n",
        run: () => openAddServer(),
      },
      {
        id: "edit-instance",
        label: "edit instance",
        desc: selectedInstance ? "edit " + selectedInstance.id : "no instance registered",
        shortcut: "e",
        run: () => openEditServer(),
      },
      {
        id: "open-scripts",
        label: "open SQL scripts",
        desc: selectedInstance ? "generate T-SQL for " + selectedInstance.id : "no instance registered",
        shortcut: "sql",
        run: () => openScripts(),
      },
      {
        id: "new-rule",
        label: "new alarm rule",
        desc: "open the alarms rule form",
        shortcut: "n",
        run: () => openNewRule(),
      }
    );
    cmds.push({
      id: "focus-search",
      label: "focus search filter",
      desc: "type to narrow rows",
      shortcut: "/",
      run: () => {
        focusSearch();
      },
    });
    for (const range of RANGES) {
      if (range.value === "custom") continue;
      cmds.push({
        id: "range-" + range.value,
        label: "set time range: " + range.label,
        desc: "window filter",
        shortcut: "range=" + range.value,
        run: () => {
          applyFilterChange("range", range.value);
          focusPaletteButton();
        },
      });
    }
    cmds.push({
      id: "clear-filters",
      label: "clear filters",
      desc: "show all events",
      shortcut: "all",
      run: () => {
        clearAllFilters();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "toggle-auto-refresh",
      label: "toggle auto-refresh",
      desc: autoRefresh ? "currently on · every 15s" : "currently paused",
      shortcut: "auto",
      run: () => {
        toggleAutoRefresh();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "refresh",
      label: "refresh now",
      desc: "reload data from api",
      shortcut: "r",
      run: () => {
        refreshAll();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "show-failed",
      label: "show failed only",
      desc: "outcome=failed",
      shortcut: "outcome=failed",
      run: () => {
        showQuickFilter({ outcome: "failed" });
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "show-login",
      label: "show login events",
      desc: "category=login",
      shortcut: "cat=login",
      run: () => {
        showQuickFilter({ category: "login" });
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "show-ddl",
      label: "show ddl events",
      desc: "category=ddl",
      shortcut: "cat=ddl",
      run: () => {
        showQuickFilter({ category: "ddl" });
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "lock",
      label: "lock console",
      desc: "clear admin token and sign out",
      shortcut: "lock",
      run: () => clearToken(),
    });
    if (view === "audit") {
      cmds.push(
        {
          id: "next-event",
          label: "next event",
          desc: "move selection down",
          shortcut: "j",
          run: () => moveSelection(1),
        },
        {
          id: "prev-event",
          label: "previous event",
          desc: "move selection up",
          shortcut: "k",
          run: () => moveSelection(-1),
        },
        {
          id: "toggle-details",
          label: "toggle details",
          desc: "expand or collapse selected row",
          shortcut: "⏎",
          run: () => toggleExpand(),
        }
      );
    }
    return cmds;
  });

  async function openAddServer() {
    if (view !== "instances") navigate("instances");
    instanceNotice = "";
    serverPanel = { mode: "add" };
  }

  function openAgentUpdate(agent) {
    if (!agent?.instance_id) return;
    const row =
      (instances || []).find((inst) => inst.id === agent.instance_id) || {
        id: agent.instance_id,
        name: agent.instance_id,
      };
    if (view !== "instances") navigate("instances");
    selectedInstanceId = row.id;
    instanceNotice = "";
    scriptsFor = null;
    serverPanel = { mode: "prepare", instance: row };
  }

  async function openEditServer(instance = selectedInstance) {
    if (!instance) return;
    if (view !== "instances") navigate("instances");
    instanceNotice = "";
    try {
      const detail = await apiJSON("/api/instances/" + encodeURIComponent(instance.id));
      if (view !== "instances") return;
      serverPanel = { mode: "edit", instance: detail };
    } catch (err) {
      reportError("Failed to load instance", err, { retry: () => openEditServer(instance) });
    }
  }

  async function openScripts(instance = selectedInstance) {
    if (!instance) return;
    if (view !== "instances") navigate("instances");
    serverPanel = null;
    instanceNotice = "";
    scriptsFor = instance;
  }

  async function openNewRule() {
    if (view !== "alarms") navigate("alarms");
    ruleFormOpen = true;
  }

  function closeServerPanel() {
    serverPanel = null;
  }

  function setNoise(patch) {
    filters = { ...filters, ...patch };
    clearError();
    writeUrl();
  }

  function setAlarmStatus(value) {
    filters = { ...filters, status: value };
    writeUrl();
  }

  function cancelSearchTimer() {
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
  }

  function writeUrl(replace = false) {
    if (typeof window === "undefined") return;
    const qs = buildQuery({ view, filters, page });
    const next = window.location.pathname + qs + window.location.hash;
    const current = window.location.pathname + window.location.search + window.location.hash;
    if (next === current) return;
    if (replace) window.history.replaceState(null, "", next);
    else window.history.pushState(null, "", next);
  }

  function eventsQuery() {
    const params = new URLSearchParams();
    if (filters.instance) params.set("instance", filters.instance);
    if (filters.database) params.set("database", filters.database);
    if (filters.category) params.set("category", filters.category);
    if (filters.outcome === "success") params.set("success", "true");
    else if (filters.outcome === "failed") params.set("success", "false");
    const q = filters.q.trim();
    if (q) params.set("q", q);
    const { from, to } = rangeBounds(filters, Date.now());
    if (from) params.set("from", from);
    if (to) params.set("to", to);
    params.set("limit", String(PAGE_SIZE));
    params.set("offset", String((page - 1) * PAGE_SIZE));
    const qs = params.toString();
    return "/api/events" + (qs ? "?" + qs : "");
  }

  function overviewQuery() {
    const params = new URLSearchParams();
    if (filters.instance) params.set("instance", filters.instance);
    if (filters.database) params.set("database", filters.database);
    const { from, to } = rangeBounds(filters, Date.now());
    if (from) params.set("from", from);
    if (to) params.set("to", to);
    const qs = params.toString();
    return "/api/overview" + (qs ? "?" + qs : "");
  }

  function collapseDetail() {
    detailSeq++;
    detailAbort?.abort();
    detailAbort = null;
    expandedId = null;
    detail = null;
    detailLoading = false;
    detailError = "";
  }

  async function loadDetail(id) {
    const seq = ++detailSeq;
    detailAbort?.abort();
    const controller = new AbortController();
    detailAbort = controller;
    detail = null;
    detailError = "";
    detailLoading = true;
    try {
      const data = await apiJSON("/api/events/" + encodeURIComponent(id), {
        signal: controller.signal,
      });
      if (seq !== detailSeq || expandedId !== id) return;
      detail = data;
      detailLoading = false;
    } catch (err) {
      if (seq !== detailSeq || err?.name === "AbortError") return;
      detailLoading = false;
      detailError =
        "Failed to load event details: " + (err instanceof Error ? err.message : String(err));
    }
  }

  function onRetryDetail(id) {
    loadDetail(id);
  }

  async function loadEvents({ clear = false } = {}) {
    const seq = ++eventsSeq;
    eventsAbort?.abort();
    const controller = new AbortController();
    eventsAbort = controller;
    if (clear) events = null;
    eventsLoading = true;
    try {
      const data = await apiJSON(eventsQuery(), { signal: controller.signal });
      if (seq !== eventsSeq) return;
      const limit = data.limit || PAGE_SIZE;
      const pages = Math.max(1, Math.ceil((data.total || 0) / limit));
      if (page > pages) {
        page = pages;
        writeUrl(true);
        eventsLoading = false;
        loadEvents({ clear });
        return;
      }
      events = data;
      eventsLoading = false;
      lastUpdatedAt = Date.now();
      const pending = pendingExpandId;
      pendingExpandId = null;
      if (pending && data.items.some((item) => item.id === pending)) {
        selectedId = pending;
        expandedId = pending;
        loadDetail(pending);
        focusRow(pending);
      } else if (data.items.length === 0) {
        selectedId = null;
        if (expandedId) collapseDetail();
      } else {
        if (!data.items.some((item) => item.id === selectedId)) {
          selectedId = data.items[0].id;
        }
        if (expandedId && !data.items.some((item) => item.id === expandedId)) {
          collapseDetail();
        }
      }
    } catch (err) {
      if (seq !== eventsSeq || err?.name === "AbortError") return;
      eventsLoading = false;
      reportError("Failed to load events", err, { retry: () => refreshAll() });
    }
  }

  function dashboardQuery() {
    const params = new URLSearchParams();
    params.set("range", filters.range);
    if (filters.instance) params.set("instance", filters.instance);
    return "/api/dashboard?" + params.toString();
  }

  async function loadDashboard({ clear = false } = {}) {
    const seq = ++dashboardSeq;
    dashboardAbort?.abort();
    const controller = new AbortController();
    dashboardAbort = controller;
    if (clear) dashboard = null;
    dashboardLoading = true;
    try {
      const data = await apiJSON(dashboardQuery(), { signal: controller.signal });
      if (seq !== dashboardSeq) return;
      dashboard = data;
      dashboardFailed = false;
      dashboardLoading = false;
      lastUpdatedAt = Date.now();
    } catch (err) {
      if (seq !== dashboardSeq || err?.name === "AbortError") return;
      dashboardLoading = false;
      dashboardFailed = true;
      reportError("Failed to load dashboard", err, { retry: () => loadDashboard() });
    }
  }

  function setDashboard(patch) {
    filters = { ...filters, ...patch };
    clearError();
    writeUrl();
    loadDashboard({ clear: true });
  }

  function dashboardAudit(patch) {
    const next = { range: "custom", ...patch };
    if (!("instance" in patch) && filters.instance) next.instance = filters.instance;
    commitFilters(next, { reset: true });
  }

  function dashboardOpenEvent(item, patch) {
    dashboardAudit(patch);
    pendingExpandId = item.id;
  }

  async function loadOverview() {
    const seq = ++overviewSeq;
    overviewAbort?.abort();
    const controller = new AbortController();
    overviewAbort = controller;
    overviewLoading = true;
    try {
      const data = await apiJSON(overviewQuery(), { signal: controller.signal });
      if (seq !== overviewSeq) return;
      overview = data;
      overviewLoading = false;
      lastUpdatedAt = Date.now();
    } catch (err) {
      if (seq !== overviewSeq || err?.name === "AbortError") return;
      overviewLoading = false;
      reportError("Failed to load overview", err, { retry: () => refreshAll() });
    }
  }

  async function loadOptions() {
    const seq = ++optionsSeq;
    optionsAbort?.abort();
    const controller = new AbortController();
    optionsAbort = controller;
    optionsLoading = true;
    try {
      const [instanceList, databaseList] = await Promise.all([
        apiJSON("/api/instances", { signal: controller.signal }),
        apiJSON("/api/databases", { signal: controller.signal }),
      ]);
      if (seq !== optionsSeq) return;
      instances = instanceList;
      databases = databaseList;
      if (!instanceList.some((inst) => inst.id === selectedInstanceId)) {
        selectedInstanceId = instanceList.length > 0 ? instanceList[0].id : null;
      }
      optionsLoading = false;
      lastUpdatedAt = Date.now();
    } catch (err) {
      if (seq !== optionsSeq || err?.name === "AbortError") return;
      optionsLoading = false;
      reportError("Failed to load instances and databases", err, { retry: () => refreshAll() });
    }
  }

  async function loadAgents() {
    const seq = ++agentsSeq;
    agentsAbort?.abort();
    const controller = new AbortController();
    agentsAbort = controller;
    agentsLoading = true;
    try {
      const rows = await apiJSON("/api/agents", { signal: controller.signal });
      if (seq !== agentsSeq) return;
      agentRows = rows;
      agentsLoading = false;
      lastUpdatedAt = Date.now();
    } catch (err) {
      if (seq !== agentsSeq || err?.name === "AbortError") return;
      agentsLoading = false;
      reportError("Failed to load agents", err, { retry: () => refreshAll() });
    }
  }

  function refreshAll() {
    clearError();
    alarmsTick++;
    loadOverview();
    loadOptions();
    loadAgents();
    if (view === "dashboard") loadDashboard();
    if (view === "audit") loadEvents({ clear: false });
  }

  function abortIfNotNeeded() {
    if (view !== "dashboard") {
      dashboardSeq++;
      dashboardAbort?.abort();
      dashboardAbort = null;
      dashboardLoading = false;
    }
    if (view !== "audit") {
      eventsSeq++;
      eventsAbort?.abort();
      eventsAbort = null;
      eventsLoading = false;
    }
  }

  function commitFilters(next, { reset = false, overview: refreshOverview = true } = {}) {
    cancelSearchTimer();
    view = "audit";
    pendingExpandId = null;
    const base = reset ? { ...DEFAULT_FILTERS } : { ...filters };
    filters = { ...base, ...next };
    if (filters.database && databases !== null) {
      const available = databases
        .filter((db) => (filters.instance ? db.instance_id === filters.instance : true))
        .map((db) => db.database_name);
      if (!available.includes(filters.database)) filters.database = "";
    }
    page = 1;
    collapseDetail();
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    if (refreshOverview) loadOverview();
    if (instances === null || databases === null) loadOptions();
  }

  function applyFilterChange(key, value) {
    const affectsOverview =
      key === "range" || key === "from" || key === "to" || key === "instance" || key === "database";
    commitFilters({ [key]: value }, { overview: affectsOverview });
  }

  function onFilterChange(key, value) {
    if (key === "q") return;
    applyFilterChange(key, value);
  }

  function onToggleCategory(category) {
    const next = category === "all" ? "" : filters.category === category ? "" : category;
    applyFilterChange("category", next);
  }

  function onSearchInput(value) {
    filters.q = value;
    page = 1;
    cancelSearchTimer();
    searchTimer = setTimeout(() => {
      searchTimer = null;
      clearError();
      writeUrl();
      loadEvents({ clear: true });
    }, 280);
  }

  function onSearchSubmit() {
    cancelSearchTimer();
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function clearAllFilters({ focusSearch = false } = {}) {
    cancelSearchTimer();
    view = "audit";
    filters = { ...DEFAULT_FILTERS };
    page = 1;
    collapseDetail();
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    loadOverview();
    if (instances === null || databases === null) loadOptions();
    if (focusSearch) {
      tick().then(() => {
        searchEl?.focus();
        searchEl?.select();
      });
    }
  }

  function showQuickFilter(patch) {
    commitFilters(patch, { reset: true });
  }

  function setPage(nextPage) {
    if (nextPage < 1 || nextPage === page) return;
    if (events && nextPage > totalPages) return;
    cancelSearchTimer();
    page = nextPage;
    collapseDetail();
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function navigate(nextView) {
    if (view === nextView) return;
    cancelSearchTimer();
    view = nextView;
    filters = {
      ...DEFAULT_FILTERS,
      ...(nextView === "dashboard" || nextView === "noise" ? { range: "24h" } : {}),
    };
    page = 1;
    serverPanel = null;
    scriptsFor = null;
    instanceNotice = "";
    ruleFormOpen = false;
    collapseDetail();
    abortIfNotNeeded();
    clearError();
    writeUrl();
    loadOverview();
    if (instances === null || databases === null) loadOptions();
    if (nextView === "agents" && agentRows === null) loadAgents();
    if (nextView === "dashboard") loadDashboard({ clear: true });
    if (nextView === "audit") loadEvents({ clear: true });
  }

  function drillTo(instanceId, databaseName = "") {
    cancelSearchTimer();
    view = "audit";
    filters = { ...DEFAULT_FILTERS, instance: instanceId || "", database: databaseName || "" };
    page = 1;
    collapseDetail();
    clearError();
    writeUrl();
    loadOverview();
    loadEvents({ clear: true });
    if (instances === null || databases === null) loadOptions();
  }

  function handlePopState() {
    const next = parseUrlState(window.location.search);
    cancelSearchTimer();
    view = next.view;
    filters = { ...next.filters };
    page = next.page;
    serverPanel = null;
    scriptsFor = null;
    ruleFormOpen = false;
    collapseDetail();
    abortIfNotNeeded();
    clearError();
    loadOverview();
    if (instances === null || databases === null) loadOptions();
    if (view === "dashboard") loadDashboard({ clear: true });
    if (view === "audit") loadEvents({ clear: true });
    else if (view === "agents" && agentRows === null) loadAgents();
  }

  function retryError() {
    const retry = errorState.retry;
    clearError();
    if (typeof retry === "function") retry();
    else refreshAll();
  }

  async function focusRow(id = selectedId) {
    await tick();
    if (view !== "audit" || !id) return;
    const rows = document.querySelectorAll("tr.event-row");
    for (const row of rows) {
      if (row.dataset.row === id) {
        row.focus();
        return;
      }
    }
  }

  function focusPaletteButton() {
    tick().then(() => paletteButtonEl?.focus());
  }

  function moveSelection(direction) {
    if (view !== "audit" || !events || events.items.length === 0) return;
    const items = events.items;
    const current = items.findIndex((item) => item.id === selectedId);
    const nextIndex = current === -1 ? 0 : Math.max(0, Math.min(items.length - 1, current + direction));
    const next = items[nextIndex];
    if (!next) return;
    selectedId = next.id;
    if (expandedId) collapseDetail();
    focusRow(next.id);
  }

  function toggleExpand(id = selectedId) {
    if (view !== "audit" || !id) return;
    if (expandedId === id) {
      collapseDetail();
    } else {
      expandedId = id;
      detail = null;
      detailError = "";
      loadDetail(id);
    }
    focusRow(id);
  }

  function activateRow(item) {
    if (!item || view !== "audit") return;
    if (selectedId === item.id) {
      toggleExpand(item.id);
    } else {
      selectedId = item.id;
      expandedId = item.id;
      detail = null;
      detailError = "";
      loadDetail(item.id);
      focusRow(item.id);
    }
  }

  async function focusSearch() {
    if (view !== "audit") navigate("audit");
    await tick();
    searchEl?.focus();
    searchEl?.select();
  }

  function openPalette() {
    if (paletteOpen) return;
    paletteReturnFocus = typeof document !== "undefined" ? document.activeElement : null;
    paletteOpen = true;
  }

  function closePalette({ restoreFocus = true } = {}) {
    if (!paletteOpen) return;
    paletteOpen = false;
    const target = restoreFocus ? paletteReturnFocus : null;
    paletteReturnFocus = null;
    tick().then(() => {
      if (target && document.contains(target) && typeof target.focus === "function") {
        target.focus();
      } else {
        paletteButtonEl?.focus();
      }
    });
  }

  async function runPaletteCommand(cmd) {
    paletteOpen = false;
    paletteReturnFocus = null;
    await tick();
    cmd.run();
  }

  function toggleAutoRefresh() {
    autoRefresh = !autoRefresh;
    if (autoRefresh) refreshAll();
  }

  function onAutoRefreshChange(checked) {
    autoRefresh = checked;
    if (checked) refreshAll();
  }

  function handleGlobalKeydown(event) {
    if (paletteOpen || event.defaultPrevented) return;
    const mod = event.ctrlKey || event.metaKey;
    if (mod && (event.key === "k" || event.key === "K")) {
      event.preventDefault();
      openPalette();
      return;
    }
    if (mod || event.altKey) return;

    const target = event.target;
    const tag = target && target.tagName ? target.tagName : "";
    const isField =
      tag === "INPUT" ||
      tag === "TEXTAREA" ||
      tag === "SELECT" ||
      (target && target.isContentEditable);

    if (event.key === "/" && !isField) {
      event.preventDefault();
      focusSearch();
      return;
    }
    if (isField) return;

    const viewByDigit = NAV_ITEMS[Number(event.key) - 1];
    if (viewByDigit && /^[1-9]$/.test(event.key)) {
      event.preventDefault();
      navigate(viewByDigit.id);
      return;
    }
    if (event.key === "n" && view === "instances" && !serverPanel) {
      event.preventDefault();
      openAddServer();
      return;
    }
    if (event.key === "e" && view === "instances" && !serverPanel && selectedInstance) {
      event.preventDefault();
      openEditServer();
      return;
    }

    if (event.key === "j" || event.key === "ArrowDown") {
      if (view !== "audit") return;
      event.preventDefault();
      moveSelection(1);
      return;
    }
    if (event.key === "k" || event.key === "ArrowUp") {
      if (view !== "audit") return;
      event.preventDefault();
      moveSelection(-1);
      return;
    }
    if (event.key === "Enter") {
      if (tag === "BUTTON" || tag === "A") return;
      if (view !== "audit") return;
      event.preventDefault();
      toggleExpand();
      return;
    }
    if (event.key === " " && target?.closest?.("tr.event-row")) {
      event.preventDefault();
      if (view === "audit") toggleExpand();
      return;
    }
    if (event.key === "Escape") {
      if (view === "audit" && expandedId) {
        event.preventDefault();
        const id = selectedId;
        collapseDetail();
        focusRow(id);
      }
    }
  }

  onMount(() => {
    loadOverview();
    loadOptions();
    loadAgents();
    if (view === "dashboard") loadDashboard({ clear: true });
    if (view === "audit") loadEvents({ clear: true });

    const ticker = setInterval(() => {
      nowMs = Date.now();
    }, 1000);
    const autoTimer = setInterval(() => {
      if (autoRefresh) refreshAll();
    }, AUTO_REFRESH_MS);

    window.addEventListener("popstate", handlePopState);
    window.addEventListener("keydown", handleGlobalKeydown);

    return () => {
      clearInterval(ticker);
      clearInterval(autoTimer);
      cancelSearchTimer();
      window.removeEventListener("popstate", handlePopState);
      window.removeEventListener("keydown", handleGlobalKeydown);
      eventsAbort?.abort();
      dashboardAbort?.abort();
      overviewAbort?.abort();
      optionsAbort?.abort();
      agentsAbort?.abort();
      detailAbort?.abort();
    };
  });
</script>

<div class="app">
  <header class="topbar">
    <div class="brand">
      <img class="brand-mark" src="/favicon.svg" alt="" aria-hidden="true" width="18" height="18" />
      <span class="brand-name">sqlaudit</span>
      <span class="brand-path">{brandPath}</span>
    </div>
    <NavPanel {view} onNavigate={navigate} />
    <Overview
      {instances}
      {databases}
      agents={agentRows}
      {overview}
      {filters}
      now={nowMs}
    />
    <div class="top-right">
      <span class="freshness" class:stale class:bad={mainError} title={freshnessText}>
        {freshnessText}
      </span>
      <label class="auto-toggle" title="Auto-refresh every 15 seconds">
        <input
          type="checkbox"
          checked={autoRefresh}
          onchange={(event) => onAutoRefreshChange(event.currentTarget.checked)}
        />
        <span>auto 15s</span>
      </label>
      <button
        type="button"
        class="mini-btn"
        onclick={() => refreshAll()}
        title="Refresh now"
      >
        ↻ refresh
      </button>
      <button
        type="button"
        class="palette-btn"
        bind:this={paletteButtonEl}
        aria-haspopup="dialog"
        aria-controls="paletteLayer"
        aria-keyshortcuts="Control+K Meta+K"
        onclick={openPalette}
      >
        <kbd>⌘K</kbd> commands
      </button>
      <button type="button" class="mini-btn" onclick={() => clearToken()} title="Clear token and sign out">
        ⏻ lock
      </button>
    </div>
  </header>

  {#if view === "audit"}
    <Filters
      {filters}
      {overview}
      {instanceOptions}
      {databaseOptions}
      {hasActiveFilters}
      bind:searchEl
      onToggleCategory={onToggleCategory}
      onSearchInput={onSearchInput}
      onSearchSubmit={onSearchSubmit}
      onFilterChange={onFilterChange}
      onClearAll={clearAllFilters}
    />
  {/if}

  <main class="main" id="main-content">
    {#if mainError}
      <div class="error-banner" role="alert">
        <span>{errorState.message}</span>
        <button type="button" class="copy-btn" onclick={retryError}>retry</button>
      </div>
    {/if}

    <div class="list-head">
      <span class="list-title">{listTitle}</span>
      {#if view === "dashboard"}
        <span class="list-hint">
          click any figure, bar or row to open the matching audit log · <b>1</b>–<b>{NAV_ITEMS.length}</b> switch views
        </span>
      {:else if view === "audit"}
        <span class="list-hint">
          {#if eventsLoading && !events}
            loading events…
          {:else if events && events.items.length === 0}
            {#if hasActiveFilters}
              no matching events · press <b>/</b> to change the filter
            {:else}
              no events yet
            {/if}
          {:else if selectedEvent && events}
            selected <b>{selectedIndex + 1}/{events.items.length}</b> ·
            <b>{selectedEvent.action}</b> · <span class="accent">⏎</span>
            {expandedId === selectedEvent.id ? "collapses" : "expands"} details
          {:else if events}
            no row selected
          {:else}
            unable to load events
          {/if}
        </span>
      {:else if view === "instances"}
        <span class="list-hint">
          click a row to open its audit log · <b>e</b> edits the selected instance
        </span>
      {:else if view === "alarms"}
        <span class="list-hint">
          <b>{alarmSummary.open ?? "—"}</b> open · <b>{alarmSummary.ack ?? "—"}</b> ack
        </span>
      {:else if view === "noise"}
        <span class="list-hint">exclude noisy values so agents stop collecting them</span>
      {:else if view === "databases"}
        <span class="list-hint">click a row to open its audit log</span>
      {:else if view === "agents"}
        <span class="list-hint">
          <b>{agentOnlineCount}</b> online · <b>{agentOfflineCount}</b> offline
        </span>
      {/if}
    </div>

    {#if view === "dashboard"}
      <section class="content">
        <Dashboard
          data={dashboard}
          loading={dashboardLoading}
          failed={dashboardFailed}
          now={nowMs}
          range={filters.range}
          instance={filters.instance}
          {instanceOptions}
          {freshnessText}
          onRange={(value) => setDashboard({ range: value })}
          onInstance={(value) => setDashboard({ instance: value })}
          onRefresh={() => refreshAll()}
          onRetry={() => {
            clearError();
            loadDashboard();
          }}
          onAudit={dashboardAudit}
          onOpenEvent={dashboardOpenEvent}
          onNavigate={navigate}
        />
      </section>
    {:else if view === "audit"}
      <section class="content" aria-busy={eventsLoading}>
        <EventsTable
          rows={events}
          loading={eventsLoading}
          now={nowMs}
          {selectedId}
          {expandedId}
          {detail}
          {detailLoading}
          {detailError}
          {hasActiveFilters}
          query={filters.q}
          onClearFilters={() => clearAllFilters({ focusSearch: true })}
          onRowActivate={activateRow}
          onRetryDetail={onRetryDetail}
        />
      </section>
      {#if events && events.total > 0}
        <div class="note pager">
          <span class="pager-info">
            rows {fmtNumber(pageStart)}–{fmtNumber(pageEnd)} of {fmtNumber(events.total)} · page {page}/{totalPages} · {events.limit || PAGE_SIZE}/page
          </span>
          <div class="pager-buttons">
            <button
              type="button"
              class="copy-btn"
              disabled={page <= 1}
              onclick={() => setPage(page - 1)}
            >
              ‹ prev
            </button>
            <button
              type="button"
              class="copy-btn"
              disabled={page >= totalPages}
              onclick={() => setPage(page + 1)}
            >
              next ›
            </button>
          </div>
        </div>
      {/if}
    {:else if view === "instances"}
      <section class="content" aria-busy={optionsLoading}>
        <div class="section-head">
          <span class="section-tools">
            <button
              type="button"
              class="copy-btn primary"
              aria-expanded={serverPanel?.mode === "add"}
              onclick={openAddServer}
            >
              + add server <kbd>n</kbd>
            </button>
          </span>
        </div>
        {#if instanceNotice}
          <p class="form-ok" role="status">{instanceNotice}</p>
        {/if}
        {#if serverPanel}
          {#key serverPanel.mode + (serverPanel.instance?.id ?? "")}
            <ServerPanel
              mode={serverPanel.mode}
              instance={serverPanel.instance ?? null}
              onClose={closeServerPanel}
              onCreated={() => loadOptions()}
              onUpdated={(inst) => {
                serverPanel = null;
                instanceNotice = "updated " + (inst.name || inst.id) + " (" + inst.id + ")";
                loadOptions();
              }}
            />
          {/key}
        {/if}
        {#if scriptsFor}
          {#key scriptsFor.id}
            <SqlScripts instance={scriptsFor} onClose={() => (scriptsFor = null)} />
          {/key}
        {/if}
        <InstancesTable
          rows={instances}
          loading={optionsLoading}
          now={nowMs}
          agents={agentRows}
          selectedId={selectedInstance?.id ?? null}
          onSelect={(id) => (selectedInstanceId = id)}
          onDrill={drillTo}
          onPrepare={(row) => (serverPanel = { mode: "prepare", instance: row })}
          onEdit={(row) => openEditServer(row)}
          onScripts={(row) => openScripts(row)}
        />
      </section>
    {:else if view === "alarms"}
      <AlarmsView
        status={filters.status}
        onStatusChange={setAlarmStatus}
        now={nowMs}
        refreshToken={alarmsTick}
        instances={instances || []}
        bind:ruleFormOpen
        bind:summary={alarmSummary}
      />
    {:else if view === "noise"}
      <NoiseView
        instances={instances || []}
        instance={filters.instance}
        range={filters.range}
        refreshToken={alarmsTick}
        onChange={setNoise}
      />
    {:else if view === "databases"}
      <section class="content" aria-busy={optionsLoading}>
        <DatabasesTable rows={databases} loading={optionsLoading} now={nowMs} onDrill={drillTo} />
      </section>
    {:else if view === "agents"}
      <section class="content" aria-busy={agentsLoading}>
        <AgentsTable
          rows={agentRows}
          loading={agentsLoading}
          now={nowMs}
          onUpdate={openAgentUpdate}
        />
      </section>
    {/if}
  </main>

  <footer class="statusbar">
    <div class="status-left" role="status" aria-live="polite">
      {#if view === "dashboard"}
        view: <b>dashboard</b> · window: <b>last {filters.range}</b> · scope:
        <b>{filters.instance || "all instances"}</b>
        · <b>{dashboard ? fmtNumber(dashboard.totals?.events || 0) : "—"}</b> events
      {:else if view === "audit"}
        view: <b>{scopeLabel}</b> · window: <b>{windowText}</b> · filters: <b>{activeFilterText}</b>
        · <b>{shownText}</b> shown · row <b>{rowText}</b>
      {:else if view === "instances"}
        view: <b>instances</b> · <b>{instances ? instances.length : "—"}</b> registered · agents
        <b>{agentOnlineCount}</b> online
      {:else if view === "databases"}
        view: <b>databases</b> · <b>{databases ? databases.length : "—"}</b> rows · agents
        <b>{agentOnlineCount}</b> online
      {:else if view === "agents"}
        view: <b>agents</b> · <b>{agentRows ? agentRows.length : "—"}</b> registered · <b
          >{agentOnlineCount}</b
        > online · <b>{agentOfflineCount}</b> offline
      {:else if view === "noise"}
        view: <b>noise / exclusions</b> · scope: <b>{filters.instance || "all instances"}</b> · window:
        <b>last {filters.range}</b>
      {:else if view === "alarms"}
        view: <b>alarms</b> · <b>{alarmSummary.open ?? "—"}</b> open · <b>{alarmSummary.ack ?? "—"}</b>
        ack · <b>{alarmSummary.rules ?? "—"}</b> rules
      {/if}
      {#if overview?.version}
        <span class="cp-version"> · control plane v{overview.version}</span>
      {/if}
    </div>
    <div class="status-right" aria-label="Keyboard shortcuts">
      <kbd>1</kbd>–<kbd>{NAV_ITEMS.length}</kbd> views · <kbd>j</kbd>/<kbd>k</kbd> move · <kbd>⏎</kbd> expand · <kbd>/</kbd> filter · <kbd>⌘K</kbd> palette
    </div>
  </footer>

  {#if paletteOpen}
    <CommandPalette
      commands={paletteCommands}
      onClose={() => closePalette()}
      onRun={runPaletteCommand}
    />
  {/if}
</div>
