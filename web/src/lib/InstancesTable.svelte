<script>
  import { categoryLabel } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative, isOnline } from "./format.js";

  let { rows, loading, now, onDrill } = $props();

  const skeletonRows = Array.from({ length: 6 });

  function rowKeydown(event, action) {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      action();
    }
  }

  function hostLabel(row) {
    if (!row.host) return "—";
    return row.port ? row.host + ":" + row.port : row.host;
  }
</script>

<div class="table-wrap">
  <table class="data instances-table" aria-busy={loading}>
    <caption class="sr-only">
      Registered database instances. Activate a row to open its audit events.
    </caption>
    <thead>
      <tr>
        <th>Instance</th>
        <th>Name</th>
        <th>Engine</th>
        <th>Host</th>
        <th>Environment</th>
        <th>Categories</th>
        <th class="num">Events</th>
        <th>Last event</th>
        <th>Agent</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 9 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr>
          <td colspan="9" class="empty-cell">
            <div class="empty-state">
              <h3>Unable to load instances</h3>
              <p>Use Retry above to try again.</p>
            </div>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr>
          <td colspan="9" class="empty-cell">
            <div class="empty-state">
              <h3>No instances registered yet</h3>
              <p>Registered database instances appear here once a factory enrolls them.</p>
            </div>
          </td>
        </tr>
      {:else}
        {#each rows as row (row.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            tabindex="0"
            title={"Open audit log for " + row.id}
            onclick={() => onDrill(row.id, "")}
            onkeydown={(ev) => rowKeydown(ev, () => onDrill(row.id, ""))}
          >
            <td class="mono">{row.id}</td>
            <td>{row.name || "—"}</td>
            <td class="mono">{row.engine || "—"}</td>
            <td class="mono">{hostLabel(row)}</td>
            <td class="mono">{row.environment || "—"}</td>
            <td>
              {#if row.categories && row.categories.length > 0}
                <span class="category-list">
                  {#each row.categories as category (category)}
                    <span class={"category-chip cat-" + category}>{categoryLabel(category)}</span>
                  {/each}
                </span>
              {:else}
                <span class="muted">—</span>
              {/if}
            </td>
            <td class="num mono">{fmtNumber(row.event_count || 0)}</td>
            <td>
              {#if row.last_event_at}
                <time datetime={row.last_event_at} title={fmtExact(row.last_event_at)}>
                  {fmtRelative(row.last_event_at, now)}
                </time>
              {:else}
                <span class="muted">—</span>
              {/if}
            </td>
            <td>
              {#if row.agent_last_seen_at}
                <span class={"status " + (isOnline(row.agent_last_seen_at, now) ? "online" : "offline")}>
                  <span class="dot" aria-hidden="true"></span>
                  {isOnline(row.agent_last_seen_at, now) ? "Online" : "Offline"}
                </span>
                <span class="muted secondary">
                  · <span title={fmtExact(row.agent_last_seen_at)}>{fmtRelative(row.agent_last_seen_at, now)}</span>
                </span>
              {:else}
                <span class="muted">No agent</span>
              {/if}
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
