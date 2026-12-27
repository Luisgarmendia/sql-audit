<script>
  import { onMount, tick } from "svelte";
  import { apiJSON, signOut } from "./lib/api.js";
  import { auth, isViewer, setIdentity } from "./lib/auth.svelte.js";
  import { AUTO_REFRESH_MS, LIVE_REFRESH_MS, NAV_ITEMS, PAGE_SIZE, RANGES } from "./lib/constants.js";
  import { connectRealtime, disconnectRealtime, realtime } from "./lib/eventStream.svelte.js";
  import {
    createRefreshScheduler,
    invalidationForEvent,
    mergeToast,
    nextToastExpiry,
    pruneToasts,
    toastForEvent,
  } from "./lib/realtime.js";
  import LiveStatus from "./lib/LiveStatus.svelte";
  import ToastCenter from "./lib/ToastCenter.svelte";
  import { clearError, errorState, reportError } from "./lib/errors.svelte.js";
  import { displayZone, fmtDateTime, fmtExact, fmtNumber, fmtRelative, fmtUtc, rangeBounds } from "./lib/format.js";
  import { locale, setLocale, t } from "./lib/i18n.svelte.js";
  import { loadPlatformZone } from "./lib/platformZone.svelte.js";
  import { toggleTheme } from "./lib/theme.svelte.js";
  import { agentsHealthBadge } from "./lib/agentHealth.js";
  import { consultEventsBase, consultSessionPath, isSessionGone } from "./lib/archive.js";
  import { buildAuditEventsPath, findEventById, findEventWithParent, parseScanCapped } from "./lib/auditGroups.js";
  import ArchivedBanner from "./lib/ArchivedBanner.svelte";
  import { checkUpdate } from "./lib/updateState.svelte.js";
  import {
    isDrawerWidth,
    isSidebarToggleKey,
    readSidebarCollapsed,
    viewScope,
    writeSidebarCollapsed,
  } from "./lib/nav.js";
  import { settingsHash } from "./lib/settingsNav.js";
  import Icon from "./lib/icons/Icon.svelte";
  import { buildQuery, DEFAULT_FILTERS, parseUrlState } from "./lib/url.js";
  import { attentionModel } from "./lib/attention.js";
  import {
    integrityInstanceOptions,
    integrityKnownIds,
    integrityShortcut,
    integrityTargetId,
    missingHoursForInstance,
    resolveIntegrityInstance,
    sealsSummaryState,
  } from "./lib/integrity.js";
  import AgentsTable from "./lib/AgentsTable.svelte";
  import AlarmsView from "./lib/AlarmsView.svelte";
  import Dashboard from "./lib/Dashboard.svelte";
  import ServerPanel from "./lib/ServerPanel.svelte";
  import CommandPalette from "./lib/CommandPalette.svelte";
  import DatabasesView from "./lib/DatabasesView.svelte";
  import EventsTable from "./lib/EventsTable.svelte";
  import EvidenceDialog from "./lib/EvidenceDialog.svelte";
  import { openEditors } from "./lib/exclusionRule.js";
  import Filters from "./lib/Filters.svelte";
  import CertPanel from "./lib/CertPanel.svelte";
  import IntegrityPanel from "./lib/IntegrityPanel.svelte";
  import InstancesTable from "./lib/InstancesTable.svelte";
  import LogsView from "./lib/LogsView.svelte";
  import NavPanel from "./lib/NavPanel.svelte";
  import NoiseView from "./lib/NoiseView.svelte";
  import ReportsView from "./lib/ReportsView.svelte";
  import TimelineView from "./lib/TimelineView.svelte";
  import SqlScripts from "./lib/SqlScripts.svelte";
  import SettingsView from "./lib/SettingsView.svelte";
  import ZoneSettings from "./lib/ZoneSettings.svelte";
  import Overview from "./lib/Overview.svelte";
  import UserMenu from "./lib/UserMenu.svelte";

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
  let databasesCount = $state(null);
  let optionsLoading = $state(true);
  let events = $state(null);
  let eventsLoading = $state(initial.view === "audit");
  let groupedView = $state(true);
  let expandedGroups = $state({});
  let agentRows = $state(null);
  let agentsInstanceFilter = $state(""); // Agents view filtered by instance (from the dashboard health card)
  let healthIssues = $derived(agentsHealthBadge(overview));
  let agentsLoading = $state(true);

  let serverPanel = $state(null); // null | { mode: "add" } | { mode: "prepare", instance } | { mode: "edit", instance }
  let instanceNotice = $state("");
  let selectedInstanceId = $state(null);
  let ruleFormOpen = $state(false);
  let certPanel = $state(null); // { mode: "revoke" | "certs", instance }
  let integrityPanel = $state(null);
  let integritySelectEl = $state(null);
  let integritySeals = $state(null); // { instanceId, rows } reported by the panel
  let scriptsFor = $state(null); // instance whose SQL scripts panel is open
  let scriptsInitial = $state(""); // script preselected in that panel
  let alarmsTick = $state(0);
  let alarmSummary = $state({ open: null, ack: null, rules: null });
  let openIncidents = $state(null); // sidebar badge: open (not acknowledged) incidents
  let incidentId = $state(initial.incident);
  let incidentsSeq = 0;

  let lastUpdatedAt = $state(null);
  let nowMs = $state(Date.now());
  let autoRefresh = $state(true);
  let sseLive = $derived(realtime.status === "connected");
  let toasts = $state([]);

  let selectedId = $state(null);
  let expandedId = $state(null);
  let detail = $state(null);
  let detailLoading = $state(false);
  let detailError = $state("");

  let paletteOpen = $state(false);
  let evidenceOpen = $state(false);
  let paletteReturnFocus = null;
  let searchEl = $state();
  let paletteButtonEl = $state();
  let menuButtonEl = $state();

  let sidebarCollapsed = $state(
    typeof localStorage !== "undefined" ? readSidebarCollapsed(localStorage) : false
  );
  let narrow = $state(typeof window !== "undefined" ? isDrawerWidth(window.innerWidth) : false);
  let drawerOpen = $state(false);

  let searchTimer = null;
  let labelTimer = null;
  let statementTimer = null;
  let toastTimer = null;
  let lastAutoRefreshAt = 0;
  const refreshScheduler = createRefreshScheduler({ delayMs: 300 });

  // Archived audit log: bound to a consult session (null = live data).
  let archiveSession = $state(null);
  let archiveNotice = $state("");
  let archiveExiting = $state(false);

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
        nowMs - lastUpdatedAt > (sseLive ? LIVE_REFRESH_MS * 2 : AUTO_REFRESH_MS * 2) + 5000)
  );

  let freshnessText = $derived.by(() => {
    if (lastUpdatedAt === null) {
      if (mainError) return t("app.unavailable");
      return busy ? t("app.loading") : t("app.notUpdated");
    }
    const updated = t("app.updated", {
      rel: fmtRelative(new Date(lastUpdatedAt).toISOString(), nowMs),
    });
    return stale ? t("app.stale", { updated }) : updated;
  });

  let freshnessTitle = $derived(
    lastUpdatedAt === null
      ? freshnessText
      : freshnessText + " · " + fmtExact(new Date(lastUpdatedAt).toISOString())
  );

  // Zone named once per view; reports name their own, which the URL may change.
  let zoneLabel = $derived(displayZone());

  let viewTitle = $derived(t("nav." + view) + " · " + viewScope(view, filters));

  let connection = $derived(
    mainError ? "bad" : lastUpdatedAt === null ? "wait" : stale ? "warn" : "ok"
  );
  let connectionText = $derived(
    t(
      connection === "bad"
        ? "statusbar.disconnected"
        : connection === "wait"
          ? "statusbar.connecting"
          : "statusbar.connected"
    )
  );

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

  let integrityOptions = $derived.by(() =>
    integrityInstanceOptions(instances || [], agentRows || [], filters.instance)
  );
  let integrityInstanceId = $derived.by(() => {
    const known = integrityKnownIds(instances || [], agentRows || []);
    return resolveIntegrityInstance(filters.instance, known);
  });
  let integrityInstance = $derived.by(() => {
    const id = integrityInstanceId;
    if (!id) return null;
    const row = (instances || []).find((inst) => inst.id === id);
    return row || { id, name: id };
  });
  let integrityAttention = $derived(attentionModel(dashboard?.attention));
  let integrityMissingHours = $derived(
    integrityInstance ? missingHoursForInstance(integrityAttention, integrityInstance.id) : 0
  );
  let integritySealRows = $derived(
    integritySeals && integritySeals.instanceId === integrityInstanceId ? integritySeals.rows : null
  );
  let integritySummaryText = $derived.by(() => {
    const summary = sealsSummaryState(integritySealRows);
    if (summary.state === "none") return t("integrity.sealsNone");
    if (summary.state === "zero") return t("integrity.sealsZero");
    return t("integrity.sealsSummary", {
      count: fmtNumber(summary.count),
      last: summary.last ? fmtDateTime(summary.last, fmtUtc) : "—",
    });
  });
  let integrityMissingText = $derived(
    t("integrity.missingHours", { count: fmtNumber(integrityMissingHours) })
  );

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
    if (filters.range === "today") return t("range.today");
    const range = RANGES.find((item) => item.value === filters.range);
    return range ? t("range." + range.value) : filters.range;
  });

  let windowText = $derived.by(() => {
    if (filters.range === "custom") {
      const plain = (value) => value.replace("T", " ").replace(/\.\d+Z$/, "Z");
      const from = filters.from ? fmtDateTime(filters.from, plain) : "…";
      const to = filters.to ? fmtDateTime(filters.to, plain) : t("common.now");
      return from + " → " + to;
    }
    return rangeLabel;
  });

  let activeFilterText = $derived.by(() => {
    const parts = [];
    if (filters.category) parts.push("category=" + filters.category);
    if (filters.q.trim()) parts.push('query="' + filters.q.trim() + '"');
    if (filters.statement_q.trim()) parts.push('statement="' + filters.statement_q.trim() + '"');
    if (filters.include_batches) parts.push("include_batches=1");
    if (filters.instance) parts.push("instance=" + filters.instance);
    if (filters.database) parts.push("database=" + filters.database);
    if (filters.object) parts.push("object=" + filters.object);
    if (filters.label.trim()) parts.push("label=" + filters.label.trim());
    if (filters.outcome !== "any") parts.push("outcome=" + filters.outcome);
    return parts.length ? parts.join(", ") : t("common.none");
  });

  let hasActiveFilters = $derived(
    Boolean(filters.q.trim()) ||
      Boolean(filters.statement_q.trim()) ||
      Boolean(filters.include_batches) ||
      filters.range !== "all" ||
      Boolean(filters.instance) ||
      Boolean(filters.database) ||
      Boolean(filters.object) ||
      Boolean(filters.label.trim()) ||
      Boolean(filters.category) ||
      filters.outcome !== "any"
  );

  let listTitle = $derived.by(() => {
    if (view === "dashboard") return t("listTitle.dashboard", { range: rangeLabel });
    if (view === "audit") return t("listTitle.events", { range: rangeLabel });
    if (view === "timeline") return t("listTitle.timeline", { range: rangeLabel });
    if (view === "instances") {
      return t("listTitle.instances", { count: instances ? fmtNumber(instances.length) : "…" });
    }
    if (view === "databases") {
      const count = databasesCount ?? (databases ? databases.length : null);
      return t("listTitle.databases", { count: count === null ? "…" : fmtNumber(count) });
    }
    if (view === "agents") {
      return t("listTitle.agents", { count: agentRows ? fmtNumber(agentRows.length) : "…" });
    }
    if (view === "logs") return t("listTitle.logs");
    if (view === "alarms") return t("listTitle.alarms");
    if (view === "noise") return t("listTitle.noise", { range: filters.range });
    if (view === "reports") return t("reports.title");
    if (view === "integrity") return t("listTitle.integrity", { instance: integrityInstanceId || "—" });
    if (view === "settings") return t("listTitle.settings");
    return view;
  });

  let selectedEntry = $derived.by(() => (events && selectedId ? findEventWithParent(events.items, selectedId) : null));
  let selectedIndex = $derived(selectedEntry ? selectedEntry.topIndex : -1);
  let selectedEvent = $derived(selectedEntry ? selectedEntry.event : null);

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
        label: t("palette.switchTo", { label: t("nav." + item.id) }),
        desc: view === item.id ? t("palette.currentView") : "view=" + item.id,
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
        label: t("palette.addServer"),
        desc: t("palette.addServerDesc"),
        shortcut: "n",
        run: () => openAddServer(),
      },
      {
        id: "edit-instance",
        label: t("palette.editInstance"),
        desc: selectedInstance
          ? t("palette.editInstanceDesc", { id: selectedInstance.id })
          : t("palette.noInstance"),
        shortcut: "e",
        run: () => openEditServer(),
      },
      {
        id: "open-scripts",
        label: t("palette.openScripts"),
        desc: selectedInstance
          ? t("palette.openScriptsDesc", { id: selectedInstance.id })
          : t("palette.noInstance"),
        shortcut: "sql",
        run: () => openScripts(),
      },
      {
        id: "new-rule",
        label: t("palette.newRule"),
        desc: t("palette.newRuleDesc"),
        shortcut: "n",
        run: () => openNewRule(),
      }
    );
    cmds.push({
      id: "focus-search",
      label: t("palette.focusSearch"),
      desc: t("palette.focusSearchDesc"),
      shortcut: "/",
      run: () => {
        focusSearch();
      },
    });
    for (const range of RANGES) {
      if (range.value === "custom") continue;
      cmds.push({
        id: "range-" + range.value,
        label: t("palette.setRange", { label: t("range." + range.value) }),
        desc: t("palette.windowFilter"),
        shortcut: "range=" + range.value,
        run: () => {
          applyFilterChange("range", range.value);
          focusPaletteButton();
        },
      });
    }
    cmds.push({
      id: "clear-filters",
      label: t("palette.clearFilters"),
      desc: t("palette.showAllEvents"),
      shortcut: "all",
      run: () => {
        clearAllFilters();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "toggle-auto-refresh",
      label: t("palette.toggleAuto"),
      desc: autoRefresh
        ? t(sseLive ? "palette.autoOnLive" : "palette.autoOn")
        : t("palette.autoPaused"),
      shortcut: "auto",
      run: () => {
        toggleAutoRefresh();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "refresh",
      label: t("palette.refreshNow"),
      desc: t("palette.reloadData"),
      shortcut: "r",
      run: () => {
        refreshAll();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "show-failed",
      label: t("palette.showFailed"),
      desc: "outcome=failed",
      shortcut: "outcome=failed",
      run: () => {
        showQuickFilter({ outcome: "failed" });
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "show-login",
      label: t("palette.showLogin"),
      desc: "category=login",
      shortcut: "cat=login",
      run: () => {
        showQuickFilter({ category: "login" });
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "show-ddl",
      label: t("palette.showDdl"),
      desc: "category=ddl",
      shortcut: "cat=ddl",
      run: () => {
        showQuickFilter({ category: "ddl" });
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "language",
      label: t("palette.language"),
      desc: t("palette.languageDesc"),
      shortcut: "lang",
      run: () => {
        setLocale(locale.current === "es" ? "en" : "es");
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "theme",
      label: t("palette.theme"),
      desc: t("palette.themeDesc"),
      shortcut: "theme",
      run: () => {
        toggleTheme();
        focusPaletteButton();
      },
    });
    cmds.push({
      id: "lock",
      label: t("palette.lock"),
      desc: t("palette.lockDesc"),
      shortcut: "lock",
      run: () => signOut(),
    });
    if (view === "audit") {
      cmds.push(
        {
          id: "next-event",
          label: t("palette.nextEvent"),
          desc: t("palette.nextEventDesc"),
          shortcut: "j",
          run: () => moveSelection(1),
        },
        {
          id: "prev-event",
          label: t("palette.prevEvent"),
          desc: t("palette.prevEventDesc"),
          shortcut: "k",
          run: () => moveSelection(-1),
        },
        {
          id: "toggle-details",
          label: t("palette.toggleDetails"),
          desc: t("palette.toggleDetailsDesc"),
          shortcut: "⏎",
          run: () => toggleExpand(),
        }
      );
    }
    return cmds;
  });

  async function openAddServer() {
    if (isViewer()) return;
    if (view !== "instances") navigate("instances");
    instanceNotice = "";
    serverPanel = { mode: "add" };
  }

  function openAgentUpdate(agent) {
    if (isViewer()) return;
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
    if (isViewer()) return;
    if (!instance) return;
    if (view !== "instances") navigate("instances");
    instanceNotice = "";
    try {
      const detail = await apiJSON("/api/instances/" + encodeURIComponent(instance.id));
      if (view !== "instances") return;
      serverPanel = { mode: "edit", instance: detail };
    } catch (err) {
      reportError(t("errors.loadInstance"), err, { retry: () => openEditServer(instance) });
    }
  }

  function openCertPanel(mode, target) {
    if (isViewer()) return;
    const id = target?.instance_id || target?.id;
    if (!id) return;
    const row = (instances || []).find((inst) => inst.id === id) || { id };
    if (view !== "instances" && view !== "agents") navigate("instances");
    selectedInstanceId = id;
    serverPanel = null;
    scriptsFor = null;
    instanceNotice = "";
    certPanel = { mode, instance: row };
  }

  function openIntegrity(target) {
    const instanceId = integrityTargetId(target);
    if (view !== "integrity") {
      navigate("integrity", { instance: instanceId });
      return;
    }
    if (!instanceId || filters.instance === instanceId) return;
    filters = { ...filters, instance: instanceId };
    clearError();
    writeUrl();
  }

  function setIntegrityInstance(instanceId) {
    const next = typeof instanceId === "string" ? instanceId.trim() : "";
    if (filters.instance === next) return;
    filters = { ...filters, instance: next };
    clearError();
    writeUrl();
  }

  function refreshIntegrity() {
    clearError();
    loadDashboard();
    integrityPanel?.reload?.();
  }

  async function openScripts(instance = selectedInstance, initial = "") {
    if (!instance) return;
    scriptsInitial = initial;
    if (view !== "instances") navigate("instances");
    serverPanel = null;
    instanceNotice = "";
    scriptsFor = instance;
  }

  function dashboardOpenAgents(instanceId) {
    navigate("agents");
    agentsInstanceFilter = instanceId || "";
  }

  async function openNewRule() {
    if (isViewer()) return;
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

  function setTimeline(patch) {
    cancelInputTimers();
    filters = { ...filters, ...patch };
    page = 1;
    clearError();
    writeUrl();
  }

  function setTimelinePage(nextPage) {
    if (nextPage < 1 || nextPage === page) return;
    page = nextPage;
    writeUrl();
  }

  function openEventTimeline(scope = {}) {
    cancelInputTimers();
    view = "timeline";
    filters = {
      ...DEFAULT_FILTERS,
      range: "24h",
      principal: scope.principal || "",
      client_host: scope.client_host || "",
    };
    page = 1;
    incidentId = "";
    serverPanel = null;
    scriptsFor = null;
    certPanel = null;
    instanceNotice = "";
    ruleFormOpen = false;
    collapseDetail();
    abortIfNotNeeded();
    clearError();
    writeUrl();
    loadOverview();
    if (instances === null || databases === null) loadOptions();
  }

  function setReports(patch) {
    filters = { ...filters, ...patch };
    clearError();
    writeUrl();
  }

  function setAlarmStatus(value) {
    filters = { ...filters, status: value };
    writeUrl();
  }

  function setAlarmRule(value) {
    filters = { ...filters, rule: value };
    writeUrl();
  }

  function setIncidentId(value) {
    incidentId = value || "";
    writeUrl();
  }

  // Open (not acknowledged) incident count for the sidebar badge; failures keep the last value.
  async function loadOpenIncidents() {
    const seq = ++incidentsSeq;
    try {
      const rows = await apiJSON("/api/incidents?status=open");
      if (seq !== incidentsSeq) return;
      openIncidents = Array.isArray(rows) ? rows.length : 0;
    } catch {
      /* keep the previous badge */
    }
  }

  function openIncidentEvents(next) {
    incidentId = "";
    commitFilters(next, { reset: true });
  }

  function openRuleEvents(rule) {
    const filter = (rule && rule.filter) || {};
    const next = {
      q: typeof filter.action === "string" ? filter.action.trim() : "",
      category: typeof filter.category === "string" ? filter.category : "",
      outcome: typeof filter.success === "boolean" ? (filter.success ? "success" : "failed") : "any",
      instance: typeof filter.instance === "string" ? filter.instance : "",
      database: typeof filter.database === "string" ? filter.database : "",
      range: "24h",
    };
    commitFilters(next, { reset: true });
  }

  function cancelInputTimers() {
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
    if (labelTimer) {
      clearTimeout(labelTimer);
      labelTimer = null;
    }
    if (statementTimer) {
      clearTimeout(statementTimer);
      statementTimer = null;
    }
  }

  function writeUrl(replace = false) {
    if (typeof window === "undefined") return;
    const qs = buildQuery({ view, filters, page, incident: incidentId });
    const next = window.location.pathname + qs + window.location.hash;
    const current = window.location.pathname + window.location.search + window.location.hash;
    if (next === current) return;
    if (replace) window.history.replaceState(null, "", next);
    else window.history.pushState(null, "", next);
  }

  function eventsQuery() {
    const { from, to } = rangeBounds(filters, Date.now());
    const base = archiveSession ? consultEventsBase(archiveSession.session) : "/api/events";
    return buildAuditEventsPath(
      base,
      filters,
      {
        from,
        to,
        limit: PAGE_SIZE,
        offset: (page - 1) * PAGE_SIZE,
      },
      groupedView
    );
  }

  // Archived view: open a consult session in the audit log, same filters.
  function openArchive(session) {
    cancelInputTimers();
    archiveSession = session;
    archiveNotice = "";
    view = "audit";
    filters = { ...DEFAULT_FILTERS };
    page = 1;
    collapseDetail();
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    loadOverview();
    if (instances === null || databases === null) loadOptions();
  }

  // Drops the consult session on the server (best effort: it also expires on
  // its own) and returns to live data.
  async function closeArchive({ expired = false, reload = true } = {}) {
    const session = archiveSession;
    if (!session) return;
    archiveExiting = true;
    archiveNotice = expired ? t("archived.expired") : "";
    if (!expired) {
      try {
        await apiJSON(consultSessionPath(session.session), { method: "DELETE" });
      } catch (err) {
        if (!isSessionGone(err)) archiveNotice = t("archived.closeFailed");
      }
    }
    archiveSession = null;
    archiveExiting = false;
    if (reload && view === "audit") {
      collapseDetail();
      loadEvents({ clear: true });
    }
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
    if (archiveSession) {
      // The consult API has no per-event route; list items carry the full event.
      detail = findEventById(events?.items, id);
      detailLoading = false;
      return;
    }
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
        t("errors.loadEventDetails") + ": " + (err instanceof Error ? err.message : String(err));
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
    if (clear) {
      events = null;
      expandedGroups = {};
    }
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
      events = { ...data, scan_capped: parseScanCapped(data) };
      eventsLoading = false;
      lastUpdatedAt = Date.now();
      const pending = pendingExpandId;
      pendingExpandId = null;
      if (pending && findEventById(data.items, pending)) {
        selectedId = pending;
        expandedId = pending;
        loadDetail(pending);
        focusRow(pending);
      } else if (data.items.length === 0) {
        selectedId = null;
        if (expandedId) collapseDetail();
      } else {
        const selected = selectedId ? findEventWithParent(data.items, selectedId) : null;
        if (!selected) {
          selectedId = data.items[0].id;
        } else if (clear && selected.parent) {
          selectedId = selected.top.id;
        }
        const expanded = expandedId ? findEventWithParent(data.items, expandedId) : null;
        if (expandedId && (!expanded || (clear && expanded.parent))) {
          collapseDetail();
        }
      }
    } catch (err) {
      if (seq !== eventsSeq || err?.name === "AbortError") return;
      eventsLoading = false;
      if (archiveSession && isSessionGone(err)) {
        closeArchive({ expired: true });
        return;
      }
      reportError(t("errors.loadEvents"), err, { retry: () => refreshAll() });
    }
  }

  function dashboardQuery() {
    const params = new URLSearchParams();
    // The Integrity view has no range control: its missing hours use the
    // dashboard default window over every known instance.
    params.set("range", view === "integrity" ? "24h" : filters.range);
    if (view !== "integrity" && filters.instance) params.set("instance", filters.instance);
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
      reportError(t("errors.loadDashboard"), err, { retry: () => loadDashboard() });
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

  function dashboardFilterAudit(patch) {
    cancelInputTimers();
    view = "audit";
    filters = { ...filters, ...patch };
    page = 1;
    collapseDetail();
    clearError();
    writeUrl();
    loadEvents({ clear: true });
    loadOverview();
    if (instances === null || databases === null) loadOptions();
  }

  function dashboardOpenAlarms(ruleId = "") {
    if (view !== "alarms") navigate("alarms");
    if (ruleId && filters.rule !== ruleId) {
      filters = { ...filters, rule: ruleId };
      writeUrl();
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
      reportError(t("errors.loadOverview"), err, { retry: () => refreshAll() });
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
      reportError(t("errors.loadOptions"), err, { retry: () => refreshAll() });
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
      reportError(t("errors.loadAgents"), err, { retry: () => refreshAll() });
    }
  }

  function refreshAll({ auto = false } = {}) {
    if (!auto) lastAutoRefreshAt = Date.now();
    clearError();
    loadPlatformZone();
    alarmsTick++;
    loadOpenIncidents();
    loadOverview();
    loadOptions();
    loadAgents();
    if (view === "dashboard" || view === "integrity") loadDashboard();
    if (view === "integrity" && !auto) integrityPanel?.reload?.();
    // An open exclusion editor lives in a row: an automatic reload could drop it.
    if (view === "audit" && !(auto && openEditors.size)) loadEvents({ clear: false });
  }

  function scheduleSseRefresh(key, run, delay = 300) {
    if (!autoRefresh) return;
    refreshScheduler.schedule(key, () => {
      if (!autoRefresh) return;
      return run();
    }, { delay });
  }

  async function recheckSession() {
    try {
      const me = await apiJSON("/api/auth/me");
      if (me) setIdentity(me);
    } catch {
      /* apiJSON clears the token on 401; other errors keep the current session */
    }
  }

  function applyInvalidation(plan) {
    if (!plan || !Array.isArray(plan.targets)) return;
    const delay = plan.debounceMs ?? 300;
    for (const target of plan.targets) {
      switch (target) {
        case "all":
          scheduleSseRefresh("all", () => refreshAll({ auto: true }), delay);
          break;
        case "overview":
          scheduleSseRefresh("overview", () => loadOverview(), delay);
          break;
        case "dashboard":
          if (view === "dashboard" || view === "integrity") {
            scheduleSseRefresh("dashboard", () => loadDashboard(), delay);
          }
          break;
        case "audit":
          if (view === "audit" && !archiveSession) {
            scheduleSseRefresh(
              "audit",
              () => {
                if (openEditors.size) return;
                loadEvents({ clear: false });
              },
              delay
            );
          }
          break;
        case "incidents":
          scheduleSseRefresh("incidents", () => loadOpenIncidents(), delay);
          break;
        case "alarms":
          if (view === "alarms") {
            scheduleSseRefresh(
              "alarms",
              () => {
                alarmsTick++;
                if (view === "alarms") loadOpenIncidents();
              },
              delay
            );
          }
          break;
        case "backups":
        case "schedule":
        case "settings":
        case "storage":
        case "health":
        case "channels":
        case "delivery":
        case "smtp":
        case "ldap":
        case "security":
        case "tokens":
        case "sessions":
        case "mfa":
          if (view === "settings") {
            scheduleSseRefresh(
              "settings",
              () => {
                alarmsTick++;
              },
              delay
            );
          }
          break;
        case "timezone":
          scheduleSseRefresh("timezone", () => loadPlatformZone(), delay);
          break;
        case "agents":
          scheduleSseRefresh("agents", () => loadAgents(), delay);
          break;
        case "integrity":
          if (view === "integrity") {
            scheduleSseRefresh(
              "integrity",
              () => {
                loadDashboard();
                integrityPanel?.reload?.();
              },
              delay
            );
          } else if (view === "dashboard") {
            scheduleSseRefresh("dashboard", () => loadDashboard(), delay);
          }
          break;
        case "archive":
          if (view === "settings") {
            scheduleSseRefresh(
              "settings",
              () => {
                alarmsTick++;
              },
              delay
            );
          } else if (view === "dashboard") {
            scheduleSseRefresh("dashboard", () => loadDashboard(), delay);
          }
          break;
        case "reports":
          if (view === "reports") {
            scheduleSseRefresh(
              "reports",
              () => {
                alarmsTick++;
              },
              delay
            );
          }
          break;
        default:
          break;
      }
    }
  }

  function scheduleToastTimer() {
    if (toastTimer) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }
    const expiry = nextToastExpiry(toasts);
    if (expiry === null) return;
    const wait = Math.max(50, expiry - Date.now());
    toastTimer = setTimeout(() => {
      toastTimer = null;
      toasts = pruneToasts(toasts, Date.now());
      scheduleToastTimer();
    }, wait);
  }

  function pushToast(toast) {
    if (!toast) return;
    toasts = mergeToast(toasts, toast, { now: Date.now() });
    scheduleToastTimer();
  }

  function dismissToast(id) {
    toasts = toasts.filter((item) => item.id !== id);
    scheduleToastTimer();
  }

  function activateToast(toast) {
    if (!toast) return;
    dismissToast(toast.id);
    if (!toast.view) return;
    navigate(toast.view);
    if (toast.tab && toast.view === "settings" && typeof window !== "undefined") {
      tick().then(() => {
        const hash = settingsHash(toast.tab);
        if (window.location.hash !== hash) window.location.hash = hash;
      });
    }
  }

  function handleRealtimeEvent(event) {
    if (!event) return;
    const toast = toastForEvent(event);
    if (toast) pushToast(toast);
    const plan = invalidationForEvent(event);
    if (!plan) return;
    if (plan.authRecheck) recheckSession();
    applyInvalidation(plan);
  }

  function abortIfNotNeeded() {
    if (view !== "dashboard" && view !== "integrity") {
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
    cancelInputTimers();
    view = "audit";
    pendingExpandId = null;
    const base = reset ? { ...DEFAULT_FILTERS } : { ...filters };
    filters = { ...base, ...next };
    const databaseScopeChanged =
      reset ||
      Object.prototype.hasOwnProperty.call(next, "instance") ||
      Object.prototype.hasOwnProperty.call(next, "database");
    if (databaseScopeChanged && filters.database && databases !== null) {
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
    cancelInputTimers();
    searchTimer = setTimeout(() => {
      searchTimer = null;
      clearError();
      writeUrl();
      loadEvents({ clear: true });
    }, 280);
  }

  function onSearchSubmit() {
    cancelInputTimers();
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function onLabelInput(value) {
    filters.label = value;
    page = 1;
    cancelInputTimers();
    labelTimer = setTimeout(() => {
      labelTimer = null;
      clearError();
      writeUrl();
      loadEvents({ clear: true });
    }, 280);
  }

  function onLabelSubmit() {
    cancelInputTimers();
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function onStatementInput(value) {
    filters.statement_q = value;
    page = 1;
    cancelInputTimers();
    statementTimer = setTimeout(() => {
      statementTimer = null;
      clearError();
      writeUrl();
      loadEvents({ clear: true });
    }, 280);
  }

  function onStatementSubmit() {
    cancelInputTimers();
    page = 1;
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function clearAllFilters({ focusSearch = false } = {}) {
    cancelInputTimers();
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
    cancelInputTimers();
    page = nextPage;
    collapseDetail();
    clearError();
    writeUrl();
    loadEvents({ clear: true });
  }

  function toggleSidebar() {
    if (narrow) {
      setDrawer(!drawerOpen);
      return;
    }
    sidebarCollapsed = !sidebarCollapsed;
    writeSidebarCollapsed(localStorage, sidebarCollapsed);
  }

  function setDrawer(open) {
    drawerOpen = open;
    if (!open) tick().then(() => menuButtonEl?.focus());
  }

  function onResize() {
    narrow = isDrawerWidth(window.innerWidth);
    if (!narrow) drawerOpen = false;
  }

  function navigate(nextView, { instance = "" } = {}) {
    drawerOpen = false;
    evidenceOpen = false;
    if (view === nextView) return;
    cancelInputTimers();
    if (archiveSession && nextView !== "audit") closeArchive({ reload: false });
    view = nextView;
    filters = {
      ...DEFAULT_FILTERS,
      ...(nextView === "dashboard" || nextView === "noise" || nextView === "timeline"
        ? { range: "24h" }
        : nextView === "reports"
          ? { range: "today" }
          : {}),
      ...(nextView === "integrity" && instance ? { instance } : {}),
    };
    page = 1;
    incidentId = "";
    serverPanel = null;
    scriptsFor = null;
    certPanel = null;
    instanceNotice = "";
    ruleFormOpen = false;
    collapseDetail();
    abortIfNotNeeded();
    clearError();
    writeUrl();
    loadOverview();
    if (instances === null || databases === null) loadOptions();
    if ((nextView === "agents" || nextView === "integrity") && agentRows === null) loadAgents();
    if (nextView === "dashboard" || nextView === "integrity") loadDashboard({ clear: true });
    if (nextView === "audit") loadEvents({ clear: true });
  }

  function drillTo(instanceId, databaseName = "", object = "") {
    cancelInputTimers();
    view = "audit";
    filters = {
      ...DEFAULT_FILTERS,
      instance: instanceId || "",
      database: databaseName || "",
      object: object || "",
    };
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
    cancelInputTimers();
    view = next.view;
    filters = { ...next.filters };
    page = next.page;
    incidentId = next.incident;
    serverPanel = null;
    scriptsFor = null;
    certPanel = null;
    ruleFormOpen = false;
    collapseDetail();
    abortIfNotNeeded();
    clearError();
    loadOverview();
    if (instances === null || databases === null) loadOptions();
    if (view === "dashboard" || view === "integrity") loadDashboard({ clear: true });
    if (view === "audit") loadEvents({ clear: true });
    else if ((view === "agents" || view === "integrity") && agentRows === null) loadAgents();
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
    const rows = document.querySelectorAll("tr[data-row]");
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
    const found = selectedId ? findEventWithParent(items, selectedId) : null;
    const current = found ? found.topIndex : -1;
    const nextIndex = current === -1 ? 0 : Math.max(0, Math.min(items.length - 1, current + direction));
    const next = items[nextIndex];
    if (!next) return;
    selectedId = next.id;
    if (expandedId) collapseDetail();
    focusRow(next.id);
  }

  function toggleGroup(id) {
    if (view !== "audit" || !id) return;
    const next = { ...expandedGroups };
    if (next[id]) {
      delete next[id];
      const found = selectedId ? findEventWithParent(events?.items, selectedId) : null;
      if (found?.parent?.id === id) {
        selectedId = id;
        if (expandedId === found.event.id) collapseDetail();
      }
    } else {
      next[id] = true;
    }
    expandedGroups = next;
  }

  function setGroupedView(flat) {
    const next = !flat;
    if (groupedView === next) return;
    groupedView = next;
    expandedGroups = {};
    collapseDetail();
    clearError();
    loadEvents({ clear: true });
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
    if (isSidebarToggleKey(event)) {
      event.preventDefault();
      toggleSidebar();
      return;
    }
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
    if (view === "integrity") {
      const action = integrityShortcut(event);
      if (action === "instance") {
        event.preventDefault();
        integritySelectEl?.focus();
        return;
      }
      if (action === "seal") {
        event.preventDefault();
        integrityPanel?.sealNow?.();
        return;
      }
      if (action === "verify") {
        event.preventDefault();
        integrityPanel?.verify?.();
        return;
      }
      if (action === "refresh") {
        event.preventDefault();
        refreshIntegrity();
        return;
      }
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

  $effect(() => {
    const token = auth.token;
    if (!token) {
      disconnectRealtime();
      return;
    }
    connectRealtime(token, { onEvent: handleRealtimeEvent });
    return () => disconnectRealtime(token);
  });

  onMount(() => {
    loadOpenIncidents();
    loadOverview();
    loadOptions();
    loadAgents();
    checkUpdate();
    if (view === "dashboard" || view === "integrity") loadDashboard({ clear: true });
    if (view === "audit") loadEvents({ clear: true });

    const ticker = setInterval(() => {
      nowMs = Date.now();
    }, 1000);
    lastAutoRefreshAt = Date.now();
    const autoTimer = setInterval(() => {
      if (!autoRefresh) return;
      const now = Date.now();
      const interval = realtime.status === "connected" ? LIVE_REFRESH_MS : AUTO_REFRESH_MS;
      if (now - lastAutoRefreshAt < interval - 100) return;
      lastAutoRefreshAt = now;
      refreshAll({ auto: true });
    }, AUTO_REFRESH_MS);

    window.addEventListener("popstate", handlePopState);
    window.addEventListener("resize", onResize);
    window.addEventListener("keydown", handleGlobalKeydown);

    return () => {
      clearInterval(ticker);
      clearInterval(autoTimer);
      if (toastTimer) {
        clearTimeout(toastTimer);
        toastTimer = null;
      }
      refreshScheduler.clear();
      disconnectRealtime();
      cancelInputTimers();
      window.removeEventListener("popstate", handlePopState);
      window.removeEventListener("resize", onResize);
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
  <NavPanel
    {view}
    collapsed={sidebarCollapsed}
    drawer={narrow}
    open={drawerOpen}
    badges={{ alarms: openIncidents, agents: healthIssues }}
    onNavigate={navigate}
    onToggle={toggleSidebar}
    onClose={() => setDrawer(false)}
  />

  <div class="workspace">
  <header class="topbar">
    {#if narrow}
      <button
        type="button"
        class="mini-btn menu-btn"
        bind:this={menuButtonEl}
        aria-label={t("nav.menu")}
        title={t("nav.menu") + " (Ctrl+B)"}
        aria-expanded={drawerOpen}
        aria-controls="app-sidebar"
        onclick={() => setDrawer(!drawerOpen)}
      >
        <Icon name="menu" size={16} />
      </button>
    {/if}
    <h1 class="view-title" title={viewTitle}>{viewTitle}</h1>
    <div class="top-stats">
      <Overview
        {instances}
        {databases}
        agents={agentRows}
        {overview}
        {filters}
        now={nowMs}
      />
    </div>
    <div class="top-right">
      <button
        type="button"
        class="palette-btn"
        bind:this={paletteButtonEl}
        aria-haspopup="dialog"
        aria-controls="paletteLayer"
        aria-keyshortcuts="Control+K Meta+K"
        aria-label={t("topbar.commands")}
        onclick={openPalette}
      >
        <kbd>⌘K</kbd> <span class="palette-label">{t("topbar.commands")}</span>
      </button>
      <UserMenu />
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
      onLabelInput={onLabelInput}
      onLabelSubmit={onLabelSubmit}
      onStatementInput={onStatementInput}
      onStatementSubmit={onStatementSubmit}
      onFilterChange={onFilterChange}
      onClearAll={clearAllFilters}
      onEvidence={() => (evidenceOpen = true)}
    />
  {/if}

  <main class="main" id="main-content">
    {#if mainError}
      <div class="error-banner" role="alert">
        <span>{errorState.message}</span>
        <button type="button" class="copy-btn" onclick={retryError}>{t("common.retry")}</button>
      </div>
    {/if}

    {#if view === "audit" && evidenceOpen}
      <EvidenceDialog filters={filters} now={nowMs} onClose={() => (evidenceOpen = false)} />
    {/if}

    <div class="list-head">
      <span class="list-title">{listTitle}</span>
      {#if view === "dashboard"}
        <span class="list-hint">
          {t("hint.dashboardClick")} <b>1</b>–<b>{Math.min(NAV_ITEMS.length, 9)}</b> {t("hint.switchViews")}
        </span>
      {:else if view === "audit"}
        <span class="list-hint">
          {#if eventsLoading && !events}
            {t("hint.loadingEvents")}
          {:else if events && events.items.length === 0}
            {#if hasActiveFilters}
              {t("hint.noMatchingEventsBefore")} <b>/</b> {t("hint.toChangeFilter")}
            {:else}
              {t("hint.noEventsYet")}
            {/if}
          {:else if selectedEvent && events}
            {t("hint.selected")} <b>{selectedIndex + 1}/{events.items.length}</b> ·
            <b>{selectedEvent.action}</b> · <span class="accent">⏎</span>
            {expandedId === selectedEvent.id ? t("hint.collapses") : t("hint.expands")} {t("hint.details")}
          {:else if events}
            {t("hint.noRowSelected")}
          {:else}
            {t("hint.unableLoadEvents")}
          {/if}
        </span>
      {:else if view === "timeline"}
        <span class="list-hint">{t("hint.timeline")}</span>
      {:else if view === "instances"}
        <span class="list-hint">
          {t("hint.instancesClick")} <b>e</b> {t("hint.instancesEdit")}
        </span>
      {:else if view === "alarms"}
        <span class="list-hint">
          <b>{alarmSummary.open ?? "—"}</b> {t("hint.open")} · <b>{alarmSummary.ack ?? "—"}</b> {t("hint.ack")}
        </span>
      {:else if view === "noise"}
        <span class="list-hint">{t("hint.noise")}</span>
      {:else if view === "databases"}
        <span class="list-hint">{t("hint.databasesClick")}</span>
      {:else if view === "agents"}
        <span class="list-hint">
          <b>{agentOnlineCount}</b> {t("hint.agentsOnline")} · <b>{agentOfflineCount}</b> {t("hint.agentsOffline")}
        </span>
      {:else if view === "logs"}
        <span class="list-hint">{t(sseLive ? "hint.logsLive" : "hint.logs")}</span>
      {:else if view === "integrity"}
        <span class="list-hint">{t("hint.integrity")}</span>
      {:else if view === "settings"}
        <span class="list-hint">{t("hint.settings")}</span>
      {/if}
      {#if zoneLabel && view !== "reports"}
        <span class="list-hint">{t("reports.zoneNote", { zone: zoneLabel })}</span>
      {/if}
    </div>

    {#if view === "audit" && (archiveSession || archiveNotice)}
      <ArchivedBanner
        session={archiveSession}
        notice={archiveNotice}
        exiting={archiveExiting}
        onExit={() => closeArchive()}
        onDismiss={() => (archiveNotice = "")}
      />
    {/if}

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
          {freshnessTitle}
          onRange={(value) => setDashboard({ range: value })}
          onInstance={(value) => setDashboard({ instance: value })}
          onRefresh={() => refreshAll()}
          onRetry={() => {
            clearError();
            loadDashboard();
          }}
          onAudit={dashboardAudit}
          onFilterAudit={dashboardFilterAudit}
          onOpenAlarms={dashboardOpenAlarms}
          onOpenEvent={dashboardOpenEvent}
          onNavigate={navigate}
          agents={agentRows}
          onOpenAgents={dashboardOpenAgents}
          onOpenIntegrity={openIntegrity}
        />
      </section>
    {:else if view === "audit"}
      <section class="content" aria-busy={eventsLoading}>
        <div class="audit-modebar">
          <label class="audit-mode-toggle" title={t("events.flatViewAria")}>
            <input
              type="checkbox"
              checked={!groupedView}
              aria-label={t("events.flatViewAria")}
              onchange={(event) => setGroupedView(event.currentTarget.checked)}
            />
            <span>{t("events.flatView")}</span>
          </label>
          <span class="c-faint">{groupedView ? t("events.groupedModeHint") : t("events.flatModeHint")}</span>
        </div>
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
          {expandedGroups}
          onToggleGroup={toggleGroup}
          onClearFilters={() => clearAllFilters({ focusSearch: true })}
          onRowActivate={activateRow}
          onRetryDetail={onRetryDetail}
          onOpenTimeline={openEventTimeline}
          grouped={groupedView}
        />
      </section>
      {#if events && events.total > 0}
        <div class="note pager">
          <span class="pager-info">
            {t("pager.info", {
              start: fmtNumber(pageStart),
              end: fmtNumber(pageEnd),
              total: fmtNumber(events.total),
              page,
              pages: totalPages,
              limit: events.limit || PAGE_SIZE,
            })}
          </span>
          <div class="pager-buttons">
            <button
              type="button"
              class="copy-btn"
              disabled={page <= 1}
              onclick={() => setPage(page - 1)}
            >
              {t("pager.prev")}
            </button>
            <button
              type="button"
              class="copy-btn"
              disabled={page >= totalPages}
              onclick={() => setPage(page + 1)}
            >
              {t("pager.next")}
            </button>
          </div>
        </div>
      {/if}
    {:else if view === "timeline"}
      <TimelineView
        {filters}
        {page}
        now={nowMs}
        instances={instances || []}
        refreshToken={alarmsTick}
        onChange={setTimeline}
        onPage={setTimelinePage}
      />
    {:else if view === "instances"}
      <section class="content" aria-busy={optionsLoading}>
        <div class="section-head">
          <span class="section-tools">
            <button
              type="button"
              class="copy-btn primary"
              aria-expanded={serverPanel?.mode === "add"}
              disabled={isViewer()}
              title={isViewer() ? t("auth.needsAdmin") : undefined}
              onclick={openAddServer}
            >
              {t("instances.addServer")} <kbd>n</kbd>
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
                instanceNotice = t("app.instanceUpdated", {
                  name: inst.name || inst.id,
                  id: inst.id,
                });
                loadOptions();
              }}
            />
          {/key}
        {/if}
        {#if scriptsFor}
          {#key scriptsFor.id}
            <SqlScripts instance={scriptsFor} initial={scriptsInitial} onClose={() => (scriptsFor = null)} />
          {/key}
        {/if}
        {#if certPanel}
          {#key certPanel.mode + certPanel.instance.id}
            <CertPanel
              mode={certPanel.mode}
              instance={certPanel.instance}
              onClose={() => (certPanel = null)}
              onRevoked={() => {
                loadOptions();
                loadAgents();
              }}
            />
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
          onRevoke={(row) => openCertPanel("revoke", row)}
          onCerts={(row) => openCertPanel("certs", row)}
        />
      </section>
    {:else if view === "alarms"}
      <AlarmsView
        status={filters.status}
        onStatusChange={setAlarmStatus}
        rule={filters.rule}
        onRuleChange={setAlarmRule}
        onOpenEvents={openRuleEvents}
        onOpenAudit={openIncidentEvents}
        {incidentId}
        onIncidentChange={setIncidentId}
        onIncidentsChanged={loadOpenIncidents}
        now={nowMs}
        refreshToken={alarmsTick}
        instances={instances || []}
        onOpenSettings={() => navigate("settings")}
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
        <DatabasesView
          {databases}
          instances={instances || []}
          eventsLoading={optionsLoading}
          now={nowMs}
          refreshToken={alarmsTick}
          onDrill={drillTo}
          onCount={(n) => (databasesCount = n)}
          onScripts={(id) => openScripts((instances || []).find((i) => i.id === id), "agent-permissions")}
          onReadNow={dashboardOpenAgents}
        />
      </section>
    {:else if view === "agents"}
      <section class="content" aria-busy={agentsLoading}>
        {#if certPanel}
          {#key certPanel.mode + certPanel.instance.id}
            <CertPanel
              mode={certPanel.mode}
              instance={certPanel.instance}
              onClose={() => (certPanel = null)}
              onRevoked={() => {
                loadOptions();
                loadAgents();
              }}
            />
          {/key}
        {/if}
        <AgentsTable
          rows={agentRows}
          instanceFilter={agentsInstanceFilter}
          onClearFilter={() => (agentsInstanceFilter = "")}
          loading={agentsLoading}
          now={nowMs}
          onUpdate={openAgentUpdate}
          refreshToken={alarmsTick}
          onRevoke={(row) => openCertPanel("revoke", row)}
          onCerts={(row) => openCertPanel("certs", row)}
          onIntegrity={openIntegrity}
        />
      </section>
    {:else if view === "integrity"}
      <section class="content" aria-busy={optionsLoading || agentsLoading}>
        <div class="section-head">
          <label class="f">
            <span class="f-label">{t("integrity.filterInstance")}</span>
            <select
              bind:this={integritySelectEl}
              aria-label={t("integrity.filterInstance")}
              value={integrityInstanceId || ""}
              disabled={integrityOptions.length === 0}
              onchange={(event) => setIntegrityInstance(event.currentTarget.value)}
            >
              {#if !integrityInstanceId}
                <option value="">{t("integrity.noInstances")}</option>
              {/if}
              {#each integrityOptions as option (option.value)}
                <option value={option.value}>{option.label}</option>
              {/each}
            </select>
          </label>
          <span class="section-tools">
            <button type="button" class="copy-btn" onclick={refreshIntegrity}>{t("integrity.refresh")}</button>
          </span>
        </div>
        {#if integrityInstance}
          <p class="form-hint" role="status">
            <span>{integritySummaryText}</span> · <span>{integrityMissingText}</span>
          </p>
          {#key integrityInstance.id}
            <IntegrityPanel
              instance={integrityInstance}
              now={nowMs}
              bind:this={integrityPanel}
              onSeals={(rows) => (integritySeals = { instanceId: integrityInstance.id, rows })}
            />
          {/key}
        {:else if optionsLoading || agentsLoading}
          <p class="c-faint" role="status">{t("common.loading")}</p>
        {:else}
          <div class="panel">
            <p>{t("integrity.emptyInstancesTitle")}</p>
            <p class="form-hint">{t("integrity.emptyInstancesDetail")}</p>
          </div>
        {/if}
      </section>
    {:else if view === "settings"}
      {#if isViewer()}
        <section class="content settings">
          <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
          <ZoneSettings />
        </section>
      {:else}
        <SettingsView refreshToken={alarmsTick} onConsult={openArchive} />
      {/if}
    {:else if view === "logs"}
      <section class="content">
        <LogsView instances={instances || []} refreshToken={alarmsTick} />
      </section>
    {:else if view === "reports"}
      <section class="content">
        <ReportsView
          instances={instances || []}
          {filters}
          onChange={setReports}
          onOpenAudit={(patch) => commitFilters(patch, { reset: true })}
          refreshToken={alarmsTick}
        />
      </section>
    {/if}
  </main>

  <footer class="statusbar">
    <div class="status-ctl">
      <span class="conn" title={connectionText}>
        <span class={"conn-dot " + connection} aria-hidden="true"></span>{connectionText}
      </span>
      <LiveStatus status={realtime.status} />
      {#if healthIssues > 0}
        <button type="button" class="conn health-warn" title={t("health.statusBarTitle")} onclick={() => navigate("agents")}>
          <span class="conn-dot warn" aria-hidden="true"></span>{t("health.statusBar", { count: healthIssues })}
        </button>
      {/if}
      <span class="freshness" class:stale class:bad={mainError} title={freshnessTitle}>
        {freshnessText}
      </span>
      <label class="auto-toggle" title={t(sseLive ? "topbar.autoTitleLive" : "topbar.autoTitle")}>
        <input
          type="checkbox"
          checked={autoRefresh}
          onchange={(event) => onAutoRefreshChange(event.currentTarget.checked)}
        />
        <span>{t(sseLive ? "topbar.autoLabelLive" : "topbar.autoLabel")}</span>
      </label>
      <button
        type="button"
        class="mini-btn"
        onclick={() => refreshAll()}
        title={t("topbar.refreshTitle")}
      >
        ↻ <span class="refresh-label">{t("common.refresh")}</span>
      </button>
    </div>
    <div class="status-left" role="status" aria-live="polite">
      {#if view === "dashboard"}
        {t("status.view")} <b>{t("status.view.dashboard")}</b> · {t("status.window")} <b>{rangeLabel}</b> · {t("status.scope")}
        <b>{filters.instance || t("status.allInstances")}</b>
        · <b>{dashboard ? fmtNumber(dashboard.totals?.events || 0) : "—"}</b> {t("status.events")}
      {:else if view === "audit"}
        {t("status.view")} <b>{scopeLabel}</b> · {t("status.window")} <b>{windowText}</b> · {t("status.filters")} <b>{activeFilterText}</b>
        · <b>{shownText}</b> {t("status.shown")} · {t("status.row")} <b>{rowText}</b>
      {:else if view === "instances"}
        {t("status.view")} <b>{t("status.view.instances")}</b> · <b>{instances ? instances.length : "—"}</b> {t("status.registered")} · {t("status.agents")}
        <b>{agentOnlineCount}</b> {t("status.online")}
      {:else if view === "databases"}
        {t("status.view")} <b>{t("status.view.databases")}</b> · <b>{databasesCount ?? (databases ? databases.length : "—")}</b> {t("status.rows")} · {t("status.agents")}
        <b>{agentOnlineCount}</b> {t("status.online")}
      {:else if view === "agents"}
        {t("status.view")} <b>{t("status.view.agents")}</b> · <b>{agentRows ? agentRows.length : "—"}</b> {t("status.registered")} · <b
          >{agentOnlineCount}</b
        > {t("status.online")} · <b>{agentOfflineCount}</b> {t("status.offline")}
      {:else if view === "logs"}
        {t("status.view")} <b>{t("status.view.logs")}</b>
      {:else if view === "reports"}
        {t("status.view")} <b>{t("status.view.reports")}</b> · {t("status.window")} <b>{rangeLabel}</b> · {t("status.scope")}
        <b>{filters.instance || t("status.allInstances")}</b>
      {:else if view === "integrity"}
        {t("status.view")} <b>{t("status.view.integrity")}</b> · {t("status.instance")} <b>{integrityInstanceId || "—"}</b> · {t("status.seals")}
        <b>{integritySealRows ? fmtNumber(integritySealRows.length) : 0}</b>
      {:else if view === "noise"}
        {t("status.view")} <b>{t("status.view.noise")}</b> · {t("status.scope")} <b>{filters.instance || t("status.allInstances")}</b> · {t("status.window")}
        <b>{t("status.windowLast", { range: filters.range })}</b>
      {:else if view === "timeline"}
        {t("status.view")} <b>{t("status.view.timeline")}</b> · {t("status.scope")} <b>{filters.instance || t("status.allInstances")}</b> · {t("status.window")}
        <b>{rangeLabel}</b>
      {:else if view === "alarms"}
        {t("status.view")} <b>{t("status.view.alarms")}</b> · <b>{alarmSummary.open ?? "—"}</b> {t("status.open")} · <b>{alarmSummary.ack ?? "—"}</b>
        {t("status.ack")} · <b>{alarmSummary.rules ?? "—"}</b> {t("status.rules")}
      {:else if view === "settings"}
        {t("status.view")} <b>{t("status.view.settings")}</b>
      {/if}
    </div>
    <div class="status-right" aria-label={t("statusbar.shortcutsAria")}>
      <kbd>1</kbd>–<kbd>{Math.min(NAV_ITEMS.length, 9)}</kbd> {t("statusbar.views")} · <kbd>j</kbd>/<kbd>k</kbd> {t("statusbar.move")} · <kbd>⏎</kbd> {t("statusbar.expand")} · <kbd>/</kbd> {t("statusbar.filter")} · <kbd>⌘K</kbd> {t("statusbar.palette")}
    </div>
  </footer>
  </div>

  {#if paletteOpen}
    <CommandPalette
      commands={paletteCommands}
      onClose={() => closePalette()}
      onRun={runPaletteCommand}
    />
  {/if}
  <ToastCenter {toasts} onDismiss={dismissToast} onActivate={activateToast} />
</div>
