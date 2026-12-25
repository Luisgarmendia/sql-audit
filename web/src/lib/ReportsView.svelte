<script>
  import { untrack } from "svelte";
  import ActivityChart from "./ActivityChart.svelte";
  import ReportSchedules from "./ReportSchedules.svelte";
  import { apiDownload, apiJSON, saveReport } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { CATEGORIES, categoryLabel } from "./constants.js";
  import { fmtIso, fmtNumber, fmtZoned, isoToZoneInput, knownZone, zoneInputToISO } from "./format.js";
  import { getLocale, t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";
  import {
    bucketWindow,
    changeInfo,
    comparisonRows,
    decisionJump,
    decisionPayload,
    decisionStatusClass,
    decisionSubject,
    decisionsPath,
    DECISION_COMMENT_MAX,
    DECISION_SCOPES,
    DECISION_STATUSES,
    drillRange,
    exportPath,
    instanceTruncation,
    presetLabelKey,
    reasonText,
    riskCountKey,
    reportFileName,
    principalFilter,
    rangeLabelKey,
    reportPath,
    reportZone,
    REPORT_RANGES,
    RISK_PRESETS,
    statusLabelKey,
    trendSeries,
    validateDecision,
  } from "./reports.js";

  let { instances = [], filters, onChange = () => {}, onOpenAudit = () => {}, refreshToken = 0 } = $props();

  const TABS = ["principal", "instance", "risk", "trends", "decisions"];
  const MAX_DECISION_LIMIT = 100;

  let tab = $state("principal");
  let viewer = $derived(isViewer());
  // The URL's zone, else the platform setting.
  let chosenZone = $derived(reportZone(filters.timezone, platformZone.zone));
  let period = $derived({ range: filters.range, from: filters.from, to: filters.to, timezone: chosenZone });
  let rangeReady = $derived(filters.range !== "custom" || Boolean(filters.from && filters.to));
  let selectedPreset = $derived(RISK_PRESETS.includes(filters.preset) ? filters.preset : RISK_PRESETS[0]);
  let trendGranularity = $state("day");

  let instanceOptions = $derived.by(() => {
    const options = (instances || []).map((inst) => ({
      value: inst.id,
      label: inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id,
    }));
    if (filters.instance && !options.some((option) => option.value === filters.instance)) {
      options.push({ value: filters.instance, label: filters.instance });
    }
    return options;
  });

  let principalDraft = $state("");
  $effect(() => {
    principalDraft = filters.principal;
  });

  let loadTick = $state(0);
  let principalData = $state(null);
  let principalLoading = $state(false);
  let principalError = $state("");
  let instanceData = $state(null);
  let instanceLoading = $state(false);
  let instanceError = $state("");
  let riskRows = $state(null);
  let riskCounts = $state({});
  let riskLoading = $state(false);
  let riskError = $state("");
  let decisions = $state({ items: [], total: 0, limit: MAX_DECISION_LIMIT, offset: 0 });
  let decisionsLoading = $state(false);
  let decisionsError = $state("");

  let principalSeq = 0;
  let instanceSeq = 0;
  let riskRowsSeq = 0;
  let riskCountsSeq = 0;
  let decisionsSeq = 0;

  let decisionFilters = $state({
    scope: "",
    subject: "",
    status: "",
    pending: false,
    offset: 0,
  });

  let exportBusy = $state("");
  let exportError = $state("");
  let exportNotice = $state("");

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  // Period resolved by the server for the report on screen; none while there is
  // no report to show.
  let shownRange = $derived.by(() => {
    if (tab === "principal") return principalError ? null : (principalData?.range ?? null);
    if (tab === "risk") return riskError ? null : (riskRows?.range ?? null);
    if (tab === "decisions" || instanceError) return null;
    return instanceData?.range ?? null;
  });

  // Zone every time of this view is shown in: the one of the report on screen,
  // else the chosen one.
  let zone = $derived(knownZone(shownRange?.timezone || chosenZone));
  let inputZone = $derived(knownZone(chosenZone));

  function boundsText(from, to) {
    return fmtZoned(from, zone) + " → " + fmtZoned(to, zone);
  }

  function customFrom() {
    return isoToZoneInput(filters.from, inputZone);
  }

  function customTo() {
    return isoToZoneInput(filters.to, inputZone);
  }

  function setCustomFrom(value) {
    onChange({ range: "custom", from: zoneInputToISO(value, inputZone) });
  }

  function setCustomTo(value) {
    onChange({ range: "custom", to: zoneInputToISO(value, inputZone) });
  }

  function selectRange(range) {
    if (range === "custom" && (!filters.from || !filters.to) && shownRange) {
      onChange(drillRange(shownRange));
      return;
    }
    onChange({ range });
  }

  async function loadPrincipal() {
    const seq = ++principalSeq;
    if (!filters.principal) {
      principalData = null;
      principalError = "";
      principalLoading = false;
      return;
    }
    principalLoading = true;
    principalError = "";
    try {
      const data = await apiJSON(
        reportPath("principal", { principal: filters.principal, instance: filters.instance }, period)
      );
      if (seq !== principalSeq) return;
      principalData = data;
    } catch (err) {
      if (seq !== principalSeq) return;
      principalError = t("reports.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === principalSeq) principalLoading = false;
    }
  }

  async function loadInstance() {
    const seq = ++instanceSeq;
    instanceLoading = true;
    instanceError = "";
    try {
      const data = await apiJSON(reportPath("instance", { instance: filters.instance }, period));
      if (seq !== instanceSeq) return;
      instanceData = data;
    } catch (err) {
      if (seq !== instanceSeq) return;
      instanceError = t("reports.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === instanceSeq) instanceLoading = false;
    }
  }

  async function loadRiskCounts() {
    const seq = ++riskCountsSeq;
    const results = await Promise.allSettled(
      RISK_PRESETS.map((preset) =>
        apiJSON(reportPath("risk", { preset, instance: filters.instance, dba: filters.dba }, period))
      )
    );
    if (seq !== riskCountsSeq) return;
    const next = {};
    RISK_PRESETS.forEach((preset, index) => {
      const result = results[index];
      next[preset] = result.status === "fulfilled" ? result.value.total : null;
    });
    riskCounts = next;
  }

  async function loadRiskRows() {
    const seq = ++riskRowsSeq;
    riskLoading = true;
    riskError = "";
    try {
      const data = await apiJSON(
        reportPath("risk", { preset: selectedPreset, instance: filters.instance, dba: filters.dba }, period)
      );
      if (seq !== riskRowsSeq) return;
      riskRows = data;
    } catch (err) {
      if (seq !== riskRowsSeq) return;
      riskError = t("reports.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === riskRowsSeq) riskLoading = false;
    }
  }

  async function loadDecisions() {
    const seq = ++decisionsSeq;
    decisionsLoading = true;
    decisionsError = "";
    try {
      const data = await apiJSON(
        decisionsPath({
          scope: decisionFilters.scope,
          subject: decisionFilters.subject,
          status: decisionFilters.status,
          pending: decisionFilters.pending,
          limit: MAX_DECISION_LIMIT,
          offset: decisionFilters.offset,
        })
      );
      if (seq !== decisionsSeq) return;
      decisions = {
        items: data.items || [],
        total: data.total || 0,
        limit: data.limit || MAX_DECISION_LIMIT,
        offset: data.offset || 0,
      };
    } catch (err) {
      if (seq !== decisionsSeq) return;
      decisionsError = t("reports.loadFailed") + ": " + errMsg(err);
    } finally {
      if (seq === decisionsSeq) decisionsLoading = false;
    }
  }

  $effect(() => {
    void tab;
    void filters.range;
    void filters.from;
    void filters.to;
    void filters.instance;
    void filters.principal;
    void chosenZone;
    void refreshToken;
    void loadTick;
    if (tab !== "principal" || !rangeReady) return;
    untrack(loadPrincipal);
  });

  $effect(() => {
    void tab;
    void filters.range;
    void filters.from;
    void filters.to;
    void filters.instance;
    void chosenZone;
    void refreshToken;
    void loadTick;
    if ((tab !== "instance" && tab !== "trends") || !rangeReady) return;
    untrack(loadInstance);
  });

  $effect(() => {
    void tab;
    void filters.range;
    void filters.from;
    void filters.to;
    void filters.instance;
    void chosenZone;
    void filters.dba;
    void refreshToken;
    void loadTick;
    if (tab !== "risk" || !rangeReady) return;
    untrack(loadRiskCounts);
  });

  $effect(() => {
    void tab;
    void selectedPreset;
    void filters.range;
    void filters.from;
    void filters.to;
    void filters.instance;
    void chosenZone;
    void filters.dba;
    void refreshToken;
    void loadTick;
    if (tab !== "risk" || !rangeReady) return;
    untrack(loadRiskRows);
  });

  $effect(() => {
    void tab;
    void decisionFilters.scope;
    void decisionFilters.subject;
    void decisionFilters.status;
    void decisionFilters.pending;
    void decisionFilters.offset;
    void refreshToken;
    void loadTick;
    if (tab !== "decisions") return;
    untrack(loadDecisions);
  });

  function setTab(next) {
    tab = next;
  }

  function onTabKeydown(event) {
    const index = TABS.indexOf(tab);
    let next = index;
    if (event.key === "ArrowRight") next = (index + 1) % TABS.length;
    else if (event.key === "ArrowLeft") next = (index - 1 + TABS.length) % TABS.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = TABS.length - 1;
    else return;
    event.preventDefault();
    tab = TABS[next];
    document.getElementById("report-tab-" + tab)?.focus();
  }

  function applyPrincipal(value) {
    const principal = principalFilter(value);
    principalDraft = principal;
    onChange({ principal });
  }

  function submitPrincipal(event) {
    event.preventDefault();
    applyPrincipal(principalDraft);
  }

  function clearPrincipal() {
    applyPrincipal("");
  }

  function onPrincipalKeydown(event) {
    if (event.key !== "Escape") return;
    event.preventDefault();
    clearPrincipal();
  }

  function openAudit(patch) {
    onOpenAudit({ ...drillRange(shownRange), ...patch });
  }

  function openRiskRow(row) {
    openAudit({ instance: row.instance_id || "", principal: row.principal || "", q: row.action || "" });
  }

  function openBucket(bucket) {
    onOpenAudit({ ...bucketWindow(bucket, shownRange), instance: filters.instance });
  }

  function exportFilters(kind) {
    if (kind === "principal") return { principal: filters.principal, instance: filters.instance };
    if (kind === "risk") {
      return { preset: selectedPreset, instance: filters.instance, dba: filters.dba };
    }
    return { instance: filters.instance };
  }

  let exportKind = $derived(
    tab === "principal" ? "principal" : tab === "risk" ? "risk" : tab === "trends" ? "trends" : "instance"
  );
  let exportSupported = $derived(tab !== "decisions");
  let exportReady = $derived(rangeReady && (tab !== "principal" || Boolean(filters.principal)));

  async function exportReport(format) {
    if (!exportSupported || exportBusy) return;
    const kind = exportKind;
    const key = kind + "-" + format;
    exportBusy = key;
    exportError = "";
    exportNotice = "";
    try {
      const path = exportPath(kind, format, exportFilters(kind), period);
      // No await before saveReport: the save picker needs the click.
      const saved = await saveReport(
        reportFileName(kind, format, period),
        format,
        async () => (await apiDownload(path)).blob
      );
      if (saved) {
        exportNotice = t(saved.downloaded ? "reports.exportDownloaded" : "reports.exportSaved", {
          file: saved.filename,
        });
      }
    } catch (err) {
      exportError = t("reports.exportFailed") + ": " + errMsg(err);
    } finally {
      exportBusy = "";
    }
  }

  let decisionScope = $derived(
    tab === "principal" ? "principal" : tab === "risk" ? "risk" : "instance"
  );
  let decisionSubjectValue = $derived(
    decisionSubject(decisionScope, {
      principal: filters.principal,
      instance: filters.instance,
      preset: selectedPreset,
    })
  );
  let latestDecision = $derived(
    tab === "principal"
      ? principalData?.latest_decision
      : tab === "risk"
        ? riskRows?.latest_decision
        : instanceData?.latest_decision
  );

  let decisionStatus = $state("revisado");
  let decisionComment = $state("");
  let decisionError = $state("");
  let decisionNotice = $state("");
  let decisionSaving = $state(false);
  let formSubject = "";

  $effect(() => {
    const subject = decisionSubjectValue;
    if (subject === formSubject) return;
    formSubject = subject;
    decisionStatus = latestDecision?.status || "revisado";
    decisionComment = "";
    decisionError = "";
    decisionNotice = "";
  });

  async function saveDecision() {
    const result = validateDecision({ status: decisionStatus, comment: decisionComment });
    if (!result.ok) {
      decisionError = t(result.error);
      return;
    }
    if (!decisionSubjectValue) {
      decisionError = t("reports.decision.errorSubject");
      return;
    }
    decisionSaving = true;
    decisionError = "";
    decisionNotice = "";
    try {
      await apiJSON("/api/reports/decisions", {
        method: "POST",
        body: decisionPayload({
          scope: decisionScope,
          subject: decisionSubjectValue,
          status: result.status,
          comment: result.comment,
          from: shownRange?.from,
          to: shownRange?.to,
        }),
      });
      decisionNotice = t("reports.decision.saved");
      decisionComment = "";
      loadTick++;
    } catch (err) {
      decisionError = t("reports.decision.saveFailed") + ": " + errMsg(err);
    } finally {
      decisionSaving = false;
    }
  }

  function jumpToDecision(decision) {
    const target = decisionJump(decision);
    if (!target) return;
    tab = target.tab;
    onChange(target.patch);
  }

  function setDecisionFilter(patch) {
    decisionFilters = { ...decisionFilters, ...patch, offset: patch.offset ?? 0 };
  }

  function decisionStatusText(status) {
    const key = statusLabelKey(status);
    return key ? t(key) : status || "—";
  }

  function presetText(preset) {
    const key = presetLabelKey(preset);
    return key ? t(key) : preset;
  }

  function trendPoints(granularity) {
    return instanceData?.trends?.[granularity] || [];
  }

  function bucketSeconds(granularity) {
    return granularity === "day" ? 86400 : 3600;
  }

  let pageCount = $derived(Math.max(1, Math.ceil((decisions.total || 0) / (decisions.limit || MAX_DECISION_LIMIT))));
  let pageNumber = $derived(Math.floor((decisions.offset || 0) / (decisions.limit || MAX_DECISION_LIMIT)) + 1);
  let commentLength = $derived(Array.from(decisionComment).length);
</script>

{#snippet statusChip(status)}
  <span class={"decision-chip " + decisionStatusClass(status)}>
    {decisionStatusText(status)}
  </span>
{/snippet}

{#snippet metric(label, value)}
  <div class="report-metric">
    <span class="report-metric-label">{label}</span>
    <b>{value}</b>
  </div>
{/snippet}

{#snippet topList(titleKey, rows, onPick)}
  <section class="report-block">
    <h4>{t(titleKey)}</h4>
    {#if rows && rows.length > 0}
      <ol class="report-top">
        {#each rows as row (row.value)}
          <li>
            {#if onPick}
              <button type="button" class="report-link" onclick={() => onPick(row)}>
                <span class="report-top-value">{row.value}</span>
                <span class="report-top-count">{fmtNumber(row.count)}</span>
              </button>
            {:else}
              <span class="report-top-value">{row.value}</span>
              <span class="report-top-count">{fmtNumber(row.count)}</span>
            {/if}
          </li>
        {/each}
      </ol>
    {:else}
      <p class="form-hint">{t("reports.emptyList")}</p>
    {/if}
  </section>
{/snippet}

{#snippet summaryBlock(summary)}
  {#if summary}
    <div class="report-metrics">
      {@render metric(t("reports.metric.total"), fmtNumber(summary.total))}
      {@render metric(t("reports.metric.failed"), fmtNumber(summary.failed))}
      {@render metric(t("reports.metric.successfulLogins"), fmtNumber(summary.successful_logins))}
      {@render metric(t("reports.metric.failedLogins"), fmtNumber(summary.failed_logins))}
      {@render metric(t("reports.metric.ddl"), fmtNumber(summary.ddl))}
      {@render metric(t("reports.metric.permission"), fmtNumber(summary.permission))}
      {@render metric(t("reports.metric.admin"), fmtNumber(summary.admin))}
      {@render metric(t("reports.metric.firstSeen"), fmtZoned(summary.first_seen, zone))}
      {@render metric(t("reports.metric.lastSeen"), fmtZoned(summary.last_seen, zone))}
    </div>
    <section class="report-block">
      <h4>{t("reports.byCategory")}</h4>
      <ul class="report-categories">
        {#each CATEGORIES as category (category.value)}
          <li class={"cat-" + category.value}>
            <span>{categoryLabel(category.value)}</span>
            <b>{fmtNumber(summary.by_category?.[category.value] || 0)}</b>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
{/snippet}

{#snippet decisionForm()}
  <section class="report-decision">
    <div class="report-decision-head">
      <h4>{t("reports.decision.latest")}</h4>
      {#if latestDecision}
        {@render statusChip(latestDecision.status)}
        <span class="form-hint">
          {latestDecision.author} · {fmtZoned(latestDecision.created_at, zone)}
        </span>
      {:else}
        <span class="form-hint">{t("reports.decision.none")}</span>
      {/if}
    </div>
    {#if latestDecision?.comment}
      <p class="report-decision-comment">{latestDecision.comment}</p>
    {/if}
    {#if !viewer}
      <div class="report-decision-form">
        <label class="f">
          <span class="f-label">{t("reports.decision.status")}</span>
          <select bind:value={decisionStatus} aria-label={t("reports.decision.statusAria")}>
            {#each DECISION_STATUSES as status (status)}
              <option value={status}>{decisionStatusText(status)}</option>
            {/each}
          </select>
        </label>
        <label class="f report-comment">
          <span class="f-label">{t("reports.decision.comment")}</span>
          <textarea
            bind:value={decisionComment}
            maxlength={DECISION_COMMENT_MAX}
            rows="2"
            placeholder={t("reports.decision.commentPlaceholder")}
            aria-label={t("reports.decision.commentAria")}
          ></textarea>
          <span class="f-label">{commentLength}/{DECISION_COMMENT_MAX}</span>
        </label>
        <button type="button" class="copy-btn primary" disabled={decisionSaving} onclick={saveDecision}>
          {decisionSaving ? t("reports.decision.saving") : t("reports.decision.save")}
        </button>
      </div>
      {#if decisionError}
        <div class="error-banner" role="alert">{decisionError}</div>
      {/if}
      {#if decisionNotice}
        <p class="form-ok" role="status">{decisionNotice}</p>
      {/if}
    {/if}
  </section>
{/snippet}

{#snippet exportBar()}
  <div class="report-export">
    {#if shownRange}
      <span class="form-hint">{boundsText(shownRange.from, shownRange.to)}</span>
    {/if}
    <span class="form-hint">{t("reports.zoneNote", { zone })}</span>
    {#if !rangeReady}
      <span class="form-hint">{t("reports.customHint")}</span>
    {/if}
    {#if exportSupported}
      <button
        type="button"
        class="copy-btn"
        disabled={Boolean(exportBusy) || !exportReady}
        onclick={() => exportReport("csv")}
      >
        {exportBusy === exportKind + "-csv" ? t("common.loading") : t("reports.exportCsv")}
      </button>
      <button
        type="button"
        class="copy-btn"
        disabled={Boolean(exportBusy) || !exportReady}
        onclick={() => exportReport("pdf")}
      >
        {exportBusy === exportKind + "-pdf" ? t("common.loading") : t("reports.exportPdf")}
      </button>
      {#if tab === "principal" && !filters.principal}
        <span class="form-hint">{t("reports.exportNeedsPrincipal")}</span>
      {/if}
    {:else}
      <button type="button" class="copy-btn" disabled title={t("reports.exportUnsupportedHint")}>
        {t("reports.exportCsv")}
      </button>
      <button type="button" class="copy-btn" disabled title={t("reports.exportUnsupportedHint")}>
        {t("reports.exportPdf")}
      </button>
      <span class="form-hint">{t("reports.exportUnsupported")}</span>
    {/if}
  </div>
  {#if exportError}
    <div class="error-banner" role="alert">{exportError}</div>
  {/if}
  {#if exportNotice}
    <p class="form-ok" role="status">{exportNotice}</p>
  {/if}
{/snippet}

<div class="reports-view">
  <div class="report-range" role="group" aria-label={t("reports.rangeAria")}>
    <div class="tabs" role="group" aria-label={t("reports.rangeAria")}>
      {#each REPORT_RANGES as range (range)}
        <button
          type="button"
          class="tab"
          aria-pressed={filters.range === range}
          onclick={() => selectRange(range)}
        >
          {t(rangeLabelKey(range))}
        </button>
      {/each}
    </div>
    {#if filters.range === "custom"}
      <label class="f">
        <span class="f-label">{t("reports.from")}</span>
        <input
          type="datetime-local"
          value={customFrom()}
          aria-label={t("reports.from")}
          onchange={(event) => setCustomFrom(event.currentTarget.value)}
        />
      </label>
      <label class="f">
        <span class="f-label">{t("reports.to")}</span>
        <input
          type="datetime-local"
          value={customTo()}
          aria-label={t("reports.to")}
          onchange={(event) => setCustomTo(event.currentTarget.value)}
        />
      </label>
    {/if}
    <label class="f">
      <span class="f-label">{t("reports.instance")}</span>
      <select
        value={filters.instance}
        aria-label={t("reports.instance")}
        onchange={(event) => onChange({ instance: event.currentTarget.value })}
      >
        <option value="">{t("reports.allInstances")}</option>
        {#each instanceOptions as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </label>
    <label class="f">
      <span class="f-label">{t("reports.timezone")}</span>
      <input
        type="text"
        value={chosenZone}
        aria-label={t("reports.timezone")}
        onchange={(event) => {
          const typed = event.currentTarget.value.trim();
          event.currentTarget.value = reportZone(typed, platformZone.zone);
          onChange({ timezone: typed });
        }}
      />
    </label>
  </div>

  <div class="tabs report-tabs" role="tablist" aria-label={t("reports.tabsAria")}>
    {#each TABS as item (item)}
      <button
        type="button"
        id={"report-tab-" + item}
        class="tab"
        role="tab"
        aria-selected={tab === item}
        aria-controls="report-panel"
        tabindex={tab === item ? 0 : -1}
        onclick={() => setTab(item)}
        onkeydown={onTabKeydown}
      >
        {t("reports.tab." + item)}
      </button>
    {/each}
  </div>

  <div
    class="report-panel"
    id="report-panel"
    role="tabpanel"
    aria-labelledby={"report-tab-" + tab}
    tabindex="0"
  >
    {@render exportBar()}

    {#if tab === "principal"}
      <form class="report-search" onsubmit={submitPrincipal}>
        <label class="f" for="principal-input">
          <span class="f-label">{t("reports.principalLabel")}</span>
          <input
            id="principal-input"
            type="text"
            autocomplete="off"
            bind:value={principalDraft}
            placeholder={t("reports.principalExamplePlaceholder")}
            aria-describedby="principal-glob-help"
            onkeydown={onPrincipalKeydown}
          />
        </label>
        <button type="submit" class="copy-btn primary">{t("reports.apply")}</button>
        <span class="form-hint" id="principal-glob-help">{t("reports.globHelpShort")}</span>
      </form>
      {#if filters.principal}
        <p class="report-applied">
          <span class="f-label">{t("reports.principalApplied")}:</span>
          <span class="report-applied-chip">{filters.principal}</span>
          <button
            type="button"
            class="report-link"
            onclick={clearPrincipal}
            aria-label={t("reports.principalClear")}
            title={t("reports.principalClear")}
          >
            ×
          </button>
        </p>
      {/if}
      {#if !filters.principal}
        <p class="note">{t("reports.principalEmpty")}</p>
      {:else if principalError}
        <div class="error-banner" role="alert">{principalError}</div>
      {:else if principalLoading && !principalData}
        <p class="note" role="status">{t("reports.loading")}</p>
      {:else if principalData}
        {@render summaryBlock(principalData.summary)}
        <div class="report-grid">
          {@render topList("reports.topActions", principalData.top_actions, (row) =>
            openAudit({ q: row.value, principal: filters.principal, instance: filters.instance })
          )}
          {@render topList("reports.topObjects", principalData.top_objects)}
          {@render topList("reports.topDatabases", principalData.top_databases)}
          {@render topList("reports.topHosts", principalData.top_client_hosts)}
        </div>
        {#if principalData.by_instance?.length}
          {@const cut = instanceTruncation(principalData)}
          <section class="report-block">
            <h4>{t("reports.byInstance")}</h4>
            {#if cut}
              <p class="form-hint">
                {t("reports.byInstanceTruncated", { shown: fmtNumber(cut.shown), total: fmtNumber(cut.total) })}
              </p>
            {/if}
            <div class="table-wrap">
              <table class="deck">
                <thead>
                  <tr>
                    <th>{t("reports.column.instance")}</th>
                    <th>{t("reports.column.events")}</th>
                    <th>{t("reports.column.failed")}</th>
                    <th>{t("reports.column.firstSeen")}</th>
                    <th>{t("reports.column.lastSeen")}</th>
                  </tr>
                </thead>
                <tbody>
                  {#each principalData.by_instance as row (row.instance_id)}
                    <tr>
                      <td>
                        <button
                          type="button"
                          class="report-link"
                          onclick={() => openAudit({ instance: row.instance_id, principal: filters.principal })}
                        >
                          {row.instance_id || "—"}
                        </button>
                      </td>
                      <td>{fmtNumber(row.events)}</td>
                      <td>{fmtNumber(row.failed)}</td>
                      <td title={fmtIso(row.first_seen)}>{fmtZoned(row.first_seen, zone)}</td>
                      <td title={fmtIso(row.last_seen)}>{fmtZoned(row.last_seen, zone)}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          </section>
        {/if}
        {@render decisionForm()}
      {/if}
    {:else if tab === "instance"}
      {#if instanceError}
        <div class="error-banner" role="alert">{instanceError}</div>
      {:else if instanceLoading && !instanceData}
        <p class="note" role="status">{t("reports.loading")}</p>
      {:else if instanceData}
        {@render summaryBlock(instanceData.summary)}
        <div class="report-grid">
          {@render topList("reports.topPrincipals", instanceData.top_principals, (row) =>
            openAudit({ principal: row.value, instance: filters.instance })
          )}
          {@render topList("reports.topObjects", instanceData.top_objects)}
          {@render topList("reports.topFailedPrincipals", instanceData.top_failed_principals, (row) =>
            openAudit({ principal: row.value, instance: filters.instance, outcome: "failed" })
          )}
          {@render topList("reports.topFailedActions", instanceData.top_failed_actions, (row) =>
            openAudit({ q: row.value, instance: filters.instance, outcome: "failed" })
          )}
        </div>
        {@render decisionForm()}
      {/if}
    {:else if tab === "risk"}
      <div class="report-presets" role="group" aria-label={t("reports.presetsAria")}>
        {#each RISK_PRESETS as preset (preset)}
          <button
            type="button"
            class="tab report-preset"
            aria-pressed={selectedPreset === preset}
            onclick={() => onChange({ preset })}
          >
            <span>{presetText(preset)}</span>
            <span class="n">{riskCounts[preset] === null || riskCounts[preset] === undefined ? "…" : fmtNumber(riskCounts[preset])}</span>
          </button>
        {/each}
      </div>
      <div class="report-risk-config">
        {#if selectedPreset === "ddl_by_non_dba"}
          <label class="f">
            <span class="f-label">{t("reports.dba")}</span>
            <input
              type="text"
              value={filters.dba}
              placeholder="sa, dbo"
              aria-label={t("reports.dba")}
              onchange={(event) => onChange({ dba: event.currentTarget.value.trim() })}
            />
          </label>
        {/if}
      </div>
      {#if riskError}
        <div class="error-banner" role="alert">{riskError}</div>
      {:else if riskLoading && !riskRows}
        <p class="note" role="status">{t("reports.loading")}</p>
      {:else if riskRows}
        <p class="form-hint">
          {t(riskCountKey(riskRows.total), { total: fmtNumber(riskRows.total), shown: fmtNumber(riskRows.rows?.length || 0), limit: fmtNumber(riskRows.limit || 0) })}
        </p>
        {#if riskRows.rows?.length}
          <div class="table-wrap">
            <table class="deck reports-risk-table">
              <thead>
                <tr>
                  <th>{t("reports.column.time")}</th>
                  <th>{t("reports.column.instance")}</th>
                  <th>{t("reports.column.principal")}</th>
                  <th>{t("reports.column.host")}</th>
                  <th>{t("reports.column.object")}</th>
                  <th>{t("reports.column.action")}</th>
                  <th>{t("reports.column.reason")}</th>
                </tr>
              </thead>
              <tbody>
                {#each riskRows.rows as row (row.event_id)}
                  <tr>
                    <td>
                      <button type="button" class="report-link" onclick={() => openRiskRow(row)}>
                        {fmtZoned(row.occurred_at, zone)}
                      </button>
                    </td>
                    <td>{row.instance_id || "—"}</td>
                    <td>{row.principal || "—"}</td>
                    <td>{row.client_host || "—"}</td>
                    <td>{row.object_name || "—"}</td>
                    <td>{row.action || "—"}</td>
                    <td class="report-reason">{reasonText(row, getLocale()) || "—"}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else}
          <p class="note">{t("reports.empty")}</p>
        {/if}
        {@render decisionForm()}
      {/if}
    {:else if tab === "trends"}
      {#if instanceError}
        <div class="error-banner" role="alert">{instanceError}</div>
      {:else if instanceLoading && !instanceData}
        <p class="note" role="status">{t("reports.loading")}</p>
      {:else if instanceData}
        <div class="tabs" role="group" aria-label={t("reports.granularityAria")}>
          <button type="button" class="tab" aria-pressed={trendGranularity === "day"} onclick={() => (trendGranularity = "day")}>
            {t("reports.granularity.day")}
          </button>
          <button type="button" class="tab" aria-pressed={trendGranularity === "hour"} onclick={() => (trendGranularity = "hour")}>
            {t("reports.granularity.hour")}
          </button>
        </div>
        {#if trendPoints(trendGranularity).length}
          <ActivityChart
            series={trendSeries(trendPoints(trendGranularity))}
            bucketSeconds={bucketSeconds(trendGranularity)}
            showFailed={false}
            onBucket={openBucket}
          />
        {:else}
          <p class="note">{t("reports.empty")}</p>
        {/if}
        <section class="report-block">
          <h4>{t("reports.previousPeriod")}</h4>
          <p class="form-hint">
            {boundsText(instanceData.range?.previous_from, instanceData.range?.previous_to)}
          </p>
          <div class="table-wrap">
            <table class="deck reports-compare">
              <thead>
                <tr>
                  <th>{t("reports.column.category")}</th>
                  <th>{t("reports.column.current")}</th>
                  <th>{t("reports.column.change")}</th>
                </tr>
              </thead>
              <tbody>
                {#each comparisonRows(instanceData.trends?.previous) as row (row.key)}
                  {@const info = changeInfo(row.change)}
                  <tr>
                    <td>{row.key === "total" ? t("reports.metric.total") : categoryLabel(row.key)}</td>
                    <td>{fmtNumber(row.current)}</td>
                    <td class={"report-change " + info.state}>
                      {#if info.state === "new"}
                        {t("reports.change.new")}
                      {:else}
                        {info.text}
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        </section>
        {@render decisionForm()}
      {/if}
    {:else if tab === "decisions"}
      <div class="report-decision-filters">
        <label class="f">
          <span class="f-label">{t("reports.decision.scope")}</span>
          <select
            value={decisionFilters.scope}
            aria-label={t("reports.decision.scope")}
            onchange={(event) => setDecisionFilter({ scope: event.currentTarget.value })}
          >
            <option value="">{t("reports.decision.allScopes")}</option>
            {#each DECISION_SCOPES as scope (scope)}
              <option value={scope}>{t("reports.decision.scope." + scope)}</option>
            {/each}
          </select>
        </label>
        <label class="f">
          <span class="f-label">{t("reports.decision.subject")}</span>
          <input
            type="search"
            value={decisionFilters.subject}
            placeholder={t("reports.decision.subjectPlaceholder")}
            aria-label={t("reports.decision.subject")}
            onchange={(event) => setDecisionFilter({ subject: event.currentTarget.value.trim() })}
          />
        </label>
        <label class="f">
          <span class="f-label">{t("reports.decision.status")}</span>
          <select
            value={decisionFilters.status}
            aria-label={t("reports.decision.status")}
            disabled={decisionFilters.pending}
            onchange={(event) => setDecisionFilter({ status: event.currentTarget.value })}
          >
            <option value="">{t("reports.decision.allStatuses")}</option>
            {#each DECISION_STATUSES as status (status)}
              <option value={status}>{decisionStatusText(status)}</option>
            {/each}
          </select>
        </label>
        <label class="f report-check">
          <input
            type="checkbox"
            checked={decisionFilters.pending}
            onchange={(event) => setDecisionFilter({ pending: event.currentTarget.checked })}
          />
          <span>{t("reports.decision.pendingOnly")}</span>
        </label>
      </div>
      {#if decisionsError}
        <div class="error-banner" role="alert">{decisionsError}</div>
      {:else if decisionsLoading && decisions.items.length === 0}
        <p class="note" role="status">{t("reports.loading")}</p>
      {:else if decisions.items.length === 0}
        <p class="note">{t("reports.decision.empty")}</p>
      {:else}
        <ul class="report-decisions" aria-label={t("reports.decision.listAria")}>
          {#each decisions.items as decision (decision.id)}
            <li class="report-decision-row">
              <div class="report-decision-main">
                <span class="report-scope">{t("reports.decision.scope." + decision.scope)}</span>
                <b class="report-subject">{decision.subject}</b>
                {@render statusChip(decision.status)}
                <button type="button" class="copy-btn" onclick={() => jumpToDecision(decision)}>
                  {t("reports.decision.jump")}
                </button>
              </div>
              {#if decision.comment}
                <p class="report-decision-comment">{decision.comment}</p>
              {/if}
              <div class="report-decision-meta">
                <span>{decision.author || "—"}</span>
                <span>{fmtZoned(decision.created_at, zone)}</span>
                {#if decision.range_from || decision.range_to}
                  <span>
                    {decision.range_from ? fmtZoned(decision.range_from, zone) : "…"} →
                    {decision.range_to ? fmtZoned(decision.range_to, zone) : "…"}
                  </span>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
        <div class="report-pager">
          <span class="form-hint">
            {t("reports.page", { page: pageNumber, pages: pageCount, total: fmtNumber(decisions.total) })}
          </span>
          <button
            type="button"
            class="copy-btn"
            disabled={pageNumber <= 1}
            onclick={() => setDecisionFilter({ offset: Math.max(0, decisionFilters.offset - MAX_DECISION_LIMIT) })}
          >
            {t("reports.prev")}
          </button>
          <button
            type="button"
            class="copy-btn"
            disabled={pageNumber >= pageCount}
            onclick={() => setDecisionFilter({ offset: decisionFilters.offset + MAX_DECISION_LIMIT })}
          >
            {t("reports.next")}
          </button>
        </div>
      {/if}
    {/if}
  </div>

  <ReportSchedules {instances} {refreshToken} />
</div>

<style>
  .reports-view {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  .report-range {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 14px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }
  .report-tabs {
    border-bottom: 1px solid var(--line);
    padding-bottom: 4px;
  }
  .report-tabs .tab {
    font-size: 11.5px;
  }
  .report-panel {
    min-width: 0;
    outline: none;
  }
  .report-panel:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .report-export {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 10px;
    padding: 4px 0 8px;
  }
  .report-search {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 12px;
    margin-bottom: 8px;
  }
  .report-search input[type="text"] {
    min-width: 240px;
  }
  .report-applied {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0 0 8px;
    font-size: 11px;
  }
  .report-applied-chip {
    padding: 1px 8px;
    border: 1px solid var(--accent);
    border-radius: 10px;
    color: var(--accent);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
  .report-metrics {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 6px 12px;
    margin: 0 0 10px;
  }
  .report-metric {
    border: 1px solid var(--line);
    border-radius: 4px;
    padding: 5px 8px;
    background: var(--bg-2);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .report-metric-label {
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--faint);
  }
  .report-metric b {
    font-size: 13px;
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
  .report-block {
    margin: 0 0 12px;
  }
  .report-block h4,
  .report-decision h4 {
    margin: 0 0 4px;
    font-size: 10.5px;
    font-weight: 500;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--faint);
  }
  .report-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 4px 18px;
  }
  .report-top,
  .report-categories {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .report-top li,
  .report-categories li {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    padding: 2px 0;
    border-bottom: 1px dotted var(--line);
    font-size: 11.5px;
  }
  .report-top-value {
    overflow-wrap: anywhere;
  }
  .report-top-count,
  .report-categories b {
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }
  .report-link {
    border: 0;
    background: transparent;
    color: var(--accent);
    padding: 0;
    font: inherit;
    text-align: left;
    cursor: pointer;
    text-decoration: underline dotted;
  }
  .report-link:hover {
    text-decoration: underline;
  }
  .report-decision {
    margin-top: 10px;
    padding: 8px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
    background: var(--bg-2);
  }
  .report-decision-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 10px;
    margin-bottom: 4px;
  }
  .report-decision-comment {
    margin: 2px 0 6px;
    font-size: 11.5px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .report-decision-form {
    display: flex;
    align-items: flex-end;
    flex-wrap: wrap;
    gap: 6px 12px;
  }
  .report-comment {
    flex: 1 1 320px;
    flex-direction: column;
    align-items: stretch;
  }
  .report-comment textarea {
    width: 100%;
    box-sizing: border-box;
    resize: vertical;
  }
  .decision-chip {
    display: inline-block;
    padding: 1px 8px;
    border: 1px solid var(--line-2);
    border-radius: 10px;
    font-size: 10.5px;
    white-space: nowrap;
  }
  .decision-chip.ok {
    color: var(--ok);
    border-color: var(--ok);
  }
  .decision-chip.info {
    color: var(--accent);
    border-color: var(--accent);
  }
  .decision-chip.warn {
    color: var(--fail);
    border-color: var(--fail);
  }
  .report-presets {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .report-preset {
    border: 1px solid var(--line);
  }
  .report-risk-config {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
    margin: 6px 0;
  }
  .reports-risk-table {
    min-width: 760px;
  }
  .report-reason {
    max-width: 320px;
    overflow-wrap: anywhere;
  }
  .reports-compare {
    max-width: 460px;
  }
  .report-change.up {
    color: var(--ok);
  }
  .report-change.down {
    color: var(--fail);
  }
  .report-change.new {
    color: var(--muted);
  }
  .report-decision-filters {
    display: flex;
    align-items: flex-end;
    flex-wrap: wrap;
    gap: 6px 14px;
    margin-bottom: 8px;
  }
  .report-check {
    gap: 5px;
  }
  .report-decisions {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .report-decision-row {
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }
  .report-decision-main {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 10px;
  }
  .report-scope {
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
  }
  .report-subject {
    overflow-wrap: anywhere;
  }
  .report-decision-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin-top: 3px;
    font-size: 10.5px;
    color: var(--faint);
  }
  .report-pager {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }
  @media (max-width: 700px) {
    .report-search input[type="text"] {
      min-width: 0;
      width: 100%;
    }
  }
</style>
