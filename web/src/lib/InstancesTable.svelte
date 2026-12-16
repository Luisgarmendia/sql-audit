<script>
  import { categoryLabel } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative, isOnline } from "./format.js";

  let {
    rows,
    loading,
    now,
    agents = null,
    selectedId = null,
    onDrill,
    onPrepare,
    onSelect,
    onEdit,
    onScripts,
  } = $props();

  const skeletonRows = Array.from({ length: 6 });

  let agentVersions = $derived.by(() => {
    const versions = new Map();
    for (const agent of agents || []) {
      if (agent?.instance_id && agent.version) versions.set(agent.instance_id, agent.version);
    }
    return versions;
  });

  function agentVersion(row) {
    return row.agent_version || agentVersions.get(row.id) || "";
  }

  function rowKeydown(event, action) {
    if (event.target !== event.currentTarget) return;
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
  <table class="deck instances-deck" aria-busy={loading}>
    <caption class="sr-only">
      Registered database instances. Activate a row to open its audit events.
    </caption>
    <thead>
      <tr>
        <th>instance</th>
        <th>name</th>
        <th>engine</th>
        <th>host</th>
        <th>environment</th>
        <th>categories</th>
        <th class="num">events</th>
        <th>last event</th>
        <th>agent</th>
        <th><span class="sr-only">actions</span></th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 10 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="10">
            <p>Unable to load instances</p>
            <p>Use retry to try again.</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="10">
            <p>No instances registered yet</p>
            <p>Use “+ add server” to register one and prepare its agent.</p>
          </td>
        </tr>
      {:else}
        {#each rows as row (row.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            class:is-selected={selectedId === row.id}
            tabindex="0"
            title={"Open audit log for " + row.id}
            onfocus={() => onSelect?.(row.id)}
            onclick={() => {
              onSelect?.(row.id);
              onDrill(row.id, "");
            }}
            onkeydown={(event) =>
              rowKeydown(event, () => {
                onSelect?.(row.id);
                onDrill(row.id, "");
              })}
          >
            <td class="c-action">{row.id}</td>
            <td class="c-dim">{row.name || "—"}</td>
            <td class="c-dim">{row.engine || "—"}</td>
            <td class="c-dim">
              {hostLabel(row)}
              {#if row.sql_auth || row.audit_path}
                <div class="c-faint inst-meta" title={row.audit_path || ""}>
                  {#if row.sql_auth}{row.sql_auth === "sql" ? "SQL login" : "Windows auth"}{/if}{#if row.sql_auth && row.audit_path} · {/if}{#if row.audit_path}{row.audit_path}{/if}
                </div>
              {/if}
            </td>
            <td class="c-dim">{row.environment || "—"}</td>
            <td>
              {#if row.categories && row.categories.length > 0}
                <span class="category-list">
                  {#each row.categories as category (category)}
                    <span class={"cat-tag cat-" + category}>{categoryLabel(category)}</span>
                  {/each}
                </span>
              {:else}
                <span class="c-faint">—</span>
              {/if}
            </td>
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
            <td>
              {#if row.agent_last_seen_at}
                <span class={"status " + (isOnline(row.agent_last_seen_at, now) ? "online" : "offline")}>
                  <span class="dot" aria-hidden="true"></span>
                  {isOnline(row.agent_last_seen_at, now) ? "online" : "offline"}
                </span>
                <span class="c-faint"> · {fmtRelative(row.agent_last_seen_at, now)}</span>
                {#if agentVersion(row)}
                  <span class="c-dim"> · v{agentVersion(row)}</span>
                {/if}
              {:else}
                <span class="c-faint">no agent</span>
                {#if agentVersion(row)}
                  <span class="c-dim"> · v{agentVersion(row)}</span>
                {/if}
              {/if}
            </td>
            <td>
              <span class="row-actions">
                <button
                  type="button"
                  class="copy-btn"
                  title={"Edit " + row.id}
                  onclick={(event) => {
                    event.stopPropagation();
                    onSelect?.(row.id);
                    onEdit?.(row);
                  }}
                >
                  edit
                </button>
                <button
                  type="button"
                  class="copy-btn"
                  title={"Download the agent bundle for " + row.id}
                  onclick={(event) => {
                    event.stopPropagation();
                    onPrepare?.(row);
                  }}
                >
                  prepare agent
                </button>
                <button
                  type="button"
                  class="copy-btn"
                  title={"SQL scripts for " + row.id}
                  onclick={(event) => {
                    event.stopPropagation();
                    onSelect?.(row.id);
                    onScripts?.(row);
                  }}
                >
                  scripts
                </button>
              </span>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
