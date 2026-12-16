<script>
  import { DASHBOARD_RANGES, RANGES, categoryLabel } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative, timeOf } from "./format.js";
  import ActivityChart from "./ActivityChart.svelte";

  let {
    data,
    loading,
    failed,
    now,
    range,
    instance,
    instanceOptions,
    freshnessText,
    onRange,
    onInstance,
    onRefresh,
    onRetry,
    onAudit,
    onOpenEvent,
    onNavigate,
  } = $props();

  const skeletons = Array.from({ length: 4 });

  let win = $derived(data ? { from: data.range?.from || "", to: data.range?.to || "" } : null);
  let isEmpty = $derived(Boolean(data) && (data.totals?.events || 0) === 0);
  let rangeLabel = $derived.by(() => {
    const item = RANGES.find((r) => r.value === range);
    return item ? item.label : range;
  });

  function windowPatch(extra = {}) {
    return { from: win.from, to: win.to, ...extra };
  }

  function bucketWindow(bucket) {
    const start = new Date(bucket.t).getTime();
    const end = start + (data.range.bucket_seconds || 0) * 1000;
    const iso = (ms) => new Date(ms).toISOString().replace(/\.\d+Z$/, "Z");
    return { from: iso(start), to: iso(end) };
  }

  const summaryItems = [
    { key: "events", label: "events", patch: {} },
    { key: "failed", label: "failed", patch: { outcome: "failed" }, bad: true },
    {
      key: "failed_logins",
      label: "failed logins",
      patch: { category: "login", outcome: "failed" },
      bad: true,
    },
    { key: "ddl", label: "DDL changes", patch: { category: "ddl" } },
    { key: "permission", label: "permission changes", patch: { category: "permission" } },
  ];

  function recentWindow(item) {
    const t = new Date(item.occurred_at).getTime();
    const iso = (ms) => new Date(ms).toISOString().replace(/\.\d+Z$/, "Z");
    return { from: iso(Math.floor(t / 1000) * 1000 - 1000), to: iso(Math.ceil(t / 1000) * 1000 + 1000) };
  }

  function openRecent(item) {
    onOpenEvent(item, {
      ...recentWindow(item),
      instance: item.instance_id || "",
      database: item.database_name || "",
      category: item.category || "",
    });
  }

  function activate(event, fn) {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      fn();
    }
  }
</script>

<section class="dash" aria-busy={loading} aria-label="Dashboard">
  <div class="dash-head">
    <div class="seg-group" role="group" aria-label="Time range">
      {#each DASHBOARD_RANGES as item (item.value)}
        <button
          type="button"
          class="seg-btn"
          aria-pressed={range === item.value}
          onclick={() => onRange(item.value)}
        >
          {item.label}
        </button>
      {/each}
    </div>
    <label class="f">
      <span class="f-label">instance</span>
      <select
        aria-label="Instance"
        value={instance}
        onchange={(event) => onInstance(event.currentTarget.value)}
      >
        <option value="">all</option>
        {#each instanceOptions as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </label>
    <span class="dash-fresh" role="status">{freshnessText}</span>
    <button type="button" class="mini-btn" onclick={onRefresh} title="Refresh dashboard">
      ↻ refresh
    </button>
  </div>

  {#if !data && loading}
    <div class="dash-skel" aria-hidden="true">
      <div class="dash-panel">
        <span class="skeleton-bar short"></span>
        <div class="skel-chart"></div>
      </div>
      <div class="dash-grid">
        {#each skeletons as _, i (i)}
          <div class="dash-panel">
            <span class="skeleton-bar short"></span>
            <span class="skeleton-bar wide"></span>
            <span class="skeleton-bar"></span>
            <span class="skeleton-bar tiny"></span>
          </div>
        {/each}
      </div>
    </div>
  {:else if !data}
    <div class="dash-panel dash-empty" role="alert">
      <p>Unable to load dashboard</p>
      <button type="button" class="copy-btn" onclick={onRetry}>retry</button>
    </div>
  {:else}
    {#if failed}
      <p class="dash-stale" role="status">
        Showing the last successful load · refresh failed.
        <button type="button" class="copy-btn" onclick={onRetry}>retry</button>
      </p>
    {/if}

    <ul class="summary" aria-label="Summary for the selected window">
      {#each summaryItems as item (item.key)}
        <li>
          <button
            type="button"
            class="summary-item"
            class:bad={item.bad && (data.totals?.[item.key] || 0) > 0}
            onclick={() => onAudit(windowPatch(item.patch))}
            title={"Open audit log: " + item.label}
          >
            <b>{fmtNumber(data.totals?.[item.key] || 0)}</b>
            <span>{item.label}</span>
          </button>
        </li>
      {/each}
    </ul>

    <div class="dash-panel">
      <h2 class="dash-title">Activity <span>events per bucket · click a bar to open it in the audit log</span></h2>
      {#if isEmpty}
        <div class="dash-empty">
          {#if range === "all"}
            <p>No audit events yet</p>
          {:else}
            <p>No events in this window — try a wider range (7d, 30d or All)</p>
          {/if}
          <p>Window: {rangeLabel}</p>
        </div>
      {:else}
        <ActivityChart
          series={data.series || []}
          bucketSeconds={data.range.bucket_seconds}
          onBucket={(bucket) => onAudit(bucketWindow(bucket))}
        />
      {/if}
    </div>

    <div class="dash-grid">
      <div class="dash-panel">
        <h2 class="dash-title">Failed logins <span>top sources</span></h2>
        <div class="rank-cols">
          {#each [{ title: "principals", rows: data.top_failed_principals || [], key: "principal" }, { title: "client hosts", rows: data.top_failed_hosts || [], key: "client_host" }] as list (list.title)}
            <div>
              <h3 class="dash-sub">{list.title}</h3>
              {#if list.rows.length === 0}
                <p class="dash-none">none in this range</p>
              {:else}
                <ol class="rank">
                  {#each list.rows as row (row[list.key] || "—")}
                    <li>
                      <button
                        type="button"
                        class="rank-row"
                        onclick={() =>
                          onAudit(
                            windowPatch({ q: row[list.key], category: "login", outcome: "failed" })
                          )}
                        title={"Open failed logins for " + row[list.key]}
                      >
                        <span class="rank-name">{row[list.key] || "—"}</span>
                        <b class="rank-count">{fmtNumber(row.count)}</b>
                        <span class="rank-when" title={fmtExact(row.last_at)}>{fmtRelative(row.last_at, now)}</span>
                      </button>
                    </li>
                  {/each}
                </ol>
              {/if}
            </div>
          {/each}
        </div>
      </div>

      <div class="dash-panel">
        <h2 class="dash-title">Alarms <span>incidents</span></h2>
        <p class="alarm-counts">
          <button type="button" class="summary-item" class:bad={(data.incidents?.open || 0) > 0} onclick={() => onNavigate("alarms")}>
            <b>{fmtNumber(data.incidents?.open || 0)}</b><span>open</span>
          </button>
          <button type="button" class="summary-item" onclick={() => onNavigate("alarms")}>
            <b>{fmtNumber(data.incidents?.ack || 0)}</b><span>ack</span>
          </button>
        </p>
        {#if (data.incidents?.latest || []).length === 0}
          <p class="dash-none">no open or acknowledged incidents</p>
        {:else}
          <table class="deck mini">
            <caption class="sr-only">Latest incidents. Activate a row to open the alarms view.</caption>
            <thead>
              <tr><th scope="col">rule</th><th scope="col">group</th><th scope="col" class="num">events</th><th scope="col">opened</th></tr>
            </thead>
            <tbody>
              {#each data.incidents.latest as inc (inc.id)}
                <tr
                  class="event-row"
                  tabindex="0"
                  onclick={() => onNavigate("alarms")}
                  onkeydown={(event) => activate(event, () => onNavigate("alarms"))}
                >
                  <td class="c-action">
                    <span class={"inc-status st-" + inc.status}>{inc.status === "open" ? "● " : "◐ "}</span>{inc.rule_name || inc.rule_id}
                  </td>
                  <td class="c-dim">{inc.group_key || "—"}</td>
                  <td class="num">{fmtNumber(inc.event_count || 0)}</td>
                  <td><time datetime={inc.opened_at} title={fmtExact(inc.opened_at)}>{fmtRelative(inc.opened_at, now)}</time></td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    </div>

    <div class="dash-grid wide-left">
      <div class="dash-panel">
        <h2 class="dash-title">Recent changes <span>DDL + permission</span></h2>
        {#if (data.recent_changes || []).length === 0}
          <p class="dash-none">no DDL or permission changes in this range</p>
        {:else}
          <div class="table-wrap">
            <table class="deck mini">
              <caption class="sr-only">Recent DDL and permission changes. Activate a row to open it in the audit log.</caption>
              <thead>
                <tr>
                  <th scope="col">time</th><th scope="col">instance</th><th scope="col">database</th>
                  <th scope="col">action</th><th scope="col">principal</th><th scope="col">object</th>
                </tr>
              </thead>
              <tbody>
                {#each data.recent_changes as item (item.id)}
                  <tr
                    class="event-row"
                    tabindex="0"
                    onclick={() => openRecent(item)}
                    onkeydown={(event) => activate(event, () => openRecent(item))}
                  >
                    <td class="c-time">
                      <time datetime={item.occurred_at} title={fmtExact(item.occurred_at)}>
                        {fmtRelative(item.occurred_at, now)}
                      </time>
                      <span class="sr-only">{timeOf(item.occurred_at)} UTC</span>
                    </td>
                    <td class="c-dim">{item.instance_id || "—"}</td>
                    <td class={item.database_name ? "c-dim" : "c-server"}>{item.database_name || "server"}</td>
                    <td class="c-action">
                      <span class={"cat-tag cat-" + item.category}><span class="sr-only">{categoryLabel(item.category)}</span></span> {item.action || "—"}
                    </td>
                    <td class="c-principal">{item.principal || "—"}</td>
                    <td class="c-dim">{item.object_name || "—"}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </div>

      <div class="dash-panel">
        <h2 class="dash-title">Fleet <span>agents</span></h2>
        <p class="alarm-counts">
          <span class="summary-item static"><b>{fmtNumber(data.fleet?.instances || 0)}</b><span>instances</span></span>
          <button type="button" class="summary-item" onclick={() => onNavigate("agents")}>
            <b class="ok">{fmtNumber(data.fleet?.agents_online || 0)}</b><span>online</span>
          </button>
          <button type="button" class="summary-item" class:bad={(data.fleet?.agents_offline || 0) > 0} onclick={() => onNavigate("agents")}>
            <b>{fmtNumber(data.fleet?.agents_offline || 0)}</b><span>offline</span>
          </button>
          <button type="button" class="summary-item" class:bad={(data.fleet?.instances_without_agent || 0) > 0} onclick={() => onNavigate("instances")}>
            <b>{fmtNumber(data.fleet?.instances_without_agent || 0)}</b><span>no agent</span>
          </button>
        </p>
        {#if (data.fleet?.items || []).length === 0}
          <p class="dash-none">no instances registered</p>
        {:else}
          <ul class="fleet-list">
            {#each data.fleet.items as inst (inst.id)}
              <li class="fleet-row">
                <button
                  type="button"
                  class="fleet-main"
                  onclick={() => onAudit({ instance: inst.id })}
                  title={"Open audit log for " + inst.id}
                >
                  <span class={"fleet-state " + (inst.agent_online ? "ok" : "off")}>
                    <span class="dot" aria-hidden="true"></span>{inst.agent_online ? "online" : "offline"}
                  </span>
                  <span class="fleet-name">{inst.name && inst.name !== inst.id ? inst.name : inst.id}</span>
                  <span class="fleet-meta" title={fmtExact(inst.agent_last_seen_at)}>seen {fmtRelative(inst.agent_last_seen_at, now)}</span>
                  <span class="fleet-meta" title={fmtExact(inst.last_event_at)}>event {fmtRelative(inst.last_event_at, now)}</span>
                  <b class="fleet-count">{fmtNumber(inst.events_in_range || 0)}</b>
                </button>
                <button
                  type="button"
                  class="mini-btn"
                  onclick={() => onNavigate("agents")}
                  aria-label={"Open agents for " + inst.id}
                  title="Open agents view"
                >
                  agents
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    </div>
  {/if}
</section>

<style>
  .dash {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }
  .dash-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
  }
  .seg-group {
    display: inline-flex;
    border: 1px solid var(--line-2);
    border-radius: 5px;
    overflow: hidden;
  }
  .seg-btn {
    min-height: 26px;
    padding: 2px 12px;
    border: 0;
    border-right: 1px solid var(--line-2);
    background: var(--bg-3);
    color: var(--muted);
    font-size: 11px;
  }
  .seg-btn:last-child {
    border-right: 0;
  }
  .seg-btn:hover {
    color: var(--text);
  }
  .seg-btn[aria-pressed="true"] {
    background: var(--sel-bg);
    color: var(--accent);
    box-shadow: inset 0 -2px 0 var(--sel-bar);
  }
  .seg-btn:focus-visible {
    outline-offset: -2px;
  }
  .dash-fresh {
    margin-left: auto;
    color: var(--faint);
    font-size: 10.5px;
  }
  .dash-panel {
    min-width: 0;
    padding: 8px 10px 10px;
    border: 1px solid var(--line);
    border-top-color: var(--line-2);
    border-radius: 4px;
    background: var(--bg-2);
  }
  .dash-title {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 0 0 8px;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--text);
  }
  .dash-title span {
    font-weight: 400;
    letter-spacing: 0;
    text-transform: none;
    color: var(--faint);
  }
  .dash-sub {
    margin: 0 0 4px;
    font-size: 10.5px;
    font-weight: 400;
    color: var(--faint);
  }
  .dash-none {
    margin: 0;
    color: var(--faint);
    font-size: 11px;
  }
  .dash-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }
  .dash-grid.wide-left {
    grid-template-columns: minmax(0, 1.6fr) minmax(0, 1fr);
  }
  @media (max-width: 960px) {
    .dash-grid,
    .dash-grid.wide-left {
      grid-template-columns: minmax(0, 1fr);
    }
    .dash-fresh {
      margin-left: 0;
    }
  }
  .dash-empty {
    padding: 22px 8px;
    text-align: center;
    color: var(--muted);
  }
  .dash-empty p {
    margin: 0 0 4px;
  }
  .dash-empty p:first-child {
    color: var(--text);
  }
  .dash-stale {
    margin: 0;
    padding: 4px 10px;
    border: 1px solid var(--warn);
    border-radius: 4px;
    color: var(--warn);
    font-size: 11px;
    display: flex;
    gap: 10px;
    align-items: center;
  }

  .summary {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .summary-item {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    min-height: 28px;
    padding: 3px 10px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
    background: var(--bg-3);
    color: var(--muted);
    font-size: 11px;
  }
  .summary-item b {
    color: var(--text);
    font-size: 15px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .summary-item b.ok {
    color: var(--ok);
  }
  button.summary-item:hover {
    border-color: var(--accent);
    color: var(--text);
  }
  .summary-item.bad b {
    color: var(--fail);
  }
  .summary-item.bad span::before {
    content: "▲ ";
    color: var(--fail);
  }
  .summary-item.static {
    cursor: default;
  }
  .alarm-counts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0 0 8px;
  }

  .rank-cols {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }
  .rank {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .rank-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    gap: 8px;
    align-items: baseline;
    width: 100%;
    padding: 3px 4px;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: transparent;
    text-align: left;
    font-size: 11.5px;
  }
  .rank-row:hover {
    background: var(--sel-bg);
  }
  .rank-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rank-count {
    color: var(--fail);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .rank-when {
    min-width: 7ch;
    text-align: right;
    color: var(--faint);
    font-size: 10.5px;
  }

  table.mini {
    width: 100%;
    border-collapse: collapse;
    font-size: 11.5px;
  }
  table.mini th {
    padding: 3px 8px;
    text-align: left;
    font-size: 10px;
    font-weight: 400;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--faint);
    border-bottom: 1px solid var(--line-2);
  }
  table.mini td {
    padding: 3px 8px;
    border-bottom: 1px solid var(--line);
    max-width: 26ch;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  table.mini .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  table.mini tr.event-row {
    cursor: pointer;
  }
  table.mini tr.event-row:hover,
  table.mini tr.event-row:focus-visible {
    background: var(--sel-bg);
  }
  table.mini tr.event-row:focus-visible {
    outline-offset: -2px;
  }
  .table-wrap {
    border-top: 0;
  }

  .fleet-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .fleet-row {
    display: flex;
    align-items: center;
    gap: 6px;
    border-bottom: 1px solid var(--line);
  }
  .fleet-main {
    display: grid;
    flex: 1;
    min-width: 0;
    grid-template-columns: 70px minmax(0, 1fr) auto auto 5ch;
    gap: 10px;
    align-items: baseline;
    padding: 4px;
    border: 0;
    background: transparent;
    text-align: left;
    font-size: 11.5px;
  }
  .fleet-main:hover {
    background: var(--sel-bg);
  }
  .fleet-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fleet-meta {
    color: var(--faint);
    font-size: 10.5px;
    white-space: nowrap;
  }
  .fleet-count {
    text-align: right;
    font-variant-numeric: tabular-nums;
    font-weight: 500;
  }
  .fleet-state {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 10.5px;
  }
  .fleet-state .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: currentColor;
  }
  .fleet-state.ok {
    color: var(--ok);
  }
  .fleet-state.off {
    color: var(--fail);
  }
  .fleet-state.off .dot {
    background: transparent;
    border: 1.5px solid currentColor;
  }
  @media (max-width: 720px) {
    .rank-cols {
      grid-template-columns: minmax(0, 1fr);
    }
    .fleet-main {
      grid-template-columns: 70px minmax(0, 1fr) 5ch;
    }
    .fleet-meta {
      display: none;
    }
  }

  .dash-skel {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .dash-skel .dash-panel {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .skel-chart {
    height: 170px;
    border-radius: 3px;
    background: linear-gradient(90deg, var(--bg-2), var(--line), var(--bg-2));
    background-size: 200% 100%;
    animation: shimmer 1.4s linear infinite;
    opacity: 0.5;
  }
</style>
