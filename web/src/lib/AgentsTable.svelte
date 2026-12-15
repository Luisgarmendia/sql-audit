<script>
  import { fmtExact, fmtRelative } from "./format.js";

  let { rows, loading, now } = $props();

  const skeletonRows = Array.from({ length: 5 });
</script>

<div class="table-wrap">
  <table class="data agents-table" aria-busy={loading}>
    <caption class="sr-only">Registered agents, derived online status and last heartbeat.</caption>
    <thead>
      <tr>
        <th>Agent</th>
        <th>Instance</th>
        <th>Status</th>
        <th>Last seen</th>
        <th>Version</th>
        <th>Reported state</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 6 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr>
          <td colspan="6" class="empty-cell">
            <div class="empty-state">
              <h3>Unable to load agents</h3>
              <p>Use Retry above to try again.</p>
            </div>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr>
          <td colspan="6" class="empty-cell">
            <div class="empty-state">
              <h3>No agents registered yet</h3>
              <p>Agents appear here once instances enroll and report a heartbeat.</p>
            </div>
          </td>
        </tr>
      {:else}
        {#each rows as agent (agent.id)}
          <tr>
            <td class="mono">{agent.id}</td>
            <td class="mono">{agent.instance_id || "—"}</td>
            <td>
              <span class={"status " + (agent.online ? "online" : "offline")}>
                <span class="dot" aria-hidden="true"></span>
                {agent.online ? "Online" : "Offline"}
              </span>
            </td>
            <td>
              {#if agent.last_seen_at}
                <time datetime={agent.last_seen_at} title={fmtExact(agent.last_seen_at)}>
                  {fmtRelative(agent.last_seen_at, now)}
                </time>
              {:else}
                <span class="muted">Never</span>
              {/if}
            </td>
            <td class="mono">{agent.version || "—"}</td>
            <td class="mono">{agent.status || "—"}</td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
