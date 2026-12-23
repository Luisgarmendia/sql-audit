<script>
  import { fmtDateTime, fmtExact, fmtNumber, fmtRelative, fmtUtc } from "./format.js";
  import { t } from "./i18n.svelte.js";

  let {
    rows,
    loading,
    now,
    selectedKey = null,
    query = "",
    onOpen,
    onEvents,
    showState = false,
    filtered = false,
    onScripts,
    onReadNow,
  } = $props();

  let columns = $derived(showState ? 9 : 8);

  const skeletonRows = Array.from({ length: 6 });

  function rowKeydown(event, row) {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      onOpen?.(row);
    }
  }
</script>

<div class="table-wrap">
  <table class="deck databases-deck" aria-busy={loading}>
    <caption class="sr-only">
      {t("databases.caption")}
    </caption>
    <thead>
      <tr>
        <th>{t("databases.thInstance")}</th>
        <th>{t("databases.thDatabase")}</th>
        {#if showState}<th>{t("databases.thState")}</th>{/if}
        <th class="num">{t("databases.thTables")}</th>
        <th class="num">{t("databases.thColumns")}</th>
        <th>{t("databases.thUpdated")}</th>
        <th class="num">{t("databases.thEvents")}</th>
        <th>{t("databases.thLastEvent")}</th>
        <th class="col-actions">{t("databases.thActions")}</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: columns }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan={columns}>
            <p>{t("databases.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan={columns}>
            {#if query.trim() || filtered}
              <p>{t("databases.noMatch")}</p>
              <p>{t("databases.noMatchHint")}</p>
            {:else}
              <p>{t("databases.none")}</p>
              <p>{t("databases.noneHint")}</p>
            {/if}
          </td>
        </tr>
      {:else}
        {#each rows as row (row.key)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            class:is-selected={selectedKey === row.key}
            tabindex="0"
            title={t("databases.openTablesFor", {
              instance: row.instance_id,
              database: row.database_name,
            })}
            onclick={(event) => {
              if (event.target?.closest?.("button, a")) return;
              onOpen?.(row);
            }}
            onkeydown={(event) => rowKeydown(event, row)}
          >
            <td class="c-action">{row.instance_id || "—"}</td>
            <td class="c-principal">
              {row.database_name || "—"}
              {#if !row.hasInventory && !showState}
                <span class="no-inventory-badge">{t("databases.noInventory")}</span>
              {/if}
            </td>
            {#if showState}
              <td class="state-cell">
                {#if row.status}
                  <span class={"followed-badge " + (row.status === "read" ? "covered" : row.status === "system" || row.status === "not_listed" || row.status === "unknown" ? "none" : "pending")}>
                    {t("databases.state." + row.status)}
                  </span>
                  {#if row.status !== "read"}
                    <span class="advice">{t("databases.advice." + row.status)}</span>
                  {/if}
                  {#if row.status === "no_permission" && onScripts}
                    <button type="button" class="copy-btn" onclick={() => onScripts(row.instance_id)}>{t("databases.permScript")}</button>
                  {/if}
                  {#if (row.status === "no_permission" || row.status === "offline" || row.status === "error") && onReadNow}
                    <button type="button" class="copy-btn" onclick={() => onReadNow(row.instance_id)}>{t("databases.readNow")}</button>
                  {/if}
                {:else}
                  <span class="c-faint">—</span>
                {/if}
              </td>
            {/if}
            <td class="num c-faint">
              {row.hasInventory ? fmtNumber(row.tables || 0) : "—"}
            </td>
            <td class="num c-faint">
              {row.hasInventory ? fmtNumber(row.columns || 0) : "—"}
            </td>
            <td>
              {#if row.stale}
                <time class="stale" datetime={row.updated_at} title={fmtExact(row.updated_at)}>
                  {t("databases.stale", { date: fmtDateTime(row.updated_at, fmtUtc) })}
                </time>
              {:else if row.hasInventory}
                <time datetime={row.updated_at} title={fmtExact(row.updated_at)}>
                  {fmtRelative(row.updated_at, now)}
                </time>
              {:else}
                <span class="c-faint">—</span>
              {/if}
            </td>
            <td class="num c-faint">
              {typeof row.event_count === "number" ? fmtNumber(row.event_count) : "—"}
            </td>
            <td>
              {#if row.last_event_at}
                <time datetime={row.last_event_at} title={fmtExact(row.last_event_at)}>
                  {fmtRelative(row.last_event_at, now)}
                </time>
              {:else}
                <span class="c-faint">—</span>
              {/if}
            </td>
            <td class="col-actions">
              <span class="row-actions">
                <button
                  type="button"
                  class="copy-btn"
                  title={t("databases.openAuditFor", {
                    instance: row.instance_id,
                    database: row.database_name,
                  })}
                  onclick={(event) => {
                    event.stopPropagation();
                    onEvents?.(row);
                  }}
                >
                  {t("common.viewEvents")}
                </button>
              </span>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>

<style>
  .state-cell {
    min-width: 220px;
    max-width: 320px;
    white-space: normal;
  }
  .advice {
    display: block;
    margin: 2px 0;
    font-size: 10.5px;
    color: var(--muted);
  }
  .stale {
    color: var(--warn);
  }
</style>
