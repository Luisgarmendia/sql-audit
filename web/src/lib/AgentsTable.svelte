<script>
  import { fmtExact, fmtRelative } from "./format.js";

  let { rows, loading, now, onUpdate } = $props();

  const skeletonRows = Array.from({ length: 5 });
</script>

<div class="table-wrap">
  <table class="deck agents-deck" aria-busy={loading}>
    <caption class="sr-only">Registered agents, derived online status and last heartbeat.</caption>
    <thead>
      <tr>
        <th>agent</th>
        <th>instance</th>
        <th>status</th>
        <th>last seen</th>
        <th>version</th>
        <th>reported state</th>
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
        <tr class="empty-row">
          <td colspan="6">
            <p>Unable to load agents</p>
            <p>Use retry to try again.</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="6">
            <p>No agents registered yet</p>
            <p>Agents appear here once instances enroll and report a heartbeat.</p>
          </td>
        </tr>
      {:else}
        {#each rows as agent (agent.id)}
          <tr>
            <td class="c-action">{agent.id}</td>
            <td class="c-dim">{agent.instance_id || "—"}</td>
            <td>
              <span class={"status " + (agent.online ? "online" : "offline")}>
                <span class="dot" aria-hidden="true"></span>
                {agent.online ? "online" : "offline"}
              </span>
            </td>
            <td>
              {#if agent.last_seen_at}
                <time datetime={agent.last_seen_at} title={fmtExact(agent.last_seen_at)}>
                  {fmtRelative(agent.last_seen_at, now)}
                </time>
              {:else}
                <span class="c-faint">never</span>
              {/if}
            </td>
            <td>
              <span class="agent-version">
                <span class="c-dim">{agent.version ? "v" + agent.version : "—"}</span>
                {#if agent.update_available}
                  <span class="update-badge">
                    {agent.latest_version ? "update → v" + agent.latest_version : "update available"}
                  </span>
                  <button
                    type="button"
                    class="copy-btn"
                    title={"Prepare the updated agent for " + (agent.instance_id || agent.id)}
                    onclick={() => onUpdate?.(agent)}
                  >
                    Update
                  </button>
                {/if}
              </span>
            </td>
            <td class="c-dim">{agent.status || "—"}</td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
