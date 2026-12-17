<script>
  import { untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { PREVIEW_RANGES as SUMMARY_RANGES } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";

  let {
    table,
    instanceId,
    databaseName,
    now = Date.now(),
    refreshToken = 0,
    onViewEvents,
    onClose,
  } = $props();

  let range = $state("24h");
  let summary = $state(null);
  let loading = $state(true);
  let error = $state("");
  let seq = 0;

  let tableName = $derived(table.schema_name + "." + table.table_name);
  let followed = $derived(table.followed || null);
  let status = $derived(followed?.status === "covered" ? "covered" : "pending");
  let label = $derived(typeof followed?.label === "string" ? followed.label : "");

  let actionRows = $derived(
    (Array.isArray(summary?.by_action) ? summary.by_action : []).filter(
      (row) => row && typeof row === "object"
    )
  );
  let principalRows = $derived(
    (Array.isArray(summary?.by_principal) ? summary.by_principal : []).filter(
      (row) => row && typeof row === "object"
    )
  );
  let actionMax = $derived(maxCount(actionRows));
  let principalMax = $derived(maxCount(principalRows));

  function rowCount(row) {
    const n = Number(row?.count);
    return Number.isFinite(n) ? n : 0;
  }

  function maxCount(rows) {
    return rows.reduce((max, row) => Math.max(max, rowCount(row)), 0);
  }

  function rowLabel(row, field) {
    const value = row?.[field];
    return typeof value === "string" && value ? value : "—";
  }

  function barWidth(count, max) {
    const n = Number(count) || 0;
    if (!(max > 0) || n <= 0) return 0;
    return Math.max(2, Math.min(100, Math.round((n / max) * 100)));
  }

  async function loadSummary(rangeValue) {
    const mySeq = ++seq;
    loading = true;
    error = "";
    try {
      const params = new URLSearchParams();
      params.set("instance_id", instanceId || "");
      params.set("database_name", databaseName || "");
      params.set("schema_name", table.schema_name || "");
      params.set("table_name", table.table_name || "");
      params.set("range", rangeValue);
      const data = await apiJSON("/api/followed-tables/summary?" + params.toString());
      if (mySeq !== seq) return;
      summary = {
        range: typeof data?.range === "string" ? data.range : rangeValue,
        events: Number.isFinite(Number(data?.events)) ? Number(data.events) : 0,
        last_event_at: data?.last_event_at || null,
        by_action: Array.isArray(data?.by_action) ? data.by_action : [],
        by_principal: Array.isArray(data?.by_principal) ? data.by_principal : [],
      };
    } catch (err) {
      if (mySeq !== seq) return;
      summary = null;
      error = t("panel.loadFailed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (mySeq === seq) loading = false;
    }
  }

  $effect(() => {
    const currentRange = range;
    void refreshToken;
    void instanceId;
    void databaseName;
    void table?.schema_name;
    void table?.table_name;
    untrack(() => loadSummary(currentRange));
  });

  function setRange(next) {
    if (next === range) return;
    range = next;
  }
</script>

<section class="panel table-panel" aria-labelledby="table-panel-title" aria-busy={loading}>
  <header class="panel-head">
    <h2 id="table-panel-title">
      {t("panel.title", { table: tableName })}
      {#if label}<span class="table-label-badge">{label}</span>{/if}
    </h2>
    <span class="panel-actions">
      <span class={"followed-badge " + status}>{t("tables.followed." + status)}</span>
      {#if onClose}
        <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")}</button>
      {/if}
    </span>
  </header>

  {#if status === "pending"}
    <p class="pending-hint" role="status">{t("panel.pendingHint")}</p>
  {/if}

  <div class="preview-toolbar">
    <div class="preview-ranges" role="group" aria-label={t("panel.rangeAria")}>
      {#each SUMMARY_RANGES as r (r)}
        <button
          type="button"
          class="preview-range"
          aria-pressed={range === r}
          onclick={() => setRange(r)}
        >{t("rangeShort." + r)}</button>
      {/each}
    </div>
    <button
      type="button"
      class="copy-btn primary"
      onclick={() => onViewEvents?.(tableName)}
    >{t("common.viewEvents")}</button>
  </div>

  {#if error}
    <div class="error-banner preview-state" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={() => loadSummary(range)} disabled={loading}>
        {t("common.retry")}
      </button>
    </div>
  {:else if loading && !summary}
    <p class="c-faint preview-state" role="status">{t("panel.loading")}</p>
  {:else if summary}
    <div class="panel-summary">
      <div class="summary-stat">
        <span class="summary-label">{t("panel.events")}</span>
        <span class="summary-value">{fmtNumber(summary.events || 0)}</span>
      </div>
      <div class="summary-stat">
        <span class="summary-label">{t("panel.lastEvent")}</span>
        <span class="summary-value">
          {#if summary.last_event_at}
            <time datetime={summary.last_event_at} title={fmtExact(summary.last_event_at)}>
              {fmtRelative(summary.last_event_at, now)}
            </time>
          {:else}
            <span class="c-faint">—</span>
          {/if}
        </span>
      </div>
    </div>

    <div class="summary-lists">
      <div class="summary-list">
        <h3 class="preview-subtitle">{t("panel.byAction")}</h3>
        {#if actionRows.length === 0}
          <p class="c-faint preview-state">{t("panel.emptyRange")}</p>
        {:else}
          <ul class="summary-bars">
            {#each actionRows as row, index (index)}
              <li class="summary-bar-row">
                <span class="summary-bar-label" title={rowLabel(row, "action")}>
                  {rowLabel(row, "action")}
                </span>
                <span class="summary-bar-track" aria-hidden="true">
                  <span
                    class="summary-bar-fill"
                    style={"width: " + barWidth(rowCount(row), actionMax) + "%"}
                  ></span>
                </span>
                <span class="summary-bar-count">{fmtNumber(rowCount(row))}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      <div class="summary-list">
        <h3 class="preview-subtitle">{t("panel.byPrincipal")}</h3>
        {#if principalRows.length === 0}
          <p class="c-faint preview-state">{t("panel.emptyRange")}</p>
        {:else}
          <ul class="summary-bars">
            {#each principalRows as row, index (index)}
              <li class="summary-bar-row">
                <span class="summary-bar-label" title={rowLabel(row, "principal")}>
                  {rowLabel(row, "principal")}
                </span>
                <span class="summary-bar-track" aria-hidden="true">
                  <span
                    class="summary-bar-fill"
                    style={"width: " + barWidth(rowCount(row), principalMax) + "%"}
                  ></span>
                </span>
                <span class="summary-bar-count">{fmtNumber(rowCount(row))}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    </div>
  {:else}
    <p class="c-faint preview-state">{t("panel.emptyRange")}</p>
  {/if}
</section>
