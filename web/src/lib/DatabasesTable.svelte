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
  <table class="deck databases-deck" aria-busy={loading}>
    <caption class="sr-only">
      Databases seen in audit events. Activate a row to inspect instance and database events.
    </caption>
    <thead>
      <tr>
        <th>instance</th>
        <th>database</th>
        <th class="num">events</th>
        <th>last event</th>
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
            <p>Unable to load databases</p>
            <p>Use retry to try again.</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="4">
            <p>No databases seen yet</p>
            <p>Databases appear once agents report audit events.</p>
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
