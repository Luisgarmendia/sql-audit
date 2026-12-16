<script>
  import { DASHBOARD_RANGES, RANGES, categoryLabel } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative, timeOf } from "./format.js";
  import { t } from "./i18n.svelte.js";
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
    return item ? t("range." + item.value) : range;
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
    { key: "events", patch: {} },
    { key: "failed", patch: { outcome: "failed" }, bad: true },
    { key: "failed_logins", patch: { category: "login", outcome: "failed" }, bad: true },
    { key: "ddl", patch: { category: "ddl" } },
    { key: "permission", patch: { category: "permission" } },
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

<section class="dash" aria-busy={loading} aria-label={t("dashboard.aria")}>
  <div class="dash-head">
    <div class="seg-group" role="group" aria-label={t("dashboard.timeRangeAria")}>
      {#each DASHBOARD_RANGES as item (item.value)}
        <button
          type="button"
          class="seg-btn"
          aria-pressed={range === item.value}
          onclick={() => onRange(item.value)}
        >
          {t("rangeShort." + item.value)}
        </button>
      {/each}
    </div>
    <label class="f">
      <span class="f-label">{t("filters.instance")}</span>
      <select
        aria-label={t("filters.instanceAria")}
        value={instance}
        onchange={(event) => onInstance(event.currentTarget.value)}
      >
        <option value="">{t("common.all")}</option>
        {#each instanceOptions as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </label>
    <span class="dash-fresh" role="status">{freshnessText}</span>
    <button type="button" class="mini-btn" onclick={onRefresh} title={t("dashboard.refreshTitle")}>
      ↻ {t("common.refresh")}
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
      <p>{t("dashboard.unable")}</p>
      <button type="button" class="copy-btn" onclick={onRetry}>{t("common.retry")}</button>
    </div>
  {:else}
    {#if failed}
      <p class="dash-stale" role="status">
        {t("dashboard.stale")}
        <button type="button" class="copy-btn" onclick={onRetry}>{t("common.retry")}</button>
      </p>
    {/if}

    <ul class="summary" aria-label={t("dashboard.summaryAria")}>
      {#each summaryItems as item (item.key)}
        <li>
          <button
            type="button"
            class="summary-item"
            class:bad={item.bad && (data.totals?.[item.key] || 0) > 0}
            onclick={() => onAudit(windowPatch(item.patch))}
            title={t("dashboard.openAuditFor", { label: t("dashboard.summary." + item.key) })}
          >
            <b>{fmtNumber(data.totals?.[item.key] || 0)}</b>
            <span>{t("dashboard.summary." + item.key)}</span>
          </button>
        </li>
      {/each}
    </ul>

    <div class="dash-panel">
      <h2 class="dash-title">{t("dashboard.activity")} <span>{t("dashboard.activitySub")}</span></h2>
      {#if isEmpty}
        <div class="dash-empty">
          {#if range === "all"}
            <p>{t("dashboard.noEventsYet")}</p>
          {:else}
            <p>{t("dashboard.noEventsWindow")}</p>
          {/if}
          <p>{t("dashboard.window", { label: rangeLabel })}</p>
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
        <h2 class="dash-title">{t("dashboard.failedLogins")} <span>{t("dashboard.topSources")}</span></h2>
        <div class="rank-cols">
          {#each [{ titleKey: "dashboard.principals", rows: data.top_failed_principals || [], key: "principal" }, { titleKey: "dashboard.clientHosts", rows: data.top_failed_hosts || [], key: "client_host" }] as list (list.titleKey)}
            <div>
              <h3 class="dash-sub">{t(list.titleKey)}</h3>
              {#if list.rows.length === 0}
                <p class="dash-none">{t("dashboard.noneRange")}</p>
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
                        title={t("dashboard.openFailedFor", { name: row[list.key] })}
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
        <h2 class="dash-title">{t("dashboard.alarms")} <span>{t("dashboard.incidents")}</span></h2>
        <p class="alarm-counts">
          <button type="button" class="summary-item" class:bad={(data.incidents?.open || 0) > 0} onclick={() => onNavigate("alarms")}>
            <b>{fmtNumber(data.incidents?.open || 0)}</b><span>{t("dashboard.open")}</span>
          </button>
          <button type="button" class="summary-item" onclick={() => onNavigate("alarms")}>
            <b>{fmtNumber(data.incidents?.ack || 0)}</b><span>{t("dashboard.ack")}</span>
          </button>
        </p>
        {#if (data.incidents?.latest || []).length === 0}
          <p class="dash-none">{t("dashboard.noIncidents")}</p>
        {:else}
          <table class="deck mini">
            <caption class="sr-only">{t("dashboard.latestIncidentsCaption")}</caption>
            <thead>
              <tr><th scope="col">{t("dashboard.thRule")}</th><th scope="col">{t("dashboard.thGroup")}</th><th scope="col" class="num">{t("dashboard.thEvents")}</th><th scope="col">{t("dashboard.thOpened")}</th></tr>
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
        <h2 class="dash-title">{t("dashboard.recentChanges")} <span>{t("dashboard.recentChangesSub")}</span></h2>
        {#if (data.recent_changes || []).length === 0}
          <p class="dash-none">{t("dashboard.noRecent")}</p>
        {:else}
          <div class="table-wrap">
            <table class="deck mini">
              <caption class="sr-only">{t("dashboard.recentCaption")}</caption>
              <thead>
                <tr>
                  <th scope="col">{t("dashboard.thTime")}</th><th scope="col">{t("dashboard.thInstance")}</th><th scope="col">{t("dashboard.thDatabase")}</th>
                  <th scope="col">{t("dashboard.thAction")}</th><th scope="col">{t("dashboard.thPrincipal")}</th><th scope="col">{t("dashboard.thObject")}</th>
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
                    <td class={item.database_name ? "c-dim" : "c-server"}>{item.database_name || t("common.server")}</td>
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
        <h2 class="dash-title">{t("dashboard.fleet")} <span>{t("dashboard.fleetSub")}</span></h2>
        <p class="alarm-counts">
          <span class="summary-item static"><b>{fmtNumber(data.fleet?.instances || 0)}</b><span>{t("overview.instances")}</span></span>
          <button type="button" class="summary-item" onclick={() => onNavigate("agents")}>
            <b class="ok">{fmtNumber(data.fleet?.agents_online || 0)}</b><span>{t("status.online")}</span>
          </button>
          <button type="button" class="summary-item" class:bad={(data.fleet?.agents_offline || 0) > 0} onclick={() => onNavigate("agents")}>
            <b>{fmtNumber(data.fleet?.agents_offline || 0)}</b><span>{t("status.offline")}</span>
          </button>
          <button type="button" class="summary-item" class:bad={(data.fleet?.instances_without_agent || 0) > 0} onclick={() => onNavigate("instances")}>
            <b>{fmtNumber(data.fleet?.instances_without_agent || 0)}</b><span>{t("dashboard.noAgent")}</span>
          </button>
        </p>
        {#if (data.fleet?.items || []).length === 0}
          <p class="dash-none">{t("dashboard.noInstances")}</p>
        {:else}
          <ul class="fleet-list">
            {#each data.fleet.items as inst (inst.id)}
              <li class="fleet-row">
                <button
                  type="button"
                  class="fleet-main"
                  onclick={() => onAudit({ instance: inst.id })}
                  title={t("dashboard.openAuditForId", { id: inst.id })}
                >
                  <span class={"fleet-state " + (inst.agent_online ? "ok" : "off")}>
                    <span class="dot" aria-hidden="true"></span>{inst.agent_online ? t("status.online") : t("status.offline")}
                  </span>
                  <span class="fleet-name">{inst.name && inst.name !== inst.id ? inst.name : inst.id}</span>
                  <span class="fleet-meta" title={fmtExact(inst.agent_last_seen_at)}>{t("dashboard.seen", { rel: fmtRelative(inst.agent_last_seen_at, now) })}</span>
                  <span class="fleet-meta" title={fmtExact(inst.last_event_at)}>{t("dashboard.event", { rel: fmtRelative(inst.last_event_at, now) })}</span>
                  <b class="fleet-count">{fmtNumber(inst.events_in_range || 0)}</b>
                </button>
                <button
                  type="button"
                  class="mini-btn"
                  onclick={() => onNavigate("agents")}
                  aria-label={t("dashboard.openAgentsFor", { id: inst.id })}
                  title={t("dashboard.openAgentsView")}
                >
                  {t("dashboard.agentsButton")}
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
    background: var(--hover-bg);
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
    background: var(--hover-bg);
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
    background: var(--hover-bg);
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
