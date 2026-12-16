<script>
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";

  let { rows, loading, now, onDrill } = $props();

  const skeletonRows = Array.from({ length: 5 });

  function rowKeydown(event, action) {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      action();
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
        <th class="num">{t("databases.thEvents")}</th>
        <th>{t("databases.thLastEvent")}</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 4 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="4">
            <p>{t("databases.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="4">
            <p>{t("databases.none")}</p>
            <p>{t("databases.noneHint")}</p>
          </td>
        </tr>
      {:else}
        {#each rows as row (row.instance_id + ":" + row.database_name)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            tabindex="0"
            title={t("databases.openAuditFor", { instance: row.instance_id, database: row.database_name })}
            onclick={() => onDrill(row.instance_id, row.database_name)}
            onkeydown={(event) =>
              rowKeydown(event, () => onDrill(row.instance_id, row.database_name))}
          >
            <td class="c-action">{row.instance_id || "—"}</td>
            <td class="c-principal">{row.database_name || "—"}</td>
            <td class="num c-faint">{fmtNumber(row.event_count || 0)}</td>
            <td>
              {#if row.last_event_at}
                <time datetime={row.last_event_at} title={fmtExact(row.last_event_at)}>
                  {fmtRelative(row.last_event_at, now)}
                </time>
              {:else}
                <span class="c-faint">—</span>
              {/if}
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
