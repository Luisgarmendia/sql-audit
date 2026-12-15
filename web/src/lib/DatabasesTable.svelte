<script>
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";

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
  <table class="data databases-table" aria-busy={loading}>
    <caption class="sr-only">
      Databases seen in audit events. Activate a row to inspect instance and database events.
    </caption>
    <thead>
      <tr>
        <th>Instance</th>
        <th>Database</th>
        <th class="num">Events</th>
        <th>Last event</th>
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
        <tr>
          <td colspan="4" class="empty-cell">
            <div class="empty-state">
              <h3>Unable to load databases</h3>
              <p>Use Retry above to try again.</p>
            </div>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr>
          <td colspan="4" class="empty-cell">
            <div class="empty-state">
              <h3>No databases seen yet</h3>
              <p>Databases appear once agents report audit events.</p>
            </div>
          </td>
        </tr>
      {:else}
        {#each rows as row (row.instance_id + ":" + row.database_name)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            tabindex="0"
            title={"Open audit log for " + row.instance_id + " · " + row.database_name}
            onclick={() => onDrill(row.instance_id, row.database_name)}
            onkeydown={(ev) => rowKeydown(ev, () => onDrill(row.instance_id, row.database_name))}
          >
            <td class="mono">{row.instance_id || "—"}</td>
            <td class="mono">{row.database_name || "—"}</td>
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
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
