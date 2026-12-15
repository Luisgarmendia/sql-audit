<script>
  import { fmtNumber } from "./format.js";

  let { rows, onDrill } = $props();
</script>

{#if rows.length === 0}
  <div class="empty">No databases seen yet</div>
{:else}
  <div class="table-wrap">
    <table class="data clickable-rows">
      <thead>
        <tr>
          <th>Instance</th>
          <th>Database</th>
          <th class="num">Events</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as row (row.instance_id + ":" + row.database_name)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <tr class="clickable" onclick={() => onDrill(row.instance_id, row.database_name)}>
            <td class="mono">{row.instance_id}</td>
            <td class="mono">{row.database_name}</td>
            <td class="num">{fmtNumber(row.event_count || 0)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
