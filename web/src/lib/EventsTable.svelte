<script>
  import { categoryLabel } from "./constants.js";
  import { fmtExact, fmtRelative } from "./format.js";

  let {
    rows,
    loading,
    now,
    selectedId,
    onOpen,
    hasActiveFilters,
    query,
    onClearFilters,
  } = $props();

  const skeletonRows = Array.from({ length: 8 });

  function rowKeydown(event, action) {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      action();
    }
  }
</script>

<div class="table-wrap">
  <table class="data events-table" aria-busy={loading}>
    <caption class="sr-only">Audit events. Activate a row to view event details.</caption>
    <thead>
      <tr>
        <th class="col-time">Time</th>
        <th>Instance</th>
        <th>Database</th>
        <th>Category</th>
        <th>Action</th>
        <th>Principal</th>
        <th>Outcome</th>
        <th>Client host</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            <td class="col-time"><span class="skeleton-bar short"></span></td>
            <td><span class="skeleton-bar tiny"></span></td>
            <td><span class="skeleton-bar short"></span></td>
            <td><span class="skeleton-bar tiny"></span></td>
            <td><span class="skeleton-bar wide"></span></td>
            <td><span class="skeleton-bar short"></span></td>
            <td><span class="skeleton-bar tiny"></span></td>
            <td><span class="skeleton-bar short"></span></td>
          </tr>
        {/each}
      {:else if rows === null}
        <tr>
          <td colspan="8" class="empty-cell">
            <div class="empty-state">
              <h3>Unable to load events</h3>
              <p>Use Retry above to try again.</p>
            </div>
          </td>
        </tr>
      {:else if rows.items.length === 0}
        <tr>
          <td colspan="8" class="empty-cell">
            {#if hasActiveFilters}
              <div class="empty-state">
                <h3>No events match these filters</h3>
                {#if query}
                  <p class="empty-query">Search: <span class="mono">“{query}”</span></p>
                {/if}
                <p>Try widening the time range or removing a filter.</p>
                <button type="button" class="btn" onclick={onClearFilters}>Clear filters</button>
              </div>
            {:else}
              <div class="empty-state">
                <h3>No events yet</h3>
                <p>Events appear here when agents report activity from your database instances.</p>
              </div>
            {/if}
          </td>
        </tr>
      {:else}
        {#each rows.items as event (event.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            class:selected={event.id === selectedId}
            tabindex="0"
            onclick={(ev) => onOpen(event, ev.currentTarget)}
            onkeydown={(ev) => rowKeydown(ev, () => onOpen(event, ev.currentTarget))}
          >
            <td class="col-time">
              <time datetime={event.occurred_at} title={fmtExact(event.occurred_at)}>
                {fmtRelative(event.occurred_at, now)}
              </time>
            </td>
            <td class="mono">{event.instance_id || "—"}</td>
            <td class="mono">
              {#if event.database_name}
                {event.database_name}
              {:else}
                <span class="muted">—</span>
              {/if}
            </td>
            <td>
              <span class={"category-chip cat-" + event.category}>
                {categoryLabel(event.category)}
              </span>
            </td>
            <td class="mono">{event.action || "—"}</td>
            <td class="mono">{event.principal || "—"}</td>
            <td>
              {#if event.success}
                <span class="outcome ok"><span class="dot" aria-hidden="true"></span>Success</span>
              {:else}
                <span class="outcome bad"><span class="dot" aria-hidden="true"></span>Failed</span>
              {/if}
            </td>
            <td class="mono">
              {#if event.client_host}
                {event.client_host}
              {:else}
                <span class="muted">—</span>
              {/if}
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
