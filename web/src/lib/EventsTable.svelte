<script>
  import { categoryLabel } from "./constants.js";
  import { fmtClock, fmtExact, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { isSplitPart } from "./statementParts.js";
  import { childrenOf, childCount, groupLinkWarning, hasGroupChildren, statementPreview } from "./auditGroups.js";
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
    expandedGroups = {},
    onToggleGroup = null,
    grouped = true,
  } = $props();

  let scanCapped = $derived(grouped !== false && rows?.scan_capped === true);

  const skeletonRows = Array.from({ length: 8 });
  const skeletonCells = ["", "short", "tiny", "wide", "short", "short", "short", "short", "tiny", "tiny"];

  function rowKeydown(event, item) {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      event.stopPropagation();
      onRowActivate(item);
    }
  }

  function groupExpanded(item) {
    return Boolean(item && expandedGroups && expandedGroups[item.id]);
  }

  function toggleGroup(item) {
    if (!item || !onToggleGroup) return;
    onToggleGroup(item.id);
  }

  function countLabel(count) {
    return count === 1 ? t("events.groupChildrenOne") : t("events.groupChildren", { count });
  }

  function detailEvent(item) {
    return detail && detail.id === item.id ? detail : item;
  }
</script>

<div class="table-wrap">
  {#if scanCapped}
    <p class="scan-capped-notice" role="status">{t("events.scanCappedNotice")}</p>
  {/if}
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
          {@const count = childCount(item)}
          {@const expanded = groupExpanded(item)}
          {@const linkWarning = groupLinkWarning(item)}
          {@const itemChildren = childrenOf(item)}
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
              {#if hasGroupChildren(item)}
                <button
                  type="button"
                  class="group-toggle"
                  aria-expanded={expanded ? "true" : "false"}
                  aria-label={t("events.groupToggleAria", { count })}
                  title={t("events.groupToggleTitle")}
                  onclick={(event) => {
                    event.stopPropagation();
                    toggleGroup(item);
                  }}
                >
                  <span aria-hidden="true">{expanded ? "▾" : "▸"}</span>
                </button>
              {/if}
              {#if isSplitPart(item)}
                <span class="split-part" role="img" title={t("events.splitPartTitle")} aria-label={t("events.splitPart")}>⋯</span>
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
            <td class="c-action">
              <span>{item.action || "—"}</span>
              {#if hasGroupChildren(item)}
                <span class="group-count" title={t("events.groupToggleTitle")}>{countLabel(count)}</span>
              {/if}
              {#if linkWarning}
                <span class="group-link-warning" role="note" title={t("events.groupLinkTitle." + linkWarning)}>{t("events.groupLink." + linkWarning)}</span>
              {/if}
            </td>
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
              event={detailEvent(item)}
              loading={detailLoading}
              error={detailError}
              {now}
              onRetry={() => onRetryDetail(item.id)}
              {onOpenTimeline}
            />
          {/if}
          {#if expanded && hasGroupChildren(item)}
            {#each itemChildren as child (child.id)}
              {@const childWarning = groupLinkWarning(child)}
              <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
              <tr
                class="event-row child-row"
                class:is-selected={selectedId === child.id}
                data-row={child.id}
                data-parent={item.id}
                tabindex="0"
                aria-current={selectedId === child.id ? "true" : undefined}
                aria-expanded={expandedId === child.id ? "true" : "false"}
                aria-controls={"detail-" + child.id}
                onclick={() => onRowActivate(child)}
                onkeydown={(event) => rowKeydown(event, child)}
              >
                <td class="gutter" aria-hidden="true">{selectedId === child.id ? ">" : ""}</td>
                <td class="c-time col-time">
                  <span class="child-indent" aria-hidden="true">↳</span>
                  {#if isSplitPart(child)}
                    <span class="split-part" role="img" title={t("events.splitPartTitle")} aria-label={t("events.splitPart")}>⋯</span>
                  {/if}
                  <time
                    datetime={child.occurred_at}
                    title={fmtExact(child.occurred_at) + " · " + fmtRelative(child.occurred_at, now)}
                  >
                    {fmtClock(child.occurred_at)}
                  </time>
                </td>
                <td>
                  <span class={"cat-tag cat-" + child.category}>{categoryLabel(child.category)}</span>
                </td>
                <td class="c-action child-action">
                  <span class="child-action-line">
                    <span>{child.action || "—"}</span>
                    {#if child.object_name}<span class="child-object">· {child.object_name}</span>{/if}
                    {#if childWarning}
                      <span class="group-link-warning" role="note" title={t("events.groupLinkTitle." + childWarning)}>{t("events.groupLink." + childWarning)}</span>
                    {/if}
                  </span>
                  {#if child.statement}
                    <span class="child-stmt" title={child.statement}>{statementPreview(child.statement, 120)}</span>
                  {/if}
                </td>
                <td class="c-principal">{child.principal || "—"}</td>
                <td class="c-dim">{child.instance_id || "—"}</td>
                <td class={child.database_name ? "c-dim" : "c-server"}>
                  {child.database_name || t("common.server")}
                </td>
                <td class="c-dim">{child.client_host || "—"}</td>
                <td>
                  <span class={"result " + (child.success ? "ok" : "fail")}>
                    <span class="glyph" aria-hidden="true">{child.success ? "✓" : "✕"}</span>
                    {child.success ? t("outcome.success") : t("outcome.failed")}
                  </span>
                  <QueryChip item={child} />
                </td>
                <td class="c-faint">{child.sequence_no ?? "—"}</td>
              </tr>
              {#if expandedId === child.id}
                <EventDetailRow
                  event={detailEvent(child)}
                  loading={detailLoading}
                  error={detailError}
                  {now}
                  onRetry={() => onRetryDetail(child.id)}
                  {onOpenTimeline}
                />
              {/if}
            {/each}
            {#if item.children_truncated === true || itemChildren.length < count}
              <tr class="child-row child-notice">
                <td colspan="10" class="children-truncated" role="note">
                  {t("events.childrenTruncated", { shown: itemChildren.length, total: count })}
                  <span class="c-faint"> {t("events.childrenTruncatedHint")}</span>
                </td>
              </tr>
            {/if}
          {/if}
        {/each}
      {/if}
    </tbody>
  </table>
</div>
