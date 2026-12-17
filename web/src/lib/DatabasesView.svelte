<script>
  import { onDestroy, onMount, tick, untrack } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import { FOLLOWED_ACTIONS } from "./constants.js";
  import { fmtNumber } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import DatabasesTable from "./DatabasesTable.svelte";
  import TablePanel from "./TablePanel.svelte";

  let ro = $derived(auth.role === "viewer");

  let {
    databases = null,
    eventsLoading = false,
    now = Date.now(),
    refreshToken = 0,
    onDrill,
    onCount,
  } = $props();

  function dbKey(instanceId, databaseName) {
    return instanceId + "\u0000" + databaseName;
  }

  function tableKey(table) {
    return dbKey(table.schema_name, table.table_name);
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

  let dbSearch = $state("");
  let selectedDb = $state(null);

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

  let formActions = $state([]);
  let formLabel = $state("");
  let formErrors = $state({});
  let formError = $state("");
  let saving = $state(false);
  let followFormEl = $state();

  let scriptBusy = $state(false);
  let scriptError = $state("");
  let scriptSaved = $state("");

  let lastToken = untrack(() => refreshToken);

  let mergedRows = $derived.by(() => {
    const map = new Map();
    for (const raw of Array.isArray(inventoryDatabases) ? inventoryDatabases : []) {
      if (!raw || !raw.instance_id || !raw.database_name) continue;
      const key = dbKey(raw.instance_id, raw.database_name);
      map.set(key, {
        key,
        instance_id: raw.instance_id,
        database_name: raw.database_name,
        tables: asNumber(raw.tables, 0),
        columns: asNumber(raw.columns, 0),
        updated_at: raw.updated_at || "",
        hasInventory: true,
        event_count: null,
        last_event_at: null,
      });
    }
    for (const raw of Array.isArray(databases) ? databases : []) {
      if (!raw || !raw.instance_id || !raw.database_name) continue;
      const key = dbKey(raw.instance_id, raw.database_name);
      const existing = map.get(key);
      if (existing) {
        existing.event_count = asNumber(raw.event_count, 0);
        existing.last_event_at = raw.last_event_at || null;
      } else {
        map.set(key, {
          key,
          instance_id: raw.instance_id,
          database_name: raw.database_name,
          tables: null,
          columns: null,
          updated_at: "",
          hasInventory: false,
          event_count: asNumber(raw.event_count, 0),
          last_event_at: raw.last_event_at || null,
        });
      }
    }
    return Array.from(map.values()).sort(
      (a, b) =>
        a.instance_id.localeCompare(b.instance_id) ||
        a.database_name.localeCompare(b.database_name)
    );
  });

  let filteredDatabases = $derived.by(() => {
    const q = dbSearch.trim().toLowerCase();
    if (!q) return mergedRows;
    return mergedRows.filter(
      (row) =>
        row.instance_id.toLowerCase().includes(q) ||
        row.database_name.toLowerCase().includes(q)
    );
  });

  let selectedDatabase = $derived(
    selectedDb ? mergedRows.find((row) => row.key === selectedDb.key) || selectedDb : null
  );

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
    formActions = [];
    formLabel = "";
    formErrors = {};
    formError = "";
    saving = false;
    scriptError = "";
    scriptSaved = "";
    tables = null;
    loadTables();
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
    const existing = Array.isArray(table.followed?.actions) ? table.followed.actions : [];
    formActions = existing.length
      ? FOLLOWED_ACTIONS.filter((action) => existing.includes(action))
      : [...FOLLOWED_ACTIONS];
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

  function toggleFormAction(action, checked) {
    formActions = checked
      ? [...new Set([...formActions, action])]
      : formActions.filter((item) => item !== action);
    clearFormError("actions");
  }

  async function saveFollow(event) {
    event.preventDefault();
    if (ro || !selectedDb || !editingTable || saving) return;
    const actions = FOLLOWED_ACTIONS.filter((action) => formActions.includes(action));
    const errors = {};
    if (actions.length === 0) errors.actions = t("tables.actionsRequired");
    formErrors = errors;
    formError = "";
    if (labelTooLong || Object.keys(errors).length > 0) return;
    saving = true;
    try {
      await apiJSON("/api/followed-tables", {
        method: "POST",
        body: {
          instance_id: selectedDb.instance_id,
          database_name: selectedDb.database_name,
          schema_name: editingTable.schema_name,
          table_name: editingTable.table_name,
          actions,
          label: trimmedLabel,
        },
      });
      editingKey = null;
      formErrors = {};
      await loadTables({ preserve: true });
    } catch (err) {
      const message = errMsg(err);
      const lower = message.toLowerCase();
      if (lower.includes("not found in inventory")) {
        formError = t("tables.errTableNotFound");
      } else if (lower.includes("label")) {
        formErrors = { ...formErrors, label: t("tables.labelTooLong") };
      } else if (lower.includes("invalid action")) {
        formErrors = { ...formErrors, actions: t("tables.actionsRequired") };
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
      await loadTables({ preserve: true });
    } catch (err) {
      actionError = t("tables.unfollowFailed") + ": " + errMsg(err);
    } finally {
      unfollowBusy = null;
    }
  }

  async function downloadScript() {
    if (ro || !selectedDb || scriptBusy) return;
    const db = selectedDb;
    const stillSelected = () => selectedDb?.key === db.key;
    scriptBusy = true;
    scriptError = "";
    scriptSaved = "";
    const params = new URLSearchParams();
    params.set("instance_id", db.instance_id);
    params.set("database_name", db.database_name);
    try {
      const { blob, filename } = await apiDownload(
        "/api/followed-tables/script?" + params.toString()
      );
      if (!stillSelected()) return;
      const fallback = "sqlaudit-" + db.database_name + "-tablas.sql";
      const saved = await downloadBlob(filename || fallback, blob);
      if (!saved || !stillSelected()) return;
      scriptSaved = saved.filename || filename || fallback;
    } catch (err) {
      if (!stillSelected()) return;
      if (err?.status === 404 && errMsg(err).toLowerCase().includes("no followed tables")) {
        scriptError = t("tables.scriptNoFollowed");
      } else {
        scriptError = t("tables.scriptFailed") + ": " + errMsg(err);
      }
    } finally {
      scriptBusy = false;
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
      if (selectedDb) loadTables({ preserve: true });
    }
  });

  onMount(() => {
    loadInventory();
  });

  onDestroy(() => {
    inventorySeq++;
    inventoryAbort?.abort();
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
    </span>
  </div>

  <DatabasesTable
    rows={inventoryDatabases === null && inventoryLoading ? null : filteredDatabases}
    loading={inventoryLoading || eventsLoading}
    {now}
    selectedKey={selectedDb?.key ?? null}
    query={dbSearch}
    onOpen={openDatabase}
    onEvents={(row) => onDrill?.(row.instance_id, row.database_name)}
  />

  {#if selectedDatabase}
    <div class="section-head">
      <h2 class="section-title">
        {t("tables.databaseHeader", {
          instance: selectedDatabase.instance_id,
          database: selectedDatabase.database_name,
        })}
      </h2>
      <span class="section-tools">
        {#if !selectedDatabase.hasInventory}
          <span class="no-inventory-badge">{t("databases.noInventory")}</span>
        {/if}
        <button
          type="button"
          class="copy-btn"
          disabled={ro || scriptBusy}
          title={ro ? t("auth.needsAdmin") : t("tables.scriptTitle")}
          onclick={downloadScript}
        >
          {scriptBusy ? t("tables.scriptBusy") : t("tables.scriptButton")}
        </button>
      </span>
    </div>

    {#if scriptError}
      <div class="error-banner" role="alert">
        <span>{scriptError}</span>
        <button type="button" class="copy-btn" onclick={() => (scriptError = "")}>
          {t("common.dismiss")}
        </button>
      </div>
    {/if}
    {#if scriptSaved}
      <p class="form-ok" role="status">
        {t("tables.scriptSaved", { name: scriptSaved })}
      </p>
    {/if}

    <div class="section-head">
      <h2 class="section-title">
        {t("tables.listTitle", {
          shown: tables === null ? "…" : fmtNumber(filteredTables.length),
          total: tables === null ? "…" : fmtNumber(tableRows.length),
        })}
      </h2>
      <span class="section-tools">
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

    {#if actionError}
      <div class="error-banner" role="alert">
        <span>{actionError}</span>
        <button type="button" class="copy-btn" onclick={() => (actionError = "")}>
          {t("common.dismiss")}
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

    <div class="table-wrap">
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
            {#each Array.from({ length: 5 }) as _, index (index)}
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
                      <fieldset class="fld-group wide">
                        <legend>{t("tables.actionsLabel")}</legend>
                        {#each FOLLOWED_ACTIONS as action (action)}
                          <label class="check">
                            <input
                              type="checkbox"
                              checked={formActions.includes(action)}
                              onchange={(event) =>
                                toggleFormAction(action, event.currentTarget.checked)}
                            />
                            <span>{action}</span>
                          </label>
                        {/each}
                        {#if formErrors.actions}
                          <em class="fld-err">{formErrors.actions}</em>
                        {/if}
                      </fieldset>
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
  {/if}
</div>
