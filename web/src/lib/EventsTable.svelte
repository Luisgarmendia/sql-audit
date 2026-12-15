<script>
  import { categoryLabel } from "./constants.js";
  import { fmtExact, fmtRelative, timeOf } from "./format.js";
  import EventDetailRow from "./EventDrawer.svelte";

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
      Audit events. Use j and k or the arrow keys to move the selected row, Enter to expand inline
      details, and slash to focus the search filter.
    </caption>
    <thead>
      <tr>
        <th scope="col"><span class="sr-only">Selection</span></th>
        <th scope="col" class="col-time">time</th>
        <th scope="col">cat</th>
        <th scope="col">action</th>
        <th scope="col">principal</th>
        <th scope="col">instance</th>
        <th scope="col">database</th>
        <th scope="col">host</th>
        <th scope="col">result</th>
        <th scope="col">seq</th>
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
            <p>Unable to load events</p>
            <p>Use retry to try again.</p>
          </td>
        </tr>
      {:else if rows.items.length === 0}
        <tr class="empty-row">
          <td colspan="10">
            {#if hasActiveFilters}
              <p>no events match the current filters.</p>
              {#if query}
                <p class="empty-query">Search: <span class="mono">“{query}”</span></p>
              {/if}
              <button type="button" onclick={onClearFilters}>clear filters</button>
            {:else}
              <p>No events yet</p>
              <p>Events appear here when agents report activity from your database instances.</p>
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
              <time
                datetime={item.occurred_at}
                title={fmtExact(item.occurred_at) + " · " + fmtRelative(item.occurred_at, now)}
              >
                {timeOf(item.occurred_at)}
              </time>
            </td>
            <td>
              <span class={"cat-tag cat-" + item.category}>{categoryLabel(item.category)}</span>
            </td>
            <td class="c-action">{item.action || "—"}</td>
            <td class="c-principal">{item.principal || "—"}</td>
            <td class="c-dim">{item.instance_id || "—"}</td>
            <td class={item.database_name ? "c-dim" : "c-server"}>
              {item.database_name || "server"}
            </td>
            <td class="c-dim">{item.client_host || "—"}</td>
            <td>
              <span class={"result " + (item.success ? "ok" : "fail")}>
                <span class="glyph" aria-hidden="true">{item.success ? "✓" : "✕"}</span>
                {item.success ? "success" : "failed"}
              </span>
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
            />
          {/if}
        {/each}
      {/if}
    </tbody>
  </table>
</div>
