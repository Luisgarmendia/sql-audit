<script>
  import { categoryLabel } from "./constants.js";
  import { fmtClock, fmtExact, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { isSplitPart } from "./statementParts.js";
  import EventDetailRow from "./EventDrawer.svelte";
  import QueryChip from "./QueryChip.svelte";

  let {
    rows,
    loading,
    now,
    selectedId,
    expandedId,
    detail,
    detailLoading,
    detailError,
    hasActiveFilters,
    query,
    onClearFilters,
    onRowActivate,
    onRetryDetail,
    onOpenTimeline,
  } = $props();

  const skeletonRows = Array.from({ length: 8 });
  const skeletonCells = ["", "short", "tiny", "wide", "short", "short", "short", "short", "tiny", "tiny"];

  function rowKeydown(event, item) {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      event.stopPropagation();
      onRowActivate(item);
    }
  }
</script>

<div class="table-wrap">
  <table class="deck events-deck" aria-busy={loading}>
    <caption class="sr-only">
      {t("events.caption")}
    </caption>
    <thead>
      <tr>
        <th scope="col"><span class="sr-only">{t("events.thSelection")}</span></th>
        <th scope="col" class="col-time">{t("events.thTime")}</th>
        <th scope="col">{t("events.thCat")}</th>
        <th scope="col">{t("events.thAction")}</th>
        <th scope="col">{t("events.thPrincipal")}</th>
        <th scope="col">{t("events.thInstance")}</th>
        <th scope="col">{t("events.thDatabase")}</th>
        <th scope="col">{t("events.thHost")}</th>
        <th scope="col">{t("events.thResult")}</th>
        <th scope="col">{t("events.thSeq")}</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each skeletonCells as width, cell (cell)}
              <td class={cell === 1 ? "col-time" : ""}>
                {#if width}<span class={"skeleton-bar " + width}></span>{/if}
              </td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="10">
            <p>{t("events.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if rows.items.length === 0}
        <tr class="empty-row">
          <td colspan="10">
            {#if hasActiveFilters}
              <p>{t("events.noMatch")}</p>
              {#if query}
                <p class="empty-query">{t("events.search")} <span class="mono">“{query}”</span></p>
              {/if}
              <button type="button" onclick={onClearFilters}>{t("events.clearFilters")}</button>
            {:else}
              <p>{t("events.noneYet")}</p>
              <p>{t("events.noneYetHint")}</p>
            {/if}
          </td>
        </tr>
      {:else}
        {#each rows.items as item (item.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="event-row"
            class:is-selected={selectedId === item.id}
            data-row={item.id}
            tabindex="0"
            aria-current={selectedId === item.id ? "true" : undefined}
            aria-expanded={expandedId === item.id ? "true" : "false"}
            aria-controls={"detail-" + item.id}
            onclick={() => onRowActivate(item)}
            onkeydown={(event) => rowKeydown(event, item)}
          >
            <td class="gutter" aria-hidden="true">{selectedId === item.id ? ">" : ""}</td>
            <td class="c-time col-time">
              {#if isSplitPart(item)}
                <span class="split-part" role="img" title={t("events.splitPart")} aria-label={t("events.splitPart")}>⋯</span>
              {/if}
              <time
                datetime={item.occurred_at}
                title={fmtExact(item.occurred_at) + " · " + fmtRelative(item.occurred_at, now)}
              >
                {fmtClock(item.occurred_at)}
              </time>
            </td>
            <td>
              <span class={"cat-tag cat-" + item.category}>{categoryLabel(item.category)}</span>
            </td>
            <td class="c-action">{item.action || "—"}</td>
            <td class="c-principal">{item.principal || "—"}</td>
            <td class="c-dim">{item.instance_id || "—"}</td>
            <td class={item.database_name ? "c-dim" : "c-server"}>
              {item.database_name || t("common.server")}
            </td>
            <td class="c-dim">{item.client_host || "—"}</td>
            <td>
              <span class={"result " + (item.success ? "ok" : "fail")}>
                <span class="glyph" aria-hidden="true">{item.success ? "✓" : "✕"}</span>
                {item.success ? t("outcome.success") : t("outcome.failed")}
              </span>
              <QueryChip {item} />
            </td>
            <td class="c-faint">{item.sequence_no}</td>
          </tr>
          {#if expandedId === item.id}
            <EventDetailRow
              event={detail && detail.id === item.id ? detail : item}
              loading={detailLoading}
              error={detailError}
              {now}
              onRetry={() => onRetryDetail(item.id)}
              {onOpenTimeline}
            />
          {/if}
        {/each}
      {/if}
    </tbody>
  </table>
</div>
