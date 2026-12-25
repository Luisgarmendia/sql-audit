<script>
  import { DASHBOARD_RANGES, RANGES, categoryLabel } from "./constants.js";
  import { deltaInfo, safeList } from "./dashboard.js";
  import {
    attentionAllClear,
    attentionDestination,
    attentionLabelKey,
    attentionModel,
    invalidIntegrityInstances,
  } from "./attention.js";
  import {
    bucketBounds,
    displayZone,
    fmtClock,
    fmtDateTime,
    fmtExact,
    fmtNumber,
    fmtRelative,
  } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import ActivityChart from "./ActivityChart.svelte";
  import HealthCard from "./HealthCard.svelte";

  let {
    data,
    loading,
    failed,
    now,
    range,
    instance,
    instanceOptions,
    freshnessText,
    freshnessTitle,
    onRange,
    onInstance,
    onRefresh,
    onRetry,
    onAudit,
    onOpenEvent,
    onNavigate,
    onFilterAudit,
    onOpenAlarms,
    agents = null,
    onOpenAgents,
    onOpenIntegrity,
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

  const summaryItems = [
    { key: "events", prevKey: "events", patch: {} },
    { key: "failed", prevKey: "failed", patch: { outcome: "failed" }, bad: true },
    { key: "failed_logins", prevKey: "failed_logins", patch: { category: "login", outcome: "failed" }, bad: true },
    { key: "ddl", prevKey: "ddl", patch: { category: "ddl" } },
    { key: "permission", prevKey: "permission_changes", patch: { category: "permission" } },
  ];

  let previous = $derived(data?.previous || null);
  let byDatabase = $derived(safeList(data?.by_database));
  let topObjects = $derived(safeList(data?.top_objects));
  let topApplications = $derived(safeList(data?.top_applications));
  let recentIncidents = $derived.by(() => {
    if (Array.isArray(data?.recent_incidents)) return safeList(data.recent_incidents);
    return safeList(data?.incidents?.latest);
  });
  let agentsByVersion = $derived(safeList(data?.agents_by_version));
  let instancesWithoutInventory = $derived(safeList(data?.instances_without_inventory));
  let attention = $derived(attentionModel(data?.attention));
  let invalidIntegrity = $derived(attention ? invalidIntegrityInstances(attention.integrity) : []);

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

  function previousFor(item) {
    const value = previous ? previous[item.prevKey] : null;
    return Number.isFinite(value) ? value : null;
  }

  function deltaLabel(delta) {
    if (delta.state === "up") return t("dashboard.deltaUp", { pct: delta.pct });
    if (delta.state === "down") return t("dashboard.deltaDown", { pct: delta.pct });
    if (delta.state === "flat") return t("dashboard.deltaFlat");
    return t("dashboard.deltaNeutral");
  }

  function deltaArrow(delta) {
    if (delta.state === "up") return "▲";
    if (delta.state === "down") return "▼";
    if (delta.state === "flat") return "→";
    return "–";
  }

  function deltaText(delta) {
    if (delta.state === "up") return "+" + delta.pct + "%";
    if (delta.state === "down") return "−" + delta.pct + "%";
    if (delta.state === "flat") return "0%";
    return "";
  }

  function openDatabase(row) {
    const patch = {};
    if (row.instance_id) patch.instance = row.instance_id;
    if (row.database_name) patch.database = row.database_name;
    onFilterAudit(patch);
  }

  function openObject(row) {
    if (!row.object_name) return;
    onFilterAudit({ object: row.object_name });
  }

  function incidentTime(inc) {
    return inc.last_event_at || inc.opened_at || "";
  }

  function incidentRule(inc) {
    return inc.rule_name || inc.rule_id || t("dashboard.unknownRule");
  }

  function alarmStatusLabel(value) {
    if (!value) return "—";
    return ["open", "ack", "resolved"].includes(value) ? t("alarmStatus." + value) : value;
  }

  function openRule(inc) {
    onOpenAlarms(inc.rule_id || "");
  }

  function attentionItemLabel(item) {
    return t(attentionLabelKey(item.code), { code: item.code || "—" });
  }

  function attentionItemInstance(item) {
    return item.instance_name || item.instance_id || "";
  }

  function maintenanceInstance(win) {
    return win.instance_name || win.instance_id || t("attention.allInstances");
  }

  function activateAttention(item) {
    const destination = attentionDestination(item);
    if (destination === "agents") {
      if (onOpenAgents) onOpenAgents(item.instance_id || "");
      else onNavigate?.("agents");
    } else if (destination === "integrity") {
      if (onOpenIntegrity && item.instance_id) onOpenIntegrity(item.instance_id);
      else onNavigate?.("agents");
    } else if (destination === "deliveries") {
      onNavigate?.("settings");
    } else if (destination === "maintenance") {
      openMaintenance();
    }
  }

  function openMaintenance() {
    onNavigate?.("alarms");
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
    <span class="dash-fresh" role="status" title={freshnessTitle}>{freshnessText}</span>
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

    {#if attention}
      <section class="att" aria-labelledby="attention-title">
        <div class="dash-panel att-panel">
          <h2 id="attention-title" class="dash-title">{t("attention.title")} <span>{t("attention.sub")}</span></h2>
          {#if attentionAllClear(attention)}
            <p class="att-clear" role="status"><span aria-hidden="true">✓</span> {t("attention.allClear")}</p>
          {:else if attention.items.length > 0}
            <ul class="att-items" aria-label={t("attention.itemsAria")}>
              {#each attention.items as item, i (item.kind + ":" + item.code + ":" + (item.instance_id || "") + ":" + i)}
                {@const destination = attentionDestination(item)}
                {@const inst = attentionItemInstance(item)}
                <li class={"att-item sev-" + item.severity}>
                  {#if destination}
                    <button
                      type="button"
                      class="att-row"
                      onclick={() => activateAttention(item)}
                      aria-label={t("attention.open", { label: attentionItemLabel(item) })}
                    >
                      <span class="att-sev">
                        <span aria-hidden="true">{item.severity === "critical" ? "■" : item.severity === "warn" ? "▲" : "●"}</span>
                        {t("attention.severity." + item.severity)}
                      </span>
                      <span class="att-label">{attentionItemLabel(item)}</span>
                      {#if inst}<span class="att-inst">{inst}</span>{/if}
                      {#if item.count > 0}
                        <span class="att-count" aria-label={t("attention.countAria", { count: fmtNumber(item.count) })}>×{fmtNumber(item.count)}</span>
                      {/if}
                      {#if item.last_at}
                        <time class="att-when" datetime={item.last_at} title={fmtExact(item.last_at)}>{fmtRelative(item.last_at, now)}</time>
                      {/if}
                    </button>
                  {:else}
                    <div class="att-row static">
                      <span class="att-sev">
                        <span aria-hidden="true">{item.severity === "critical" ? "■" : item.severity === "warn" ? "▲" : "●"}</span>
                        {t("attention.severity." + item.severity)}
                      </span>
                      <span class="att-label">{attentionItemLabel(item)}</span>
                      {#if inst}<span class="att-inst">{inst}</span>{/if}
                      {#if item.count > 0}
                        <span class="att-count" aria-label={t("attention.countAria", { count: fmtNumber(item.count) })}>×{fmtNumber(item.count)}</span>
                      {/if}
                      {#if item.last_at}
                        <time class="att-when" datetime={item.last_at} title={fmtExact(item.last_at)}>{fmtRelative(item.last_at, now)}</time>
                      {/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </div>

        {#if attention.maintenance.length > 0}
          <div class="dash-panel att-maint">
            <h3 class="dash-sub">{t("attention.maintenanceTitle")}</h3>
            <ul class="att-maint-list" aria-label={t("attention.maintenanceAria")}>
              {#each attention.maintenance as win, i (win.id || i)}
                <li>
                  <button
                    type="button"
                    class="att-maint-row"
                    onclick={openMaintenance}
                    title={t("attention.openMaintenance")}
                    aria-label={t("attention.openMaintenanceFor", { instance: maintenanceInstance(win) })}
                  >
                    <span class="att-maint-inst">{maintenanceInstance(win)}</span>
                    <span class="att-maint-when">
                      <time datetime={win.starts_at || ""} title={fmtExact(win.starts_at)}>{fmtDateTime(win.starts_at)}</time>
                      –
                      <time datetime={win.ends_at || ""} title={fmtExact(win.ends_at)}>{fmtDateTime(win.ends_at)}</time>
                    </span>
                    {#if win.note}<span class="att-maint-note">{win.note}</span>{/if}
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/if}

        <div class="att-widgets" aria-label={t("attention.widgetsAria")}>
          <div class="dash-panel att-widget">
            <h3 class="dash-sub">{t("attention.integrityTitle")}</h3>
            <dl class="att-facts">
              <div>
                <dt>{t("attention.lastSeal")}</dt>
                <dd>
                  {#if attention.integrity.last_seal_at}
                    <time datetime={attention.integrity.last_seal_at} title={fmtExact(attention.integrity.last_seal_at)}>
                      {fmtRelative(attention.integrity.last_seal_at, now)}
                    </time>
                  {:else}—{/if}
                </dd>
              </div>
              <div>
                <dt>{t("attention.missingHours")}</dt>
                <dd>{fmtNumber(attention.integrity.missing_hours)}</dd>
              </div>
              <div>
                <dt>{t("attention.invalidInstances")}</dt>
                <dd>{fmtNumber(invalidIntegrity.length)}</dd>
              </div>
            </dl>
            {#if invalidIntegrity.length > 0}
              <ul class="att-invalid-list">
                {#each invalidIntegrity as row, i (row.instance_id || i)}
                  <li>{row.name || row.instance_id || "—"}</li>
                {/each}
              </ul>
            {/if}
          </div>
          <div class="dash-panel att-widget">
            <h3 class="dash-sub">{t("attention.deliveriesTitle")}</h3>
            <dl class="att-facts">
              <div>
                <dt>{t("attention.failedDeliveries")}</dt>
                <dd>{fmtNumber(attention.deliveries.failed)}</dd>
              </div>
              <div>
                <dt>{t("attention.lastFailed")}</dt>
                <dd>
                  {#if attention.deliveries.last_failed_at}
                    <time datetime={attention.deliveries.last_failed_at} title={fmtExact(attention.deliveries.last_failed_at)}>
                      {fmtRelative(attention.deliveries.last_failed_at, now)}
                    </time>
                  {:else}—{/if}
                </dd>
              </div>
            </dl>
          </div>
          <div class="dash-panel att-widget">
            <h3 class="dash-sub">{t("attention.baselineTitle")}</h3>
            <dl class="att-facts">
              <div>
                <dt>{t("attention.baselineChanges")}</dt>
                <dd>{fmtNumber(attention.baseline.changes)}</dd>
              </div>
              <div>
                <dt>{t("attention.lastChange")}</dt>
                <dd>
                  {#if attention.baseline.last_change_at}
                    <time datetime={attention.baseline.last_change_at} title={fmtExact(attention.baseline.last_change_at)}>
                      {fmtRelative(attention.baseline.last_change_at, now)}
                    </time>
                  {:else}—{/if}
                </dd>
              </div>
            </dl>
          </div>
        </div>
      </section>
    {/if}

    <ul class="summary" aria-label={t("dashboard.summaryAria")}>
      {#each summaryItems as item (item.key)}
        {@const current = data.totals?.[item.key] || 0}
        {@const delta = deltaInfo(current, previousFor(item))}
        <li>
          <button
            type="button"
            class="summary-item"
            class:bad={item.bad && current > 0}
            onclick={() => onAudit(windowPatch(item.patch))}
            title={t("dashboard.openAuditFor", { label: t("dashboard.summary." + item.key) })}
          >
            <b>{fmtNumber(current)}</b>
            <span>{t("dashboard.summary." + item.key)}</span>
            <span class={"delta " + delta.state}>
              <span class="sr-only">{deltaLabel(delta)}</span>
              <span aria-hidden="true">{deltaArrow(delta)}{deltaText(delta) ? " " + deltaText(delta) : ""}</span>
            </span>
          </button>
        </li>
      {/each}
    </ul>

    <HealthCard {agents} {instance} {now} {onOpenAgents} />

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
          zone={displayZone()}
          onBucket={(bucket) => onAudit(bucketBounds(bucket, data.range.bucket_seconds))}
        />
      {/if}
    </div>

    <div class="dash-panel">
      <h2 class="dash-title">{t("dashboard.breakdowns")} <span>{t("dashboard.breakdownsSub")}</span></h2>
      <div class="rank-cols breakdown-cols">
        <div>
          <h3 class="dash-sub">{t("dashboard.byDatabase")}</h3>
          {#if byDatabase.length === 0}
            <p class="dash-none">{t("dashboard.noByDatabase")}</p>
          {:else}
            <ol class="rank">
              {#each byDatabase as row, i (i)}
                <li>
                  <button
                    type="button"
                    class="rank-row"
                    onclick={() => openDatabase(row)}
                    title={t("dashboard.openDatabaseAudit", { name: row.database_name || "—" })}
                  >
                    <span class="rank-name">{row.database_name || "—"}</span>
                    <span class="rank-scope">{row.instance_id || "—"}</span>
                    <b class="rank-count">{fmtNumber(row.count || 0)}</b>
                  </button>
                </li>
              {/each}
            </ol>
          {/if}
        </div>
        <div>
          <h3 class="dash-sub">{t("dashboard.topObjects")}</h3>
          {#if topObjects.length === 0}
            <p class="dash-none">{t("dashboard.noTopObjects")}</p>
          {:else}
            <ol class="rank">
              {#each topObjects as row, i (i)}
                <li>
                  <button
                    type="button"
                    class="rank-row two"
                    onclick={() => openObject(row)}
                    title={t("dashboard.openObjectAudit", { name: row.object_name || "—" })}
                  >
                    <span class="rank-name">{row.object_name || "—"}</span>
                    <b class="rank-count">{fmtNumber(row.count || 0)}</b>
                  </button>
                </li>
              {/each}
            </ol>
          {/if}
        </div>
        <div>
          <h3 class="dash-sub">{t("dashboard.topApplications")}</h3>
          {#if topApplications.length === 0}
            <p class="dash-none">{t("dashboard.noTopApplications")}</p>
          {:else}
            <ol class="rank">
              {#each topApplications as row, i (i)}
                <li class="rank-row two static">
                  <span class="rank-name">{row.application_name || "—"}</span>
                  <b class="rank-count">{fmtNumber(row.count || 0)}</b>
                </li>
              {/each}
            </ol>
          {/if}
        </div>
      </div>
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
        {#if recentIncidents.length === 0}
          <p class="dash-none">{t("dashboard.noIncidents")}</p>
        {:else}
          <ul class="incident-list" aria-label={t("dashboard.recentIncidentsAria")}>
            {#each recentIncidents as inc, i (i)}
              {@const when = incidentTime(inc)}
              <li>
                <button
                  type="button"
                  class="incident-row"
                  onclick={() => openRule(inc)}
                  title={t("dashboard.openRuleAlarms", { rule: incidentRule(inc) })}
                >
                  <span class={"inc-status st-" + (inc.status || "")}>{alarmStatusLabel(inc.status)}</span>
                  <span class="incident-rule">{incidentRule(inc)}</span>
                  <b class="incident-count">{fmtNumber(inc.event_count || 0)}</b>
                  {#if when}
                    <time class="incident-time" datetime={when} title={fmtExact(when)}>{fmtRelative(when, now)}</time>
                  {:else}
                    <span class="incident-time">—</span>
                  {/if}
                </button>
              </li>
            {/each}
          </ul>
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
                      <span class="sr-only">{fmtClock(item.occurred_at)}{displayZone() ? "" : " UTC"}</span>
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
        <h3 class="dash-sub health-head">{t("dashboard.fleetHealth")}</h3>
        <div class="health-grid">
          <div class="health-block">
            <h4 class="health-title">{t("dashboard.agentsByVersion")}</h4>
            {#if agentsByVersion.length === 0}
              <p class="dash-none">{t("dashboard.noVersions")}</p>
            {:else}
              <ul class="health-list">
                {#each agentsByVersion as row, i (i)}
                  <li>
                    <span class="health-name">{row.version ? row.version : t("dashboard.unknownVersion")}</span>
                    <b>{fmtNumber(row.count || 0)}</b>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
          <div class="health-block">
            <h4 class="health-title">{t("dashboard.certsExpiring")}</h4>
            {#if typeof data.certs_expiring_30d === "number" && Number.isFinite(data.certs_expiring_30d)}
              <p class="health-number" class:bad={data.certs_expiring_30d > 0}>{fmtNumber(data.certs_expiring_30d)}</p>
            {:else}
              <p class="dash-none">{t("dashboard.noData")}</p>
            {/if}
          </div>
          <div class="health-block">
            <h4 class="health-title">{t("dashboard.noInventory")}</h4>
            {#if instancesWithoutInventory.length === 0}
              <p class="dash-none">{t("dashboard.noMissingInventory")}</p>
            {:else}
              <ul class="health-list">
                {#each instancesWithoutInventory as row, i (i)}
                  <li>
                    <span class="health-name" title={row.instance_id || ""}>{row.name || row.instance_id || "—"}</span>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        </div>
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
    .breakdown-cols,
    .health-grid {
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
  .delta {
    color: var(--faint);
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
  }
  .delta.up,
  .delta.down {
    color: var(--muted);
  }
  .breakdown-cols {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
  .rank-scope {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--faint);
    font-size: 10.5px;
  }
  .rank-row.two {
    grid-template-columns: minmax(0, 1fr) auto;
  }
  .rank-row.static {
    cursor: default;
  }
  .incident-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .incident-row {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto auto;
    gap: 8px;
    align-items: baseline;
    width: 100%;
    padding: 4px;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: transparent;
    text-align: left;
    font-size: 11.5px;
  }
  .incident-row:hover {
    background: var(--hover-bg);
  }
  .incident-rule {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .incident-count {
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .incident-time {
    color: var(--faint);
    font-size: 10.5px;
    white-space: nowrap;
  }
  .health-head {
    margin-top: 10px;
  }
  .health-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }
  .health-block {
    min-width: 0;
  }
  .health-title {
    margin: 0 0 4px;
    font-size: 10px;
    font-weight: 400;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--faint);
  }
  .health-list {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 11.5px;
  }
  .health-list li {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 0;
    border-bottom: 1px solid var(--line);
  }
  .health-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .health-number {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .health-number.bad {
    color: var(--warn);
  }
  .att {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }
  .att-clear {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    color: var(--ok);
    font-size: 11.5px;
  }
  .att-items {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .att-item {
    min-width: 0;
    border-left: 3px solid var(--accent);
  }
  .att-item.sev-critical {
    border-left-color: var(--fail);
  }
  .att-item.sev-warn {
    border-left-color: var(--warn);
  }
  .att-item.sev-info {
    border-left-color: var(--accent);
  }
  .att-row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    width: 100%;
    min-height: 28px;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-left: 0;
    background: var(--bg-3);
    color: var(--muted);
    text-align: left;
    font: inherit;
    font-size: 11.5px;
  }
  button.att-row {
    cursor: pointer;
  }
  button.att-row:hover,
  button.att-row:focus-visible {
    background: var(--hover-bg);
    border-color: var(--accent);
  }
  .att-row.static {
    cursor: default;
  }
  .att-sev {
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    white-space: nowrap;
  }
  .att-item.sev-critical .att-sev {
    color: var(--fail);
  }
  .att-item.sev-warn .att-sev {
    color: var(--warn);
  }
  .att-item.sev-info .att-sev {
    color: var(--accent);
  }
  .att-label {
    color: var(--text);
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .att-inst {
    color: var(--muted);
    overflow-wrap: anywhere;
  }
  .att-count {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .att-when {
    margin-left: auto;
    color: var(--faint);
    font-size: 10.5px;
    white-space: nowrap;
  }
  .att-maint {
    border-left: 3px solid var(--warn);
  }
  .att-maint-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .att-maint-row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    width: 100%;
    min-height: 28px;
    padding: 4px 8px;
    border: 1px solid var(--line);
    background: var(--bg-3);
    color: var(--muted);
    text-align: left;
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
  }
  .att-maint-row:hover,
  .att-maint-row:focus-visible {
    background: var(--hover-bg);
    border-color: var(--accent);
  }
  button.att-row:focus-visible,
  button.att-maint-row:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .att-maint-inst {
    color: var(--text);
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .att-maint-when {
    color: var(--muted);
    font-size: 10.5px;
  }
  .att-maint-note {
    flex-basis: 100%;
    color: var(--faint);
    font-size: 10.5px;
    overflow-wrap: anywhere;
  }
  .att-widgets {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
    min-width: 0;
  }
  .att-widget {
    min-width: 0;
  }
  .att-facts {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .att-facts > div {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 0;
    border-bottom: 1px solid var(--line);
  }
  .att-facts dt {
    color: var(--faint);
    font-size: 10.5px;
  }
  .att-facts dd {
    margin: 0;
    color: var(--text);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    text-align: right;
    overflow-wrap: anywhere;
  }
  .att-invalid-list {
    margin: 4px 0 0;
    padding-left: 16px;
    color: var(--fail);
    font-size: 10.5px;
    overflow-wrap: anywhere;
  }
  @media (max-width: 960px) {
    .att-widgets {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  @media (max-width: 720px) {
    .att-when {
      margin-left: 0;
    }
  }
</style>
