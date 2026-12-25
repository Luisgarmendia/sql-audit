<script>
  import { onDestroy, onMount, tick, untrack } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import { categoryLabel } from "./constants.js";
  import { filterDatabases, mergeDatabases, statusCounts, STATE_FILTERS } from "./databaseList.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    followProcedureBody,
    followTableBody,
    followedCountsByDatabase,
    followedCountsByInstance,
    groupDatabaseRows,
    missingAuditCategories,
  } from "./inventoryView.js";
  import {
    normalizeRowCounts,
    rowCountFor,
    rowCountStatus,
    rowCountsPayload,
    rowCountsScriptPath,
    upsertRowCount,
  } from "./rowCounts.js";
  import DatabasesTable from "./DatabasesTable.svelte";
  import FollowedProcedure from "./FollowedProcedure.svelte";
  import TablePanel from "./TablePanel.svelte";

  let ro = $derived(auth.role === "viewer");

  let {
    databases = null,
    eventsLoading = false,
    now = Date.now(),
    refreshToken = 0,
    instances = [],
    onDrill,
    onCount,
    onScripts,
    onReadNow,
  } = $props();

  function dbKey(instanceId, databaseName) {
    return instanceId + "\u0000" + databaseName;
  }

  function tableKey(table) {
    return dbKey(table.schema_name, table.table_name);
  }

  function procedureKey(item) {
    return dbKey(item?.instance_id, item?.database_name) + "\u0000" + (item?.schema_name || "") + "." + (item?.table_name || "");
  }

  function tableRef(table) {
    return table.schema_name + "." + table.table_name;
  }

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function asString(value) {
    if (typeof value === "string") return value;
    if (value === null || value === undefined) return "";
    return String(value);
  }

  function asNumber(value, fallback = 0) {
    const n = Number(value);
    return Number.isFinite(n) ? n : fallback;
  }

  let inventoryDatabases = $state(null);
  let inventoryLoading = $state(true);
  let inventoryError = $state("");
  let inventorySeq = 0;
  let inventoryAbort = null;

  let followedAll = $state(null);
  let followedLoading = $state(false);
  let followedError = $state("");
  let followedSeq = 0;
  let followedAbort = null;

  let dbSearch = $state("");
  let stateFilter = $state("all");
  let selectedDb = $state(null);
  let collapsedGroups = $state({});

  let tables = $state(null);
  let tablesLoading = $state(false);
  let tablesError = $state("");
  let tablesSeq = 0;
  let tablesAbort = null;

  let tableQuery = $state("");
  let followFilter = $state("all");
  let expandedKey = $state(null);
  let editingKey = $state(null);
  let confirmingKey = $state(null);
  let unfollowBusy = $state(null);
  let actionError = $state("");
  let selectedFollowedKey = $state(null);

  let formLabel = $state("");
  let formErrors = $state({});
  let formError = $state("");
  let saving = $state(false);
  let followFormEl = $state();

  let procSchema = $state("dbo");
  let procName = $state("");
  let procError = $state("");
  let procSaving = $state(false);

  let rowCounts = $state([]);
  let rowCountsError = $state("");
  let rowCountsBusy = $state(false);
  let rowCountsSeq = 0;
  let rowCountsAbort = null;
  let scriptBusy = $state(false);
  let scriptError = $state("");
  let scriptSaved = $state("");
  let categoryOverride = $state({});

  let lastToken = untrack(() => refreshToken);

  let mergedRows = $derived(mergeDatabases(inventoryDatabases, databases));
  let counts = $derived(statusCounts(mergedRows));
  let filteredDatabases = $derived(
    filterDatabases(mergedRows, { query: dbSearch, state: counts ? stateFilter : "all" })
  );
  let groupedDatabases = $derived(
    inventoryDatabases === null && inventoryLoading
      ? null
      : groupDatabaseRows(filteredDatabases, instances)
  );
  let followedByDatabase = $derived(followedCountsByDatabase(followedAll));
  let followedByInstance = $derived(followedCountsByInstance(followedAll));

  let selectedDatabase = $derived(
    selectedDb ? mergedRows.find((row) => row.key === selectedDb.key) || selectedDb : null
  );

  let selectedInstance = $derived(
    selectedDatabase
      ? (Array.isArray(instances) ? instances : []).find((item) => item?.id === selectedDatabase.instance_id) || null
      : null
  );
  let selectedCategories = $derived.by(() => {
    if (!selectedDatabase) return [];
    const override = categoryOverride[selectedDatabase.instance_id];
    if (Array.isArray(override)) return override;
    return Array.isArray(selectedInstance?.categories) ? selectedInstance.categories : [];
  });
  let missingCategories = $derived(missingAuditCategories(selectedInstance));
  let selectedRowCount = $derived(
    selectedDatabase
      ? rowCountFor(rowCounts, selectedDatabase.instance_id, selectedDatabase.database_name)
      : null
  );
  let rowCountState = $derived(rowCountStatus(selectedRowCount));

  let tableRows = $derived(Array.isArray(tables) ? tables : []);

  let filteredTables = $derived.by(() => {
    const q = tableQuery.trim().toLowerCase();
    return tableRows.filter((table) => {
      if (followFilter === "followed" && !table.followed) return false;
      if (!q) return true;
      return (
        tableRef(table).toLowerCase().includes(q) ||
        table.table_name.toLowerCase().includes(q) ||
        table.schema_name.toLowerCase().includes(q)
      );
    });
  });

  let selectedTable = $derived(
    selectedFollowedKey
      ? tableRows.find((table) => table.key === selectedFollowedKey && table.followed) || null
      : null
  );

  let editingTable = $derived(
    editingKey ? tableRows.find((table) => table.key === editingKey) || null : null
  );

  let followedProcedures = $derived.by(() => {
    if (!selectedDatabase || !Array.isArray(followedAll)) return [];
    return followedAll.filter(
      (item) =>
        item &&
        item.instance_id === selectedDatabase.instance_id &&
        item.database_name === selectedDatabase.database_name &&
        (item.object_type || "table") === "procedure"
    );
  });

  // HTML maxlength counts UTF-16 units; the API counts code points after trimming.
  let trimmedLabel = $derived(String(formLabel ?? "").trim());
  let labelCount = $derived([...trimmedLabel].length);
  let labelTooLong = $derived(labelCount > 64);
  let labelError = $derived(labelTooLong ? t("tables.labelTooLong") : formErrors.label);

  function followedStatus(table) {
    return table?.followed?.status === "covered" ? "covered" : "pending";
  }

  function classificationLabels(table) {
    const labels = [];
    for (const col of Array.isArray(table?.columns) ? table.columns : []) {
      const label = typeof col?.sensitivity_label === "string" ? col.sensitivity_label.trim() : "";
      if (label && !labels.includes(label)) labels.push(label);
    }
    return labels;
  }

  function columnCount(table) {
    return Array.isArray(table?.columns) ? table.columns.length : 0;
  }

  function normalizeTable(item) {
    if (!item || !item.schema_name || !item.table_name) return null;
    const schema_name = asString(item.schema_name);
    const table_name = asString(item.table_name);
    const columns = (Array.isArray(item.columns) ? item.columns : [])
      .filter(Boolean)
      .map((col, index) => ({
        name: asString(col.name),
        ordinal: asNumber(col.ordinal, index + 1),
        data_type: asString(col.data_type),
        nullable: Boolean(col.nullable),
        is_computed: Boolean(col.is_computed),
        sensitivity_label: asString(col.sensitivity_label),
        sensitivity_information_type: asString(col.sensitivity_information_type),
        sensitivity_rank: asString(col.sensitivity_rank),
      }));
    const rawFollowed = item.followed && typeof item.followed === "object" ? item.followed : null;
    const followed = rawFollowed
      ? {
          ...rawFollowed,
          actions: (Array.isArray(rawFollowed.actions) ? rawFollowed.actions : []).filter(
            (action) => typeof action === "string"
          ),
          label: asString(rawFollowed.label),
          status:
            rawFollowed.status === "covered" || rawFollowed.status === "pending"
              ? rawFollowed.status
              : "",
          last_event_at: rawFollowed.last_event_at || null,
          events_since_followed: asNumber(rawFollowed.events_since_followed, 0),
        }
      : null;
    return {
      schema_name,
      table_name,
      key: tableKey({ schema_name, table_name }),
      columns,
      followed,
    };
  }

  async function loadInventory() {
    const seq = ++inventorySeq;
    inventoryAbort?.abort();
    const controller = new AbortController();
    inventoryAbort = controller;
    inventoryLoading = true;
    inventoryError = "";
    try {
      const data = await apiJSON("/api/inventories/databases", { signal: controller.signal });
      if (seq !== inventorySeq) return;
      inventoryDatabases = Array.isArray(data?.items) ? data.items : [];
    } catch (err) {
      if (seq !== inventorySeq || err?.name === "AbortError") return;
      inventoryError = t("errors.loadInventory") + ": " + errMsg(err);
    } finally {
      if (seq === inventorySeq) inventoryLoading = false;
    }
  }

  async function loadRowCounts() {
    const seq = ++rowCountsSeq;
    rowCountsAbort?.abort();
    const controller = new AbortController();
    rowCountsAbort = controller;
    try {
      const data = await apiJSON("/api/row-counts", { signal: controller.signal });
      if (seq !== rowCountsSeq) return;
      rowCounts = normalizeRowCounts(data);
      rowCountsError = "";
    } catch (err) {
      if (seq !== rowCountsSeq || err?.name === "AbortError") return;
      rowCountsError = t("rowCounts.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === rowCountsSeq) rowCountsAbort = null;
    }
  }

  async function toggleRowCounts(event) {
    if (ro || !selectedDb || rowCountsBusy) return;
    const input = event?.currentTarget || null;
    const nextEnabled = Boolean(input?.checked);
    const db = selectedDb;
    rowCountsBusy = true;
    rowCountsError = "";
    scriptError = "";
    try {
      const data = await apiJSON("/api/row-counts", {
        method: "PUT",
        body: rowCountsPayload(db, nextEnabled),
      });
      const item = {
        instance_id: data?.instance_id || db.instance_id,
        database_name: data?.database_name || db.database_name,
        enabled: data?.enabled !== undefined ? Boolean(data.enabled) : nextEnabled,
        enabled_at: data?.enabled_at || null,
        script_applied: Boolean(data?.script_applied),
        last_batch_at: data?.last_batch_at || null,
      };
      rowCounts = upsertRowCount(rowCounts, item);
      if (Array.isArray(data?.categories)) {
        categoryOverride = { ...categoryOverride, [item.instance_id]: data.categories };
      }
      if (!item.enabled) scriptSaved = "";
    } catch (err) {
      rowCountsError = t("rowCounts.saveFailed") + ": " + errMsg(err);
      if (input) input.checked = Boolean(selectedRowCount?.enabled);
    } finally {
      rowCountsBusy = false;
    }
  }

  async function downloadRowCountsScript() {
    if (ro || !selectedDb || scriptBusy) return;
    scriptBusy = true;
    scriptError = "";
    scriptSaved = "";
    const db = selectedDb;
    try {
      const { blob, filename } = await apiDownload(rowCountsScriptPath(db));
      const saved = await downloadBlob(
        filename || "sqlaudit-" + db.instance_id + "-row-counts.sql",
        blob
      );
      if (saved) scriptSaved = saved.filename || "";
    } catch (err) {
      scriptError = t("rowCounts.scriptFailed") + ": " + errMsg(err);
    } finally {
      scriptBusy = false;
    }
  }

  async function loadFollowed() {
    const seq = ++followedSeq;
    followedAbort?.abort();
    const controller = new AbortController();
    followedAbort = controller;
    followedLoading = true;
    followedError = "";
    try {
      const data = await apiJSON("/api/followed-tables", { signal: controller.signal });
      if (seq !== followedSeq) return;
      followedAll = Array.isArray(data?.items) ? data.items : [];
    } catch (err) {
      if (seq !== followedSeq || err?.name === "AbortError") return;
      if (followedAll === null) followedAll = [];
      followedError = t("errors.loadFollowed") + ": " + errMsg(err);
    } finally {
      if (seq === followedSeq) followedLoading = false;
    }
  }

  function reconcileTables(list) {
    const keys = new Set(list.map((table) => table.key));
    const followedKeys = new Set(
      list.filter((table) => table.followed).map((table) => table.key)
    );
    if (expandedKey && !keys.has(expandedKey)) expandedKey = null;
    if (editingKey && !keys.has(editingKey)) editingKey = null;
    if (confirmingKey && !keys.has(confirmingKey)) confirmingKey = null;
    if (selectedFollowedKey && !followedKeys.has(selectedFollowedKey)) {
      selectedFollowedKey = null;
    }
  }

  async function loadTables({ preserve = false } = {}) {
    if (!selectedDb) return;
    const seq = ++tablesSeq;
    tablesAbort?.abort();
    const controller = new AbortController();
    tablesAbort = controller;
    if (!preserve) tables = null;
    tablesLoading = true;
    tablesError = "";
    const params = new URLSearchParams();
    params.set("instance_id", selectedDb.instance_id);
    params.set("database_name", selectedDb.database_name);
    try {
      const data = await apiJSON("/api/inventories/tables?" + params.toString(), {
        signal: controller.signal,
      });
      if (seq !== tablesSeq) return;
      const items = Array.isArray(data?.items) ? data.items : [];
      const next = items.map(normalizeTable).filter(Boolean);
      tables = next;
      reconcileTables(next);
    } catch (err) {
      if (seq !== tablesSeq || err?.name === "AbortError") return;
      tablesError = t("errors.loadTables") + ": " + errMsg(err);
    } finally {
      if (seq === tablesSeq) tablesLoading = false;
    }
  }

  function openDatabase(row) {
    if (!row) return;
    selectedDb = row;
    tableQuery = "";
    followFilter = "all";
    expandedKey = null;
    editingKey = null;
    confirmingKey = null;
    unfollowBusy = null;
    actionError = "";
    tablesError = "";
    selectedFollowedKey = null;
    formLabel = "";
    formErrors = {};
    formError = "";
    saving = false;
    procSchema = "dbo";
    procName = "";
    procError = "";
    procSaving = false;
    tables = null;
    if (followedAll === null) loadFollowed();
    loadTables();
  }

  function toggleGroup(instanceId) {
    collapsedGroups = {
      ...collapsedGroups,
      [instanceId]: !collapsedGroups[instanceId],
    };
  }

  function toggleExpand(key) {
    expandedKey = expandedKey === key ? null : key;
  }

  function activateTable(table) {
    expandedKey = expandedKey === table.key ? null : table.key;
    selectedFollowedKey = table.followed ? table.key : null;
  }

  function closeFollowForm() {
    if (saving) return;
    editingKey = null;
    formErrors = {};
    formError = "";
  }

  async function openFollowForm(table) {
    if (ro) return;
    if (editingKey === table.key) {
      closeFollowForm();
      return;
    }
    confirmingKey = null;
    actionError = "";
    editingKey = table.key;
    formLabel = asString(table.followed?.label);
    formErrors = {};
    formError = "";
    saving = false;
    await tick();
    followFormEl?.querySelector('input[type="text"]')?.focus();
  }

  function clearFormError(field) {
    if (!formErrors[field]) return;
    const next = { ...formErrors };
    delete next[field];
    formErrors = next;
  }

  function handleWindowKeydown(event) {
    if (!editingKey || saving || event.key !== "Escape") return;
    if (typeof document !== "undefined" && document.getElementById("paletteLayer")) return;
    event.preventDefault();
    closeFollowForm();
  }

  async function saveFollow(event) {
    event.preventDefault();
    if (ro || !selectedDb || !editingTable || saving) return;
    const errors = {};
    formErrors = errors;
    formError = "";
    if (labelTooLong) return;
    saving = true;
    try {
      await apiJSON("/api/followed-tables", {
        method: "POST",
        body: followTableBody(selectedDb, editingTable, trimmedLabel),
      });
      editingKey = null;
      formErrors = {};
      await Promise.all([loadTables({ preserve: true }), loadFollowed()]);
    } catch (err) {
      const message = errMsg(err);
      const lower = message.toLowerCase();
      if (lower.includes("not found in inventory")) {
        formError = t("tables.errTableNotFound");
      } else if (lower.includes("label")) {
        formErrors = { ...formErrors, label: t("tables.labelTooLong") };
      } else {
        formError = t("tables.followFailed") + ": " + message;
      }
    } finally {
      saving = false;
    }
  }

  async function unfollow(table) {
    if (ro || !selectedDb || !table || unfollowBusy) return;
    const key = table.key;
    unfollowBusy = key;
    actionError = "";
    const params = new URLSearchParams();
    params.set("instance_id", selectedDb.instance_id);
    params.set("database_name", selectedDb.database_name);
    params.set("schema_name", table.schema_name);
    params.set("table_name", table.table_name);
    try {
      await apiJSON("/api/followed-tables?" + params.toString(), { method: "DELETE" });
      confirmingKey = null;
      if (editingKey === key) editingKey = null;
      if (selectedFollowedKey === key) selectedFollowedKey = null;
      await Promise.all([loadTables({ preserve: true }), loadFollowed()]);
    } catch (err) {
      actionError = t("tables.unfollowFailed") + ": " + errMsg(err);
    } finally {
      unfollowBusy = null;
    }
  }

  async function followProcedure(event) {
    event.preventDefault();
    if (ro || !selectedDb || procSaving) return;
    const body = followProcedureBody(selectedDb, procSchema, procName);
    if (!body.table_name) {
      procError = t("procedures.nameRequired");
      return;
    }
    procSaving = true;
    procError = "";
    try {
      await apiJSON("/api/followed-tables", { method: "POST", body });
      procSchema = "dbo";
      procName = "";
      await loadFollowed();
    } catch (err) {
      procError = t("procedures.followFailed") + ": " + errMsg(err);
    } finally {
      procSaving = false;
    }
  }

  async function unfollowProcedure(procedure) {
    if (ro || !procedure || unfollowBusy) return;
    const key = procedureKey(procedure);
    unfollowBusy = key;
    actionError = "";
    const params = new URLSearchParams();
    params.set("instance_id", procedure.instance_id || "");
    params.set("database_name", procedure.database_name || "");
    params.set("schema_name", procedure.schema_name || "");
    params.set("table_name", procedure.table_name || "");
    try {
      await apiJSON("/api/followed-tables?" + params.toString(), { method: "DELETE" });
      await loadFollowed();
    } catch (err) {
      actionError = t("procedures.unfollowFailed") + ": " + errMsg(err);
    } finally {
      unfollowBusy = null;
    }
  }

  $effect(() => {
    const count = mergedRows.length;
    untrack(() => onCount?.(count));
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      loadInventory();
      loadFollowed();
      if (selectedDb) loadTables({ preserve: true });
    }
  });

  onMount(() => {
    loadInventory();
    loadFollowed();
    loadRowCounts();
  });

  onDestroy(() => {
    inventorySeq++;
    inventoryAbort?.abort();
    rowCountsSeq++;
    rowCountsAbort?.abort();
    followedSeq++;
    followedAbort?.abort();
    tablesSeq++;
    tablesAbort?.abort();
  });
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div class="databases-view">
  {#if inventoryError}
    <div class="error-banner" role="alert">
      <span>{inventoryError}</span>
      <button type="button" class="copy-btn" onclick={loadInventory}>{t("common.retry")}</button>
    </div>
  {/if}

  <div class="section-head databases-toolbar">
    <span class="section-tools">
      <label class="f">
        <span class="f-label">{t("databases.searchLabel")}</span>
        <input
          type="search"
          bind:value={dbSearch}
          placeholder={t("databases.searchPlaceholder")}
          aria-label={t("databases.searchAria")}
          autocomplete="off"
          spellcheck="false"
        />
      </label>
      {#if dbSearch}
        <button type="button" class="clear-btn" onclick={() => (dbSearch = "")}>
          {t("filters.clear")}
        </button>
      {/if}
      {#if counts}
        <label class="f">
          <span class="f-label">{t("databases.stateFilter")}</span>
          <select aria-label={t("databases.stateFilter")} bind:value={stateFilter}>
            {#each STATE_FILTERS as state (state)}
              <option value={state}>
                {t((state === "all" || state === "unreadable" ? "databases.filter." : "databases.state.") + state)}
              </option>
            {/each}
          </select>
        </label>
      {/if}
    </span>
    {#if counts}
      <span role="status">
        {t("databases.counts", counts)}{counts.unknown ? " · " + t("databases.countsUnknown", { count: counts.unknown }) : ""}
      </span>
    {/if}
  </div>

  <DatabasesTable
    groups={groupedDatabases}
    loading={inventoryLoading || eventsLoading}
    {now}
    selectedKey={selectedDb?.key ?? null}
    query={dbSearch}
    showState={counts !== null}
    filtered={stateFilter !== "all"}
    {collapsedGroups}
    onToggleGroup={toggleGroup}
    {followedByDatabase}
    {followedByInstance}
    {onScripts}
    onReadNow={ro ? undefined : onReadNow}
    onOpen={openDatabase}
    onEvents={(row) => onDrill?.(row.instance_id, row.database_name)}
  >
    {#snippet detail(row)}
      {#if selectedDatabase && selectedDatabase.key === row.key}
        <div class="database-detail">
          <div class="detail-head">
            <h3 class="detail-title">
              {t("databases.detailTitle", { database: selectedDatabase.database_name })}
            </h3>
            <span class="detail-meta">
              {t("databases.detailMeta", {
                instance: selectedDatabase.instance_id,
                tables: tables === null ? "…" : fmtNumber(tableRows.length),
              })}
            </span>
            {#if selectedCategories.length > 0}
              <span class="detail-cats">
                <span class="c-faint">{t("databases.auditedCategories")}</span>
                {#each selectedCategories as category (category)}
                  <span class={"cat-tag cat-" + category}>{categoryLabel(category)}</span>
                {/each}
              </span>
            {/if}
          </div>

          <p class="audit-note">{t("databases.generalAuditNote")}</p>
          {#if missingCategories.length > 0}
            <p class="audit-warning" role="status">
              {t("databases.missingCategories", { categories: missingCategories.join(", ") })}
            </p>
          {/if}

          <section class="row-counts-panel" aria-label={t("rowCounts.aria", { database: selectedDatabase.database_name })}>
            <div class="row-counts-head">
              <label class="check row-counts-toggle">
                <input
                  type="checkbox"
                  checked={rowCountState !== "off"}
                  disabled={ro || rowCountsBusy}
                  title={ro ? t("auth.needsAdmin") : undefined}
                  onchange={toggleRowCounts}
                />
                <span>{t("rowCounts.toggle")}</span>
              </label>
              <span class={"row-counts-chip " + rowCountState}>{t("rowCounts." + rowCountState)}</span>
              {#if rowCountState === "applied" && selectedRowCount?.last_batch_at}
                <span class="row-counts-last">
                  {t("rowCounts.lastBatch")}
                  <time
                    datetime={selectedRowCount.last_batch_at}
                    title={fmtExact(selectedRowCount.last_batch_at)}
                  >{fmtRelative(selectedRowCount.last_batch_at, now)}</time>
                </span>
              {/if}
              {#if rowCountState !== "off"}
                <button
                  type="button"
                  class="copy-btn"
                  disabled={ro || scriptBusy}
                  title={ro ? t("auth.needsAdmin") : undefined}
                  onclick={downloadRowCountsScript}
                >{scriptBusy ? t("rowCounts.scriptBusy") : t("rowCounts.scriptDownload")}</button>
              {/if}
            </div>
            <p class="audit-note row-counts-cost">{t("rowCounts.costWarning")}</p>
            {#if rowCountState === "pending"}
              <p class="audit-warning row-counts-pending" role="status">{t("rowCounts.pendingInstructions")}</p>
            {/if}
            <p class="audit-note row-counts-disable">{t("rowCounts.disableNote")}</p>
            {#if scriptSaved}
              <p class="form-ok" role="status">{t("rowCounts.scriptSaved", { file: scriptSaved })}</p>
            {/if}
            {#if rowCountsError}
              <div class="error-banner" role="alert">
                <span>{rowCountsError}</span>
                <button type="button" class="copy-btn" onclick={loadRowCounts}>{t("common.retry")}</button>
                <button type="button" class="copy-btn" onclick={() => (rowCountsError = "")}>{t("common.dismiss")}</button>
              </div>
            {/if}
            {#if scriptError}
              <div class="error-banner" role="alert">
                <span>{scriptError}</span>
                <button type="button" class="copy-btn" onclick={() => (scriptError = "")}>{t("common.dismiss")}</button>
              </div>
            {/if}
          </section>

          {#if actionError}
            <div class="error-banner" role="alert">
              <span>{actionError}</span>
              <button type="button" class="copy-btn" onclick={() => (actionError = "")}>
                {t("common.dismiss")}
              </button>
            </div>
          {/if}
          {#if followedError}
            <div class="error-banner" role="alert">
              <span>{followedError}</span>
              <button type="button" class="copy-btn" onclick={loadFollowed} disabled={followedLoading}>
                {t("common.retry")}
              </button>
            </div>
          {/if}
          {#if tablesError}
            <div class="error-banner" role="alert">
              <span>{tablesError}</span>
              <button
                type="button"
                class="copy-btn"
                onclick={() => loadTables({ preserve: true })}
                disabled={tablesLoading}
              >
                {t("common.retry")}
              </button>
            </div>
          {/if}

          <div class="detail-grid">
            <div class="detail-col">
              <div class="detail-box">
                <div class="box-head">
                  <h4>{t("tables.boxTitle", { database: selectedDatabase.database_name })}</h4>
                  <span class="c-faint">
                    {tables === null ? "…" : fmtNumber(filteredTables.length) + " / " + fmtNumber(tableRows.length)}
                  </span>
                  <span class="box-tools">
                    <label class="f">
                      <span class="f-label">{t("tables.searchLabel")}</span>
                      <input
                        type="search"
                        value={tableQuery}
                        placeholder={t("tables.searchPlaceholder")}
                        aria-label={t("tables.searchAria")}
                        autocomplete="off"
                        spellcheck="false"
                        oninput={(event) => (tableQuery = event.currentTarget.value)}
                      />
                    </label>
                    <label class="f">
                      <span class="f-label">{t("tables.followFilter")}</span>
                      <select
                        aria-label={t("tables.followFilter")}
                        value={followFilter}
                        onchange={(event) => (followFilter = event.currentTarget.value)}
                      >
                        <option value="all">{t("tables.filterAll")}</option>
                        <option value="followed">{t("tables.filterFollowed")}</option>
                      </select>
                    </label>
                  </span>
                </div>

                <div class="tables-wrap">
                  <table class="deck tables-deck" aria-busy={tablesLoading}>
                    <caption class="sr-only">{t("tables.caption")}</caption>
                    <thead>
                      <tr>
                        <th><span class="sr-only">{t("tables.thExpand")}</span></th>
                        <th>{t("tables.thTable")}</th>
                        <th class="num">{t("tables.thColumns")}</th>
                        <th>{t("tables.thClassification")}</th>
                        <th>{t("tables.thFollowed")}</th>
                        <th class="col-actions">{t("tables.thActions")}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {#if tables === null && tablesLoading}
                        {#each Array.from({ length: 4 }) as _, index (index)}
                          <tr class="skeleton-row" aria-hidden="true">
                            {#each Array.from({ length: 6 }) as _, cell (cell)}
                              <td><span class="skeleton-bar short"></span></td>
                            {/each}
                          </tr>
                        {/each}
                      {:else if tables === null}
                        <tr class="empty-row">
                          <td colspan="6">
                            <p>{t("tables.unable")}</p>
                            <p>{t("common.retryHint")}</p>
                          </td>
                        </tr>
                      {:else if tableRows.length === 0}
                        <tr class="empty-row">
                          <td colspan="6">
                            {#if !selectedDatabase.hasInventory}
                              <p>{t("tables.emptyNoInventory")}</p>
                              <p>{t("tables.emptyNoInventoryHint")}</p>
                              <button
                                type="button"
                                onclick={() =>
                                  onDrill?.(
                                    selectedDatabase.instance_id,
                                    selectedDatabase.database_name
                                  )}
                              >
                                {t("common.viewEvents")}
                              </button>
                            {:else}
                              <p>{t("tables.empty")}</p>
                            {/if}
                          </td>
                        </tr>
                      {:else if filteredTables.length === 0}
                        <tr class="empty-row">
                          <td colspan="6">
                            <p>{t("tables.noMatch")}</p>
                            <button
                              type="button"
                              onclick={() => {
                                tableQuery = "";
                                followFilter = "all";
                              }}
                            >
                              {t("tables.clearFilters")}
                            </button>
                          </td>
                        </tr>
                      {:else}
                        {#each filteredTables as table, index (table.key)}
                          <tr class="table-row" class:is-selected={selectedFollowedKey === table.key}>
                            <td class="gutter">
                              <button
                                type="button"
                                class="expand-btn"
                                aria-expanded={expandedKey === table.key}
                                aria-controls={expandedKey === table.key ? "table-cols-" + index : undefined}
                                aria-label={t("tables.toggleColumnsAria", { table: tableRef(table) })}
                                onclick={() => toggleExpand(table.key)}
                              >{expandedKey === table.key ? "▾" : "▸"}</button>
                            </td>
                            <td class="c-action">
                              <button
                                type="button"
                                class="table-name-btn"
                                aria-expanded={expandedKey === table.key}
                                aria-controls={expandedKey === table.key ? "table-cols-" + index : undefined}
                                title={table.followed
                                  ? t("tables.openFollowedTableTitle", { table: tableRef(table) })
                                  : t("tables.openTableTitle", { table: tableRef(table) })}
                                onclick={() => activateTable(table)}
                              >{tableRef(table)}</button>
                              {#if table.followed?.label}
                                <span class="table-label-badge">{table.followed.label}</span>
                              {/if}
                            </td>
                            <td class="num c-faint">{fmtNumber(columnCount(table))}</td>
                            <td>
                              {#if classificationLabels(table).length > 0}
                                <span class="classification-list">
                                  {#each classificationLabels(table) as label (label)}
                                    <span class="classification-badge">{label}</span>
                                  {/each}
                                </span>
                              {:else}
                                <span class="c-faint">—</span>
                              {/if}
                            </td>
                            <td>
                              {#if table.followed}
                                <span class={"followed-badge " + followedStatus(table)}>
                                  {t("tables.followed." + followedStatus(table))}
                                </span>
                              {:else}
                                <span class="followed-badge none">{t("tables.followed.none")}</span>
                              {/if}
                            </td>
                            <td class="col-actions">
                              <span class="row-actions">
                                {#if confirmingKey === table.key}
                                  <span role="alert" class="confirm-text">
                                    {t("tables.confirmUnfollow", { table: tableRef(table) })}
                                  </span>
                                  <button
                                    type="button"
                                    class="copy-btn danger"
                                    disabled={ro || unfollowBusy === table.key}
                                    onclick={() => unfollow(table)}
                                  >{unfollowBusy === table.key ? t("tables.unfollowing") : t("common.confirm")}</button>
                                  <button
                                    type="button"
                                    class="copy-btn"
                                    disabled={unfollowBusy === table.key}
                                    onclick={() => (confirmingKey = null)}
                                  >{t("common.cancel")}</button>
                                {:else}
                                  <button
                                    type="button"
                                    class="copy-btn"
                                    disabled={ro}
                                    title={ro
                                      ? t("auth.needsAdmin")
                                      : table.followed
                                        ? t("tables.editFollowTitle", { table: tableRef(table) })
                                        : t("tables.followTitle", { table: tableRef(table) })}
                                    aria-expanded={editingKey === table.key}
                                    aria-controls={editingKey === table.key ? "table-follow-" + index : undefined}
                                    onclick={() => openFollowForm(table)}
                                  >{table.followed ? t("tables.editFollow") : t("tables.follow")}</button>
                                  {#if table.followed}
                                    <button
                                      type="button"
                                      class="copy-btn danger"
                                      disabled={ro}
                                      title={ro ? t("auth.needsAdmin") : undefined}
                                      onclick={() => {
                                        confirmingKey = table.key;
                                        editingKey = null;
                                        formErrors = {};
                                        formError = "";
                                      }}
                                    >{t("tables.unfollow")}</button>
                                  {/if}
                                {/if}
                              </span>
                            </td>
                          </tr>

                          {#if editingKey === table.key}
                            <tr class="detail-row follow-form-row" id={"table-follow-" + index}>
                              <td colspan="6">
                                <form
                                  class="follow-form form-grid"
                                  onsubmit={saveFollow}
                                  novalidate
                                  bind:this={followFormEl}
                                >
                                  <h3 class="follow-form-title wide">
                                    {t("tables.followFormTitle", { table: tableRef(table) })}
                                  </h3>
                                  <label class="fld wide">
                                    <span>{t("tables.labelLabel")}</span>
                                    <input
                                      type="text"
                                      value={formLabel}
                                      placeholder={t("tables.labelPlaceholder")}
                                      aria-invalid={labelError ? "true" : undefined}
                                      aria-describedby={labelError ? "follow-label-error" : undefined}
                                      oninput={(event) => {
                                        formLabel = event.currentTarget.value;
                                        clearFormError("label");
                                      }}
                                    />
                                    <small>{t("tables.labelCounter", { count: labelCount })}</small>
                                    {#if labelError}
                                      <em id="follow-label-error" class="fld-err" role="alert">{labelError}</em>
                                    {/if}
                                  </label>
                                  {#if formError}
                                    <p class="form-error wide" role="alert">{formError}</p>
                                  {/if}
                                  <div class="form-actions wide">
                                    <button type="submit" class="copy-btn primary" disabled={saving}>
                                      {saving ? t("tables.saving") : t("common.save")}
                                    </button>
                                    <button
                                      type="button"
                                      class="copy-btn"
                                      disabled={saving}
                                      onclick={closeFollowForm}
                                    >{t("common.cancel")}</button>
                                  </div>
                                </form>
                              </td>
                            </tr>
                          {/if}

                          {#if expandedKey === table.key}
                            <tr class="detail-row" id={"table-cols-" + index}>
                              <td colspan="6">
                                <div class="table-columns">
                                  <h3 class="preview-subtitle">
                                    {t("tables.columnsTitle", { count: fmtNumber(columnCount(table)) })}
                                  </h3>
                                  {#if table.columns.length === 0}
                                    <p class="c-faint preview-state">{t("tables.noColumns")}</p>
                                  {:else}
                                    <div class="columns-wrap">
                                      <table class="deck columns-deck">
                                        <caption class="sr-only">
                                          {t("tables.columnsCaption", { table: tableRef(table) })}
                                        </caption>
                                        <thead>
                                          <tr>
                                            <th scope="col">{t("tables.thColName")}</th>
                                            <th scope="col">{t("tables.thColType")}</th>
                                            <th scope="col">{t("tables.thColNullable")}</th>
                                            <th scope="col">{t("tables.thColComputed")}</th>
                                            <th scope="col">{t("tables.thColLabel")}</th>
                                            <th scope="col">{t("tables.thColInfoType")}</th>
                                            <th scope="col">{t("tables.thColRank")}</th>
                                          </tr>
                                        </thead>
                                        <tbody>
                                          {#each table.columns as col, ci (ci)}
                                            <tr>
                                              <td class="c-action">{col.name || "—"}</td>
                                              <td class="c-dim">{col.data_type || "—"}</td>
                                              <td class="c-dim">
                                                {col.nullable ? t("common.yes") : t("common.no")}
                                              </td>
                                              <td class="c-dim">
                                                {col.is_computed ? t("common.yes") : t("common.no")}
                                              </td>
                                              <td class="c-dim">{col.sensitivity_label || "—"}</td>
                                              <td class="c-dim">
                                                {col.sensitivity_information_type || "—"}
                                              </td>
                                              <td class="c-faint">{col.sensitivity_rank || "—"}</td>
                                            </tr>
                                          {/each}
                                        </tbody>
                                      </table>
                                    </div>
                                  {/if}
                                </div>
                              </td>
                            </tr>
                          {/if}
                        {/each}
                      {/if}
                    </tbody>
                  </table>
                </div>

                <p class="box-note">{t("tables.generalAuditBoxNote")}</p>
              </div>

              {#if selectedTable}
                {#key selectedTable.key}
                  <TablePanel
                    table={selectedTable}
                    instanceId={selectedDatabase.instance_id}
                    databaseName={selectedDatabase.database_name}
                    {now}
                    {refreshToken}
                    onViewEvents={(object) =>
                      onDrill?.(
                        selectedDatabase.instance_id,
                        selectedDatabase.database_name,
                        object
                      )}
                    onClose={() => (selectedFollowedKey = null)}
                  />
                {/key}
              {/if}
            </div>

            <div class="detail-col">
              <div class="detail-box">
                <div class="box-head">
                  <h4>{t("procedures.boxTitle")}</h4>
                  <span class="c-faint">{fmtNumber(followedProcedures.length)}</span>
                </div>
                {#if followedLoading && followedAll === null}
                  <p class="c-faint preview-state" role="status">{t("procedures.loading")}</p>
                {:else if followedProcedures.length === 0}
                  <p class="c-faint preview-state">{t("procedures.empty")}</p>
                {:else}
                  <div class="procedure-list">
                    {#each followedProcedures as procedure (procedureKey(procedure))}
                      <FollowedProcedure
                        {procedure}
                        {now}
                        {refreshToken}
                        {ro}
                        unfollowing={unfollowBusy === procedureKey(procedure)}
                        onViewEvents={(proc) =>
                          onDrill?.(
                            proc.instance_id,
                            proc.database_name,
                            (proc.schema_name || "") + "." + (proc.table_name || "")
                          )}
                        onUnfollow={unfollowProcedure}
                      />
                    {/each}
                  </div>
                {/if}
              </div>

              <div class="detail-box">
                <div class="box-head">
                  <h4>{t("procedures.followTitle")}</h4>
                </div>
                <form
                  class="procedure-form"
                  aria-label={t("procedures.formAria")}
                  onsubmit={followProcedure}
                  novalidate
                >
                  <label class="f proc-schema">
                    <span class="f-label">{t("procedures.schemaLabel")}</span>
                    <input
                      type="text"
                      value={procSchema}
                      aria-label={t("procedures.schemaLabel")}
                      autocomplete="off"
                      spellcheck="false"
                      oninput={(event) => {
                        procSchema = event.currentTarget.value;
                        procError = "";
                      }}
                    />
                  </label>
                  <label class="f proc-name">
                    <span class="f-label">{t("procedures.nameLabel")}</span>
                    <input
                      type="text"
                      value={procName}
                      placeholder={t("procedures.namePlaceholder")}
                      aria-label={t("procedures.nameLabel")}
                      autocomplete="off"
                      spellcheck="false"
                      oninput={(event) => {
                        procName = event.currentTarget.value;
                        procError = "";
                      }}
                    />
                  </label>
                  <button type="submit" class="copy-btn primary" disabled={ro || procSaving}>
                    {procSaving ? t("procedures.saving") : t("procedures.follow")}
                  </button>
                </form>
                {#if procError}
                  <p class="form-error" role="alert">{procError}</p>
                {/if}
                <p class="box-note">{t("procedures.formNote")}</p>
              </div>
            </div>
          </div>
        </div>
      {/if}
    {/snippet}
  </DatabasesTable>
</div>
