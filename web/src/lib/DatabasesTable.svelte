<script>
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";

  let {
    rows,
    loading,
    now,
    selectedKey = null,
    query = "",
    onOpen,
    onEvents,
  } = $props();

  const skeletonRows = Array.from({ length: 6 });
  const skeletonCells = Array.from({ length: 8 });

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
            {#each skeletonCells as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="8">
            <p>{t("databases.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="8">
            {#if query.trim()}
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
              {#if !row.hasInventory}
                <span class="no-inventory-badge">{t("databases.noInventory")}</span>
              {/if}
            </td>
            <td class="num c-faint">
              {row.hasInventory ? fmtNumber(row.tables || 0) : "—"}
            </td>
            <td class="num c-faint">
              {row.hasInventory ? fmtNumber(row.columns || 0) : "—"}
            </td>
            <td>
              {#if row.hasInventory && row.updated_at}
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
