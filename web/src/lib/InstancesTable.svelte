<script>
  import { fmtNumber } from "./format.js";

  let { rows, onDrill } = $props();
</script>

{#if rows.length === 0}
  <div class="empty">No instances registered yet</div>
{:else}
  <div class="table-wrap">
    <table class="data clickable-rows">
      <thead>
        <tr>
          <th>Instance</th>
          <th>Name</th>
          <th>Engine</th>
          <th>Host</th>
          <th class="num">Events</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as row (row.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <tr class="clickable" onclick={() => onDrill(row.id, "")}>
            <td class="mono">{row.id}</td>
            <td>{row.name || "—"}</td>
            <td class="mono">{row.engine || "—"}</td>
            <td class="mono">{row.host || "—"}</td>
            <td class="num">{fmtNumber(row.event_count || 0)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
