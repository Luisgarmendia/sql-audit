<script>
  import { onMount, tick } from "svelte";
  import { apiJSON } from "./lib/api.js";
  import {
    AUTO_REFRESH_MS,
    PAGE_SIZE,
    RANGES,
    categoryLabel,
  } from "./lib/constants.js";
  import { clearError, errorState, reportError } from "./lib/errors.svelte.js";
  import { trapTabKey } from "./lib/focus.js";
  import { fmtNumber, fmtRelative, rangeFrom } from "./lib/format.js";
  import { buildQuery, parseUrlState } from "./lib/url.js";
  import AgentsTable from "./lib/AgentsTable.svelte";
  import DatabasesTable from "./lib/DatabasesTable.svelte";
  import EventDrawer from "./lib/EventDrawer.svelte";
  import EventsTable from "./lib/EventsTable.svelte";
  import Filters from "./lib/Filters.svelte";
  import InstancesTable from "./lib/InstancesTable.svelte";
  import NavPanel from "./lib/NavPanel.svelte";
  import Overview from "./lib/Overview.svelte";

  const PAGE_TITLES = {
    audit: "Audit log",
    instances: "Instances",
    databases: "Databases",
    agents: "Agents",
  };

  const initial = parseUrlState(typeof window !== "undefined" ? window.location.search : "");

  let view = $state(initial.view);
  let filters = $state({ ...initial.filters });
  let page = $state(initial.page);

  let overview = $state(null);
  let overviewLoading = $state(true);
  let instances = $state(null);
  let databases = $state(null);
  let optionsLoading = $state(true);
  let events = $state(null);
  let eventsLoading = $state(initial.view === "audit");
  let agentRows = $state(null);
  let agentsLoading = $state(initial.view === "agents");

  let lastUpdatedAt = $state(null);
  let nowMs = $state(Date.now());
  let autoRefresh = $state(true);
  let mobileNavOpen = $state(false);
  let filtersOpen = $state(false);
  let drawerEventId = $state(null);
  let drawerDetail = $state(null);
  let drawerLoading = $state(false);

  let menuButtonEl = $state();
  let navDrawerEl = $state();
  let navCloseEl = $state();

  let searchTimer = null;
  let drawerTriggerEl = null;

  let eventsSeq = 0;
  let eventsAbort = null;
  let overviewSeq = 0;
  let overviewAbort = null;
  let optionsSeq = 0;
  let optionsAbort = null;
  let agentsSeq = 0;
  let agentsAbort = null;
  let detailSeq = 0;
  let detailAbort = null;

  let pageTitle = $derived(PAGE_TITLES[view] || "Audit log");

  let instanceName = $derived.by(() => {
    if (!filters.instance) return "";
    const match = (instances || []).find((inst) => inst.id === filters.instance);
    if (match && match.name) return match.name;
    return filters.instance;
  });

  let scopeSubtitle = $derived.by(() => {
    if (!filters.instance && !filters.database) return "All instances";
    const parts = [];
    parts.push(instanceName || "All instances");
    if (filters.database) parts.push(filters.database);
    return parts.join(" · ");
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

  let activeChips = $derived.by(() => {
    const chips = [];
    if (filters.q.trim()) chips.push({ key: "q", label: "Search: " + filters.q });
    if (filters.range !== "all") chips.push({ key: "range", label: rangeLabel });
    if (filters.instance) {
      chips.push({ key: "instance", label: "Instance: " + (instanceName || filters.instance) });
    }
    if (filters.database) chips.push({ key: "database", label: "Database: " + filters.database });
    if (filters.category) {
      chips.push({ key: "category", label: "Category: " + categoryLabel(filters.category) });
    }
    if (filters.outcome !== "any") {
      chips.push({
        key: "outcome",
        label: "Outcome: " + (filters.outcome === "success" ? "Success" : "Failed"),
      });
    }
    return chips;
  });

  let activeCount = $derived(activeChips.length);
  let hasActiveFilters = $derived(activeCount > 0);

  let busy = $derived(eventsLoading || overviewLoading || optionsLoading || agentsLoading);
  let mainError = $derived(Boolean(errorState.message) && errorState.source !== "detail");
  let stale = $derived(
    mainError ||
      (autoRefresh &&
        lastUpdatedAt !== null &&
        nowMs - lastUpdatedAt > AUTO_REFRESH_MS * 2 + 5000)
  );

  let freshnessText = $derived.by(() => {
    if (lastUpdatedAt === null) {
      if (mainError) return "Unavailable";
      return busy ? "Loading…" : "Not updated yet";
    }
    const updated = "Updated " + fmtRelative(new Date(lastUpdatedAt).toISOString(), nowMs);
    return stale ? "Stale · " + updated : updated;
  });

  let connectionLabel = $derived(
    mainError
      ? "Connection issue"
      : stale
        ? "Data stale"
        : lastUpdatedAt === null
          ? busy
            ? "Connecting…"
            : "Not connected"
          : "Connected"
  );
  let connectionTone = $derived(
    mainError ? "bad" : stale ? "warn" : lastUpdatedAt !== null ? "ok" : "idle"
  );

  let metaLeft = $derived.by(() => {
    if (!events) return eventsLoading ? "Loading events…" : "No events loaded";
    const limit = events.limit || PAGE_SIZE;
    if (events.total === 0) return "Showing 0–0 of 0 events";
    const start = (page - 1) * limit + 1;
    const end = Math.min(page * limit, events.total);
    return (
      "Showing " +
      fmtNumber(start) +
      "–" +
      fmtNumber(end) +
      " of " +
      fmtNumber(events.total) +
      " events"
    );
  });

  let totalPages = $derived(
    events ? Math.max(1, Math.ceil((events.total || 0) / (events.limit || PAGE_SIZE))) : 1
  );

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

  function resetFilters(patch = {}) {
    filters.q = patch.q ?? "";
    filters.range = patch.range ?? "all";
    filters.instance = patch.instance ?? "";
    filters.database = patch.database ?? "";
    filters.category = patch.category ?? "";
    filters.outcome = patch.outcome ?? "any";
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
    const from = rangeFrom(filters.range);
    if (from) params.set("from", from);
    params.set("limit", String(PAGE_SIZE));
    params.set("offset", String((page - 1) * PAGE_SIZE));
    const qs = params.toString();
    return "/api/events" + (qs ? "?" + qs : "");
  }

  function overviewQuery() {
    const params = new URLSearchParams();
    if (filters.instance) params.set("instance", filters.instance);
    if (filters.database) params.set("database", filters.database);
    const from = rangeFrom(filters.range);
    if (from) params.set("from", from);
    const qs = params.toString();
    return "/api/overview" + (qs ? "?" + qs : "");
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
        loadEvents({ clear });
        return;
      }
      events = data;
      eventsLoading = false;
      lastUpdatedAt = Date.now();
    } catch (err) {
      if (seq !== eventsSeq || err?.name === "AbortError") return;
      eventsLoading = false;
      reportError("Failed to load events", err, { retry: () => refreshAll() });
    }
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
    loadOverview();
    if (view === "audit") {
      loadOptions();
      loadEvents({ clear: false });
    } else if (view === "instances" || view === "databases") {
      loadOptions();
    } else if (view === "agents") {
      loadAgents();
    }
  }

  function abortIfNotNeeded() {
    if (view !== "audit") {
      eventsSeq++;
      eventsAbort?.abort();
      eventsAbort = null;
      eventsLoading = false;
    }
    if (view !== "agents") {
      agentsSeq++;
      agentsAbort?.abort();
      agentsAbort = null;
      agentsLoading = false;
    }
  }

  async function loadDetail(id) {
    const seq = ++detailSeq;
    detailAbort?.abort();
    const controller = new AbortController();
    detailAbort = controller;
    drawerLoading = true;
    clearError("detail");
    try {
      const data = await apiJSON("/api/events/" + encodeURIComponent(id), {
        signal: controller.signal,
      });
      if (seq !== detailSeq || drawerEventId !== id) return;
      drawerDetail = data;
      drawerLoading = false;
    } catch (err) {
      if (seq !== detailSeq || err?.name === "AbortError") return;
      drawerLoading = false;
      reportError("Failed to load event details", err, {
        source: "detail",
        retry: () => loadDetail(id),
      });
    }
  }

  function openEvent(event, triggerEl) {
    if (!event) return;
    drawerTriggerEl = triggerEl || null;
    drawerEventId = event.id;
    drawerDetail = null;
    drawerLoading = true;
    clearError("detail");
    loadDetail(event.id);
  }

  function closeDrawer({ restoreFocus = true } = {}) {
    if (drawerEventId === null) return;
    detailSeq++;
    detailAbort?.abort();
    detailAbort = null;
    drawerEventId = null;
    drawerDetail = null;
    drawerLoading = false;
    clearError("detail");
    const trigger = drawerTriggerEl;
    drawerTriggerEl = null;
    if (restoreFocus && trigger) {
      tick().then(() => {
        if (document.contains(trigger)) trigger.focus();
      });
    }
  }

  function retryError() {
    const retry = errorState.retry;
    clearError();
    if (typeof retry === "function") retry();
    else refreshAll();
  }

  function onFilterChange(key, value) {
    if (key === "q") return;
    cancelSearchTimer();
    if (key === "instance") {
      filters.instance = value;
      if (filters.database && databases !== null) {
        const available = databases
          .filter((db) => (value ? db.instance_id === value : true))
          .map((db) => db.database_name);
        if (!available.includes(filters.database)) filters.database = "";
      }
    } else if (key === "database") {
      filters.database = value;
    } else if (key === "category") {
      filters.category = value;
    } else if (key === "outcome") {
      filters.outcome = value;
    } else if (key === "range") {
      filters.range = value;
    }
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    if (key === "range" || key === "instance" || key === "database") loadOverview();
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

  function onRemoveFilter(key) {
    cancelSearchTimer();
    if (key === "q") filters.q = "";
    else if (key === "range") filters.range = "all";
    else if (key === "instance") filters.instance = "";
    else if (key === "database") filters.database = "";
    else if (key === "category") filters.category = "";
    else if (key === "outcome") filters.outcome = "any";
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    if (key === "range" || key === "instance" || key === "database") loadOverview();
  }

  function clearAllFilters() {
    cancelSearchTimer();
    resetFilters();
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    loadOverview();
  }

  function setPage(nextPage) {
    if (nextPage < 1 || nextPage === page) return;
    if (events && nextPage > totalPages) return;
    cancelSearchTimer();
    page = nextPage;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function navigate(nextView) {
    if (view === nextView) {
      closeMobileNav();
      return;
    }
    cancelSearchTimer();
    view = nextView;
    resetFilters();
    page = 1;
    filtersOpen = false;
    closeMobileNav();
    closeDrawer({ restoreFocus: false });
    abortIfNotNeeded();
    clearError();
    writeUrl();
    loadOverview();
    if (nextView === "audit") {
      loadOptions();
      loadEvents({ clear: true });
    } else if (nextView === "agents") {
      loadAgents();
    } else {
      loadOptions();
    }
  }

  function drillTo(instanceId, databaseName = "") {
    cancelSearchTimer();
    view = "audit";
    resetFilters({ instance: instanceId || "", database: databaseName || "" });
    page = 1;
    filtersOpen = false;
    closeMobileNav();
    closeDrawer({ restoreFocus: false });
    abortIfNotNeeded();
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
    filters.q = next.filters.q;
    filters.range = next.filters.range;
    filters.instance = next.filters.instance;
    filters.database = next.filters.database;
    filters.category = next.filters.category;
    filters.outcome = next.filters.outcome;
    page = next.page;
    filtersOpen = false;
    closeMobileNav({ restoreFocus: false });
    closeDrawer({ restoreFocus: false });
    abortIfNotNeeded();
    clearError();
    loadOverview();
    if (view === "audit") {
      if (instances === null || databases === null) loadOptions();
      loadEvents({ clear: true });
    } else if (view === "agents") {
      loadAgents();
    } else if (instances === null || databases === null) {
      loadOptions();
    }
  }

  function handleGlobalKeydown(event) {
    if (event.key !== "Escape") return;
    if (mobileNavOpen) {
      event.preventDefault();
      closeMobileNav();
      return;
    }
    if (drawerEventId !== null) {
      event.preventDefault();
      closeDrawer();
    }
  }

  async function openMobileNav() {
    mobileNavOpen = true;
    await tick();
    navCloseEl?.focus();
  }

  function closeMobileNav({ restoreFocus = true } = {}) {
    if (!mobileNavOpen) return;
    mobileNavOpen = false;
    if (restoreFocus) {
      const button = menuButtonEl;
      tick().then(() => button?.focus());
    }
  }

  function onNavSelect(nextView) {
    closeMobileNav();
    navigate(nextView);
  }

  function onAutoRefreshChange(checked) {
    autoRefresh = checked;
    if (checked) refreshAll();
  }

  $effect(() => {
    if (typeof document === "undefined") return;
    const locked = mobileNavOpen || drawerEventId !== null;
    document.body.classList.toggle("overlay-open", locked);
    return () => {
      document.body.classList.remove("overlay-open");
    };
  });

  onMount(() => {
    loadOverview();
    loadOptions();
    if (view === "audit") loadEvents({ clear: true });
    else if (view === "agents") loadAgents();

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
      overviewAbort?.abort();
      optionsAbort?.abort();
      agentsAbort?.abort();
      detailAbort?.abort();
    };
  });
</script>

<div class="app">
  <aside class="sidebar" aria-label="Sidebar">
    <NavPanel
      {view}
      onNavigate={onNavSelect}
      {connectionLabel}
      {connectionTone}
      {autoRefresh}
      {freshnessText}
    />
  </aside>

  <header class="mobile-bar">
    <button
      type="button"
      class="icon-btn menu-btn"
      bind:this={menuButtonEl}
      aria-label="Open navigation"
      aria-expanded={mobileNavOpen}
      aria-controls="mobile-nav"
      onclick={openMobileNav}
    >
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true">
        <path d="M3 5h14M3 10h14M3 15h14" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
      </svg>
    </button>
    <div class="mobile-brand">
      <span class="brand-mark" aria-hidden="true">SQL</span>
      <span class="brand-title">SQL Audit</span>
    </div>
  </header>

  <main class="main" id="main-content">
    <header class="topbar">
      <div class="page-heading">
        <h1>{pageTitle}</h1>
        <p class="scope-subtitle">{scopeSubtitle}</p>
      </div>
      <div class="topbar-actions">
        <span class="freshness" class:stale>{freshnessText}</span>
        <button type="button" class="btn refresh-btn" onclick={() => refreshAll()} title="Refresh now">
          <svg class="refresh-icon" class:spinning={busy} viewBox="0 0 20 20" width="14" height="14" aria-hidden="true">
            <path d="M16 10a6 6 0 1 1-1.8-4.3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            <path d="M16 3.5V6h-2.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <span>Refresh</span>
        </button>
        <label class="toggle" title="Auto-refresh every 15 seconds">
          <input
            type="checkbox"
            class="toggle-input"
            checked={autoRefresh}
            onchange={(event) => onAutoRefreshChange(event.currentTarget.checked)}
          />
          <span class="toggle-track" aria-hidden="true">
            <span class="toggle-thumb"></span>
          </span>
          <span class="toggle-label">Auto 15s</span>
        </label>
      </div>
    </header>

    <Overview {overview} now={nowMs} loading={overviewLoading} />

    {#if mainError}
      <div class="error-banner" role="alert">
        <span>{errorState.message}</span>
        <button type="button" class="btn btn-small" onclick={retryError}>Retry</button>
      </div>
    {/if}

    {#if view === "audit"}
      <Filters
        {filters}
        {instanceOptions}
        {databaseOptions}
        {activeChips}
        {activeCount}
        open={filtersOpen}
        onToggle={() => (filtersOpen = !filtersOpen)}
        onSearchInput={onSearchInput}
        onSearchSubmit={onSearchSubmit}
        onFilterChange={onFilterChange}
        onRemoveFilter={onRemoveFilter}
        onClearAll={clearAllFilters}
      />

      <div class="table-meta" aria-live="polite">
        <span>{metaLeft}</span>
        <span class="muted">Newest first</span>
      </div>

      <section class="content" aria-busy={eventsLoading}>
        <EventsTable
          rows={events}
          loading={eventsLoading}
          now={nowMs}
          selectedId={drawerEventId}
          onOpen={openEvent}
          {hasActiveFilters}
          query={filters.q}
          onClearFilters={clearAllFilters}
        />
      </section>

      {#if events && events.total > 0}
        <nav class="pagination" aria-label="Pagination">
          <span class="page-info">Page {page} of {totalPages} · 50 per page</span>
          <div class="page-buttons">
            <button
              type="button"
              class="btn btn-small"
              disabled={page <= 1}
              onclick={() => setPage(page - 1)}
            >
              Prev
            </button>
            <button
              type="button"
              class="btn btn-small"
              disabled={page >= totalPages}
              onclick={() => setPage(page + 1)}
            >
              Next
            </button>
          </div>
        </nav>
      {/if}
    {:else if view === "instances"}
      <section class="content" aria-busy={optionsLoading}>
        <InstancesTable rows={instances} loading={optionsLoading} now={nowMs} onDrill={drillTo} />
      </section>
    {:else if view === "databases"}
      <section class="content" aria-busy={optionsLoading}>
        <DatabasesTable rows={databases} loading={optionsLoading} now={nowMs} onDrill={drillTo} />
      </section>
    {:else if view === "agents"}
      <section class="content" aria-busy={agentsLoading}>
        <AgentsTable rows={agentRows} loading={agentsLoading} now={nowMs} />
      </section>
    {/if}
  </main>

  {#if mobileNavOpen}
    <button
      type="button"
      class="nav-scrim"
      aria-label="Close navigation"
      tabindex="-1"
      onclick={() => closeMobileNav()}
    ></button>
    <div
      id="mobile-nav"
      class="nav-drawer"
      role="dialog"
      aria-modal="true"
      aria-label="Navigation"
      tabindex="-1"
      bind:this={navDrawerEl}
      onkeydown={(event) => trapTabKey(event, navDrawerEl)}
    >
      <div class="nav-drawer-head">
        <span class="nav-drawer-title">Navigation</span>
        <button
          type="button"
          class="icon-btn"
          bind:this={navCloseEl}
          aria-label="Close navigation"
          onclick={() => closeMobileNav()}
        >
          <span aria-hidden="true">×</span>
        </button>
      </div>
      <NavPanel
        {view}
        onNavigate={onNavSelect}
        {connectionLabel}
        {connectionTone}
        {autoRefresh}
        {freshnessText}
      />
    </div>
  {/if}

  {#if drawerEventId !== null}
    <EventDrawer
      event={drawerDetail}
      loading={drawerLoading}
      errorMessage={errorState.source === "detail" ? errorState.message : ""}
      now={nowMs}
      onRetry={retryError}
      onClose={() => closeDrawer()}
    />
  {/if}
</div>
