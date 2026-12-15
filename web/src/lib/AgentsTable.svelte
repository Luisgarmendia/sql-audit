<script>
  import { fmtTime } from "./format.js";

  let { rows } = $props();
</script>

{#if rows.length === 0}
  <div class="empty">No agents registered yet</div>
{:else}
  <div class="table-wrap">
    <table class="data">
      <thead>
        <tr>
          <th>Agent</th>
          <th>Instance</th>
          <th>Status</th>
          <th>Last seen</th>
          <th>Version</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as agent (agent.id)}
          <tr>
            <td class="mono">{agent.id}</td>
            <td class="mono">{agent.instance_id}</td>
            <td>
              <span class={"badge " + (agent.status === "online" ? "online" : "offline")}>
                {agent.status || "unknown"}
              </span>
            </td>
            <td class="nowrap" title={agent.last_seen_at || ""}>
              {agent.last_seen_at ? fmtTime(agent.last_seen_at) : "Never"}
            </td>
            <td class="mono">{agent.version || "—"}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
