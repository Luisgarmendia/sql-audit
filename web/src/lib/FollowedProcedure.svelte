<script>
  import { onDestroy, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { hourlyExecutionBuckets, procedureMetrics } from "./inventoryView.js";

  let {
    procedure,
    now = Date.now(),
    refreshToken = 0,
    ro = false,
    unfollowing = false,
    onViewEvents,
    onUnfollow,
  } = $props();

  let summary = $state(null);
  let events = $state(null);
  let loading = $state(true);
  let error = $state("");
  let eventsLoading = $state(true);
  let eventsError = $state("");
  let summarySeq = 0;
  let eventsSeq = 0;
  let summaryAbort = null;
  let eventsAbort = null;

  let reference = $derived(
    (procedure?.schema_name || "") + "." + (procedure?.table_name || "")
  );
  let status = $derived(procedure?.status === "covered" ? "covered" : "pending");
  let metrics = $derived(procedureMetrics(summary));
  let buckets = $derived(hourlyExecutionBuckets(Array.isArray(events) ? events : [], now));
  let maxBucket = $derived(buckets.reduce((max, count) => Math.max(max, count), 0));
  let latestEvents = $derived.by(() => {
    const list = Array.isArray(events) ? events : [];
    return [...list]
      .sort((a, b) => String(b?.occurred_at || "").localeCompare(String(a?.occurred_at || "")))
      .slice(0, 3);
  });

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function barHeight(count) {
    if (!(maxBucket > 0) || !(count > 0)) return 2;
    return Math.max(6, Math.round((count / maxBucket) * 100));
  }

  function eventKey(event, index) {
    return event?.id || index;
  }

  async function loadSummary() {
    if (!procedure) return;
    const seq = ++summarySeq;
    summaryAbort?.abort();
    const controller = new AbortController();
    summaryAbort = controller;
    loading = true;
    error = "";
    const params = new URLSearchParams();
    params.set("instance_id", procedure.instance_id || "");
    params.set("database_name", procedure.database_name || "");
    params.set("schema_name", procedure.schema_name || "");
    params.set("table_name", procedure.table_name || "");
    params.set("range", "24h");
    try {
      const data = await apiJSON("/api/followed-tables/summary?" + params.toString(), {
        signal: controller.signal,
      });
      if (seq !== summarySeq) return;
      summary = {
        range: typeof data?.range === "string" ? data.range : "24h",
        events: Number.isFinite(Number(data?.events)) ? Number(data.events) : 0,
        last_event_at: data?.last_event_at || null,
        by_action: Array.isArray(data?.by_action) ? data.by_action : [],
        by_principal: Array.isArray(data?.by_principal) ? data.by_principal : [],
      };
    } catch (err) {
      if (seq !== summarySeq || err?.name === "AbortError") return;
      summary = null;
      error = t("procedures.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === summarySeq) loading = false;
    }
  }

  async function loadEvents() {
    if (!procedure) return;
    const seq = ++eventsSeq;
    eventsAbort?.abort();
    const controller = new AbortController();
    eventsAbort = controller;
    eventsLoading = true;
    eventsError = "";
    const ref = (procedure.schema_name || "") + "." + (procedure.table_name || "");
    const from = new Date(Date.now() - 24 * 60 * 60 * 1000).toISOString();
    const params = new URLSearchParams();
    params.set("instance", procedure.instance_id || "");
    params.set("database", procedure.database_name || "");
    params.set("object", ref);
    params.set("action", "EXECUTE");
    params.set("from", from);
    params.set("limit", "500");
    try {
      const data = await apiJSON("/api/events?" + params.toString(), {
        signal: controller.signal,
      });
      if (seq !== eventsSeq) return;
      events = Array.isArray(data?.items) ? data.items : [];
    } catch (err) {
      if (seq !== eventsSeq || err?.name === "AbortError") return;
      events = null;
      eventsError = t("procedures.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === eventsSeq) eventsLoading = false;
    }
  }

  $effect(() => {
    void refreshToken;
    void procedure?.instance_id;
    void procedure?.database_name;
    void procedure?.schema_name;
    void procedure?.table_name;
    untrack(() => {
      loadSummary();
      loadEvents();
    });
  });

  onDestroy(() => {
    summarySeq++;
    summaryAbort?.abort();
    eventsSeq++;
    eventsAbort?.abort();
  });
</script>

<article class="followed-proc" aria-label={reference}>
  <div class="proc-head">
    <h6 class="proc-name">{reference}</h6>
    {#if procedure?.label}
      <span class="table-label-badge">{procedure.label}</span>
    {/if}
    <span class={"followed-badge " + status}>{t("tables.followed." + status)}</span>
  </div>

  {#if error}
    <div class="error-banner preview-state" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={() => loadSummary()} disabled={loading}>
        {t("common.retry")}
      </button>
    </div>
  {:else if loading && !summary}
    <p class="c-faint preview-state" role="status">{t("procedures.loading")}</p>
  {:else if summary}
    <div class="procedure-kpis">
      <div class="summary-stat">
        <span class="summary-label">{t("procedures.executions24h")}</span>
        <span class="summary-value">{fmtNumber(metrics.executions)}</span>
      </div>
      <div class="summary-stat">
        <span class="summary-label">{t("procedures.lastExecution")}</span>
        <span class="summary-value">
          {#if metrics.lastExecutionAt}
            <time datetime={metrics.lastExecutionAt} title={fmtExact(metrics.lastExecutionAt)}>
              {fmtRelative(metrics.lastExecutionAt, now)}
            </time>
          {:else}
            <span class="c-faint">—</span>
          {/if}
        </span>
      </div>
      <div class="summary-stat">
        <span class="summary-label">{t("procedures.accounts")}</span>
        <span class="summary-value">{fmtNumber(metrics.accounts)}</span>
      </div>
    </div>

    {#if eventsError}
      <div class="error-banner preview-state" role="alert">
        <span>{eventsError}</span>
        <button type="button" class="copy-btn" onclick={() => loadEvents()} disabled={eventsLoading}>
          {t("common.retry")}
        </button>
      </div>
    {:else if eventsLoading && !events}
      <p class="c-faint preview-state" role="status">{t("procedures.loading")}</p>
    {:else if latestEvents.length > 0}
      <div class="procedure-bars" aria-hidden="true">
        {#each buckets as count, index (index)}
          <i
            class:hot={count > 0 && count >= maxBucket * 0.75}
            style={"height: " + barHeight(count) + "%"}
          ></i>
        {/each}
      </div>
      <div class="procedure-bar-cap">
        <span>{t("procedures.last24h")}</span>
        <span>{t("procedures.hourlyCaption")}</span>
        <span>{t("procedures.now")}</span>
      </div>
      <table class="deck procedure-latest" aria-label={t("procedures.latestExecutions")}>
        <thead>
          <tr>
            <th scope="col">{t("procedures.thTime")}</th>
            <th scope="col">{t("procedures.thAccount")}</th>
            <th scope="col">{t("procedures.thApplication")}</th>
            <th scope="col">{t("procedures.thResult")}</th>
          </tr>
        </thead>
        <tbody>
          {#each latestEvents as event, index (eventKey(event, index))}
            <tr>
              <td class="c-time">
                <time datetime={event.occurred_at} title={fmtExact(event.occurred_at)}>
                  {fmtRelative(event.occurred_at, now)}
                </time>
              </td>
              <td class="c-principal">{event.principal || "—"}</td>
              <td class="c-dim">{event.application_name || "—"}</td>
              <td class={event.success ? "procedure-ok" : "procedure-fail"}>
                {event.success ? t("procedures.success") : t("procedures.failed")}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="c-faint preview-state">{t("procedures.noExecutions24h")}</p>
    {/if}

    <div class="procedure-actions">
      <button type="button" class="copy-btn primary" onclick={() => onViewEvents?.(procedure)}>
        {t("procedures.viewAllEvents")}
      </button>
      <button
        type="button"
        class="copy-btn danger"
        disabled={ro || unfollowing}
        onclick={() => onUnfollow?.(procedure)}
      >{unfollowing ? t("tables.unfollowing") : t("tables.unfollow")}</button>
    </div>
  {:else}
    <p class="c-faint preview-state">{t("procedures.noExecutions24h")}</p>
  {/if}
</article>
