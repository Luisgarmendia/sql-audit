<script>
  import { fmtTime } from "./format.js";

  let { rows } = $props();
</script>

{#if !rows || rows.length === 0}
  <div class="empty">No events yet</div>
{:else}
  <div class="table-wrap">
    <table class="data">
      <thead>
        <tr>
          <th>Occurred at</th>
          <th>Instance</th>
          <th>Database</th>
          <th>Category</th>
          <th>Action</th>
          <th>Principal</th>
          <th>Success</th>
          <th>Client host</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as event (event.id)}
          <tr>
            <td class="nowrap" title={event.occurred_at}>{fmtTime(event.occurred_at)}</td>
            <td class="mono">{event.instance_id}</td>
            <td>
              {#if event.database_name == null}
                <span class="muted">—</span>
              {:else}
                {event.database_name}
              {/if}
            </td>
            <td><span class="badge cat">{event.category}</span></td>
            <td class="mono">{event.action}</td>
            <td class="mono">{event.principal}</td>
            <td>
              {#if event.success}
                <span class="badge ok">success</span>
              {:else}
                <span class="badge fail">failed</span>
              {/if}
            </td>
            <td>
              {#if event.client_host == null}
                <span class="muted">—</span>
              {:else}
                {event.client_host}
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
