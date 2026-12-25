<script>
  import { onMount, untrack } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { evidenceIncidentPath } from "./evidence.js";
  import { filterSummaryParts } from "./alarmFilter.js";
  import ExclusionBuilder from "./ExclusionBuilder.svelte";
  import { openEditors } from "./exclusionRule.js";
  import { fmtDateTime, fmtExact, fmtIso, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";
  import { conditionTexts } from "./ruleConditions.js";
  import EventDrawer from "./EventDrawer.svelte";
  import QueryChip from "./QueryChip.svelte";
  import { incidentCounts, isSplitPart, sinceActionCounts } from "./statementParts.js";
  import {
    NOTE_MAX_LENGTH,
    auditLinkFilters,
    incidentChoices,
    incidentInstance,
    fmtDuration,
    groupChips,
    incidentDurationSeconds,
    incidentEventsPath,
    peakCount,
    seriesChart,
  } from "./incidentDetail.js";

  let {
    id,
    now,
    ro = false,
    refreshToken = 0,
    onClose,
    onAction,
    onEditRule,
    onOpenAudit,
    onRuleChanged,
  } = $props();

  const PAGE = 25;
  const SILENCE_CHOICES = [15, 60, 240, 1440];
  const TOP_KEYS = [
    ["actions", "incident.topActions"],
    ["objects", "incident.topObjects"],
    ["databases", "incident.topDatabases"],
    ["client_hosts", "incident.topHosts"],
    ["principals", "incident.topPrincipals"],
  ];
  const FIELD_KEYS = {
    principal: "event.facts.principal",
    client_host: "event.facts.client_host",
    instance_id: "event.facts.instance_id",
    database_name: "event.facts.database_name",
    database: "event.facts.database_name",
    action: "event.facts.action",
  };
  const CHART_W = 320;
  const CHART_H = 80;

  let detail = $state(null);
  let error = $state("");
  let loading = $state(true);
  let breakdown = $state(null);
  let breakdownError = $state("");
  let events = $state(null);
  let eventsError = $state("");
  let offset = $state(0);
  let expandedEvent = $state(null);
  let eventDetail = $state(null);
  let eventDetailLoading = $state(false);
  let eventDetailError = $state("");
  let noteText = $state("");
  let noteBusy = $state(false);
  let notice = $state("");
  let actionError = $state("");
  let busy = $state(false);
  let silenceMinutes = $state(60);
  let excluding = $state(false);
  let panelEl = $state();
  let seq = 0;
  let copiedId = $state(null);
  let copyFailedId = $state(null);
  let copyTimer = null;
  let lastToken = untrack(() => refreshToken);

  let chips = $derived(groupChips(detail?.group));
  let series = $derived(breakdown?.series || null);
  let peak = $derived(peakCount(series));
  let chart = $derived(seriesChart(series, CHART_W, CHART_H));
  let choices = $derived(incidentChoices(detail, breakdown, events?.items));
  let duration = $derived(
    detail ? incidentDurationSeconds(detail.opened_at, detail.closed_at || detail.resolved_at, now) : 0
  );
  let status = $derived(detail?.status || "");
  let pages = $derived(events ? Math.max(1, Math.ceil((events.total || 0) / PAGE)) : 1);
  let activity = $derived(Array.isArray(detail?.activity) ? detail.activity : []);
  let notes = $derived(Array.isArray(detail?.notes) ? detail.notes : []);
  let counts = $derived(incidentCounts(detail, breakdown));
  let since = $derived(detail && events ? sinceActionCounts(detail, events.items, events.total) : {});
  let changes = $derived(Array.isArray(detail?.changes) ? detail.changes : []);
  let baselineNoEvents = $derived(
    changes.length > 0 && events && (events.total || 0) === 0 && (events.items?.length ?? 0) === 0
  );

  function ruleLines(rule) {
    const filter = filterSummaryParts(rule.filter, (op) => t("ruleForm.operator." + op), t("ruleForm.filterAnd"));
    return [filter.join(" ") || t("alarms.allEvents"), ...conditionTexts(rule, t, platformZone.zone)];
  }

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function fieldLabel(field) {
    return FIELD_KEYS[field] ? t(FIELD_KEYS[field]) : field;
  }

  function sectionLabel(section) {
    const key = "incident.section." + section;
    const text = t(key);
    return text === key ? section : text;
  }

  function changeValue(value, missingKey) {
    return value === null || value === undefined ? t(missingKey) : String(value);
  }

  function changeLine(change) {
    return (
      String(change.key ?? "") +
      ": " +
      changeValue(change.before, "incident.changes.added") +
      " → " +
      changeValue(change.after, "incident.changes.removed")
    );
  }

  function fallbackCopy(text) {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.className = "sr-only";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (!ok) throw new Error("copy failed");
  }

  async function copyRollback(change) {
    const text = change?.rollback;
    if (!text) return;
    let ok = true;
    try {
      if (navigator.clipboard?.writeText && window.isSecureContext) {
        await navigator.clipboard.writeText(text);
      } else {
        fallbackCopy(text);
      }
    } catch {
      try {
        fallbackCopy(text);
      } catch {
        ok = false;
      }
    }
    copiedId = ok ? change.id : null;
    copyFailedId = ok ? null : change.id;
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copiedId = null;
      copyFailedId = null;
    }, 1400);
  }

  function fmtWindow(seconds) {
    if (!seconds) return "—";
    if (seconds % 3600 === 0) return seconds / 3600 + "h";
    if (seconds % 60 === 0) return seconds / 60 + "m";
    return seconds + "s";
  }

  async function loadDetail(mySeq) {
    try {
      const data = await apiJSON("/api/incidents/" + encodeURIComponent(id));
      if (mySeq !== seq) return;
      detail = data;
      error = "";
    } catch (err) {
      if (mySeq !== seq) return;
      error = t("incident.loadFailed") + ": " + errMsg(err);
    } finally {
      if (mySeq === seq) loading = false;
    }
  }

  async function loadBreakdown(mySeq) {
    try {
      const data = await apiJSON("/api/incidents/" + encodeURIComponent(id) + "/breakdown");
      if (mySeq !== seq) return;
      breakdown = data;
      breakdownError = "";
    } catch (err) {
      if (mySeq !== seq) return;
      breakdownError = t("incident.breakdownFailed") + ": " + errMsg(err);
    }
  }

  async function loadEvents(mySeq = seq) {
    try {
      const data = await apiJSON(incidentEventsPath(id, { limit: PAGE, offset }));
      if (mySeq !== seq) return;
      events = { ...data, items: data.items || [] };
      eventsError = "";
    } catch (err) {
      if (mySeq !== seq) return;
      eventsError = t("incident.eventsFailed") + ": " + errMsg(err);
    }
  }

  function loadAll() {
    const mySeq = ++seq;
    loadDetail(mySeq);
    loadBreakdown(mySeq);
    loadEvents(mySeq);
  }

  // Reload everything when the incident changes (keyed by the parent), and the
  // detail/breakdown on the normal refresh cycle.
  onMount(() => {
    silenceMinutes = 60;
    panelEl?.focus();
    loadAll();
    return () => {
      seq++;
      if (copyTimer) clearTimeout(copyTimer);
    };
  });
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        const mySeq = ++seq;
        loadDetail(mySeq);
        loadBreakdown(mySeq);
        if (!openEditors.size) loadEvents(mySeq);
      });
    }
  });

  function goPage(next) {
    offset = Math.max(0, next) * PAGE;
    expandedEvent = null;
    loadEvents();
  }

  async function toggleEvent(item, force = false) {
    if (expandedEvent === item.id && !force) {
      expandedEvent = null;
      return;
    }
    expandedEvent = item.id;
    eventDetail = null;
    eventDetailError = "";
    eventDetailLoading = true;
    const target = item.id;
    try {
      const data = await apiJSON("/api/events/" + encodeURIComponent(target));
      if (expandedEvent !== target) return;
      eventDetail = data;
    } catch (err) {
      if (expandedEvent !== target) return;
      eventDetailError = t("errors.loadEventDetails") + ": " + errMsg(err);
    } finally {
      if (expandedEvent === target) eventDetailLoading = false;
    }
  }

  function eventKeydown(event, item) {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      toggleEvent(item);
    }
  }

  async function run(verb) {
    if (busy) return;
    busy = true;
    actionError = "";
    try {
      await onAction?.(verb, { id, status: detail.status });
      await loadDetail(seq);
    } finally {
      busy = false;
    }
  }

  async function silence() {
    if (busy || ro || !detail?.rule_id) return;
    busy = true;
    actionError = "";
    notice = "";
    try {
      await apiJSON("/api/alarm-rules/" + encodeURIComponent(detail.rule_id), {
        method: "PATCH",
        body: { silence_minutes: Number(silenceMinutes) },
      });
      notice = t("incident.silenced", { n: silenceMinutes });
      onRuleChanged?.();
      await loadDetail(seq);
    } catch (err) {
      actionError = t("incident.silenceFailed") + ": " + errMsg(err);
    } finally {
      busy = false;
    }
  }

  function exportName(ext) {
    return "incident-" + id + "-events." + ext;
  }

  async function exportCsv() {
    actionError = "";
    try {
      const { blob, filename } = await apiDownload(incidentEventsPath(id, { format: "csv" }));
      await downloadBlob(filename || exportName("csv"), blob);
    } catch (err) {
      actionError = t("incident.exportFailed") + ": " + errMsg(err);
    }
  }

  async function exportJson() {
    actionError = "";
    try {
      const blob = new Blob([JSON.stringify(events?.items || [], null, 2)], { type: "application/json" });
      await downloadBlob(exportName("json"), blob);
    } catch (err) {
      actionError = t("incident.exportFailed") + ": " + errMsg(err);
    }
  }

  async function downloadEvidence() {
    actionError = "";
    try {
      const { blob, filename } = await apiDownload(evidenceIncidentPath(id));
      await downloadBlob(filename || "evidence-incident-" + id + ".zip", blob);
    } catch (err) {
      actionError = t("incident.evidenceFailed") + ": " + errMsg(err);
    }
  }

  async function addNote(event) {
    event.preventDefault();
    const text = noteText.trim();
    if (!text || noteBusy || ro) return;
    noteBusy = true;
    actionError = "";
    try {
      const note = await apiJSON("/api/incidents/" + encodeURIComponent(id) + "/notes", {
        method: "POST",
        body: { text },
      });
      noteText = "";
      detail = { ...detail, notes: [...notes, note] };
    } catch (err) {
      actionError = t("incident.noteFailed") + ": " + errMsg(err);
    } finally {
      noteBusy = false;
    }
  }

  function activityLabel(entry) {
    const key = "incident.activity." + entry.type;
    const label = t(key);
    return label === key ? entry.type : label;
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<aside class="panel incident-panel" aria-labelledby="incident-title" tabindex="-1" bind:this={panelEl}>
  <header class="panel-head">
    <h2 id="incident-title">{t("incident.title")}{detail ? " · " + (detail.rule?.name || detail.rule_name || "") : ""}</h2>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>

  {#if error}
    <div class="error-banner" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={loadAll}>{t("common.retry")}</button>
    </div>
  {:else if loading || !detail}
    <p class="c-faint" aria-live="polite">{t("incident.loading")}</p>
  {/if}

  {#if actionError}
    <div class="error-banner" role="alert">
      <span>{actionError}</span>
      <button type="button" class="copy-btn" onclick={() => (actionError = "")}>{t("common.dismiss")}</button>
    </div>
  {/if}
  {#if notice}
    <div class="error-banner notice" role="status">
      <span>{notice}</span>
      <button type="button" class="copy-btn" onclick={() => (notice = "")}>{t("common.dismiss")}</button>
    </div>
  {/if}

  {#if detail}
    <section class="inc-sec" aria-label={t("incident.header")}>
      <p class="inc-chips">
        <span class={"inc-status st-" + status}>{t("alarmStatus." + status)}</span>
        {#each chips as chip (chip.field)}
          <span class="chip" title={fieldLabel(chip.field)}><span class="c-faint">{fieldLabel(chip.field)}</span> {chip.value}</span>
        {/each}
      </p>
      <p class="inc-counts">
        <span>{t("incident.counts", { events: fmtNumber(counts.events), statements: fmtNumber(counts.statements) })}</span>
        {#if since.ack}
          <span title={since.ack.exact ? undefined : t("incident.sincePartial")}>{t("incident.sinceAck", { n: fmtNumber(since.ack.count) })}</span>
        {/if}
      </p>
      <dl class="facts inc-facts">
        <div><dt>{t("alarms.thOpened")}</dt><dd title={fmtExact(detail.opened_at)}>{fmtDateTime(detail.opened_at, fmtIso)} · {fmtRelative(detail.opened_at, now)}</dd></div>
        <div><dt>{t("alarms.thLastEvent")}</dt><dd>{fmtDateTime(detail.last_event_at, fmtIso)}</dd></div>
        <div><dt>{t("incident.closed")}</dt><dd>{detail.closed_at ? fmtDateTime(detail.closed_at, fmtIso) : "—"}</dd></div>
        <div><dt>{t("incident.duration")}</dt><dd>{fmtDuration(duration)}</dd></div>
        <div>
          <dt>{t("incident.peak")}</dt>
          <dd>{breakdown ? t("incident.peakValue", { peak: fmtNumber(peak), threshold: fmtNumber(detail.rule?.threshold ?? 0) }) : "—"}</dd>
        </div>
        <div><dt>{t("incident.window")}</dt><dd>{fmtWindow(detail.rule?.window_seconds)}</dd></div>
        {#if detail.rule}
          <div>
            <dt>{t("condition.label")}</dt>
            <dd>{#each ruleLines(detail.rule) as line (line)}<div>{line}</div>{/each}</dd>
          </div>
        {/if}
        <div>
          <dt>{t("incident.notified")}</dt>
          <dd>{detail.notified_at ? (detail.rule?.notify_channel || "—") + " · " + fmtDateTime(detail.notified_at, fmtIso) : t("incident.notNotified")}</dd>
        </div>
      </dl>
    </section>

    {#if changes.length > 0}
      <section class="inc-sec" aria-labelledby="inc-changes-title">
        <h3 id="inc-changes-title">{t("incident.changes.title")}</h3>
        <ul class="inc-changes">
          {#each changes as change, index (change.id ?? index)}
            <li class="inc-change">
              <p class="inc-change-meta">
                <time datetime={change.detected_at} title={fmtExact(change.detected_at)}>{fmtDateTime(change.detected_at, fmtIso)}</time>
                <span>{sectionLabel(change.section)}</span>
                {#if change.database_name}
                  <span>{t("incident.changes.database")}: {change.database_name}</span>
                {/if}
              </p>
              <p class="inc-change-line"><code class="inc-change-diff">{changeLine(change)}</code></p>
              <p class="inc-change-action">
                {#if change.rollback}
                  <button type="button" class="copy-btn" onclick={() => copyRollback(change)}>{t("incident.changes.copyRollback")}</button>
                  <span class="c-faint" aria-live="polite">{copiedId === change.id ? t("incident.changes.copied") : copyFailedId === change.id ? t("incident.changes.copyFailed") : ""}</span>
                {:else}
                  <span class="c-faint">{t("incident.changes.noRollback")}</span>
                {/if}
              </p>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    <section class="inc-sec" aria-label={t("incident.actions")}>
      <div class="row-actions">
        <button type="button" class="copy-btn" disabled={ro || busy || status !== "open"} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => run("ack")}>{t("alarms.ackButton")}</button>
        <button type="button" class="copy-btn" disabled={ro || busy || status === "resolved"} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => run("resolve")}>{t("alarms.resolveButton")}</button>
        <label class="f">
          <span class="f-label">{t("incident.silenceFor")}</span>
          <select bind:value={silenceMinutes} disabled={ro}>
            {#each SILENCE_CHOICES as m (m)}<option value={m}>{t("incident.minutes", { n: m })}</option>{/each}
          </select>
        </label>
        <button type="button" class="copy-btn" disabled={ro || busy} title={ro ? t("auth.needsAdmin") : undefined} onclick={silence}>{t("incident.silence")}</button>
        <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => onEditRule?.(detail.rule_id)}>{t("incident.editRule")}</button>
      </div>
      {#if excluding}
        <ExclusionBuilder
          offered={choices}
          instanceId={incidentInstance(detail, events?.items)}
          range="30d"
          onSaved={(rule) => { notice = t("excl.saved", { rule }); excluding = false; }}
          onCancel={() => (excluding = false)}
        />
      {:else}
        <div class="row-actions">
          <button type="button" class="copy-btn" disabled={ro || (!breakdown && !breakdownError) || (!events && !eventsError)} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => { notice = ""; excluding = true; }}>{t("excl.open")}</button>
        </div>
      {/if}
      <div class="row-actions">
        <button type="button" class="copy-btn" onclick={() => onOpenAudit?.(auditLinkFilters(detail))}>{t("incident.openAudit")}</button>
        <button type="button" class="copy-btn" onclick={exportCsv}>{t("incident.exportCsv")}</button>
        <button type="button" class="copy-btn" disabled={!events?.items?.length} onclick={exportJson}>{t("incident.exportJson")}</button>
        <button type="button" class="copy-btn" onclick={downloadEvidence}>{t("incident.evidence")}</button>
      </div>
    </section>

    <section class="inc-sec" aria-labelledby="inc-breakdown-title">
      <h3 id="inc-breakdown-title">{t("incident.breakdown")}</h3>
      {#if breakdownError}
        <div class="error-banner" role="alert"><span>{breakdownError}</span></div>
      {:else if !breakdown}
        <p class="c-faint">{t("incident.loading")}</p>
      {:else}
        {#if series?.points?.length}
          <svg
            class="inc-chart"
            viewBox={"0 0 " + CHART_W + " " + CHART_H}
            preserveAspectRatio="none"
            role="img"
            aria-label={t("incident.chartAlt", { n: series.points.length, peak: fmtNumber(peak), threshold: fmtNumber(series.threshold ?? 0) })}
          >
            <polyline class="inc-line" fill="none" points={chart.points.map((p) => p.x + "," + p.y).join(" ")} />
            <line class="inc-threshold" x1="0" x2={CHART_W} y1={chart.thresholdY} y2={chart.thresholdY} />
          </svg>
          <p class="c-faint inc-legend">{t("incident.chartLegend", { peak: fmtNumber(peak), threshold: fmtNumber(series.threshold ?? 0) })}</p>
        {:else}
          <p class="c-faint">{t("incident.noSeries")}</p>
        {/if}
        <div class="inc-tops">
          {#each TOP_KEYS as [key, label] (key)}
            <div>
              <h4>{t(label)}</h4>
              {#if (breakdown.tops?.[key] || []).length}
                <ol>
                  {#each breakdown.tops[key] as item (item.value)}
                    <li><span class="c-dim">{item.value || "—"}</span> <b>{fmtNumber(item.count)}</b></li>
                  {/each}
                </ol>
              {:else}
                <p class="c-faint">—</p>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </section>

    <section class="inc-sec" aria-labelledby="inc-events-title">
      <h3 id="inc-events-title">{t("incident.events", { count: events ? fmtNumber(events.total || 0) : "…" })}</h3>
      {#if eventsError}
        <div class="error-banner" role="alert">
          <span>{eventsError}</span>
          <button type="button" class="copy-btn" onclick={() => loadEvents()}>{t("common.retry")}</button>
        </div>
      {/if}
      {#if baselineNoEvents}
        <p class="c-faint">{t("incident.noEvents")}</p>
      {:else}
      <div class="table-wrap">
        <table class="deck inc-events">
          <caption class="sr-only">{t("incident.eventsCaption")}</caption>
          <thead>
            <tr>
              <th>{t("event.facts.occurred_at")}</th><th>{t("event.facts.principal")}</th><th>{t("event.facts.client_host")}</th>
              <th>{t("event.facts.action")}</th><th>{t("event.facts.object_name")}</th><th>{t("event.facts.outcome")}</th>
            </tr>
          </thead>
          <tbody>
            {#if !events}
              <tr class="empty-row"><td colspan="6"><p>{t("incident.loading")}</p></td></tr>
            {:else if events.items.length === 0}
              <tr class="empty-row"><td colspan="6"><p>{t("incident.noEvents")}</p></td></tr>
            {:else}
              {#each events.items as item (item.id)}
                <tr
                  class="clickable"
                  class:is-selected={expandedEvent === item.id}
                  tabindex="0"
                  aria-expanded={expandedEvent === item.id}
                  onclick={() => toggleEvent(item)}
                  onkeydown={(e) => eventKeydown(e, item)}
                >
                  <td>
                    {#if isSplitPart(item)}
                      <span class="split-part" role="img" title={t("events.splitPart")} aria-label={t("events.splitPart")}>⋯</span>
                    {/if}
                    <time datetime={item.occurred_at} title={fmtExact(item.occurred_at)}>{fmtRelative(item.occurred_at, now)}</time>
                  </td>
                  <td class="c-dim">{item.principal || "—"}</td>
                  <td class="c-dim">{item.client_host || "—"}</td>
                  <td class="c-action">{item.action || "—"}</td>
                  <td class="c-dim">{item.object_name || "—"}</td>
                  <td class={item.success ? "ok" : "fail"}>
                    {item.success ? t("outcome.success") : t("outcome.failed")}
                    <QueryChip {item} />
                  </td>
                </tr>
                {#if expandedEvent === item.id}
                  <EventDrawer
                    event={eventDetail || item}
                    loading={eventDetailLoading}
                    error={eventDetailError}
                    {now}
                    onRetry={() => toggleEvent(item, true)}
                  />
                {/if}
              {/each}
            {/if}
          </tbody>
        </table>
      </div>
      {#if events && pages > 1}
        <p class="row-actions">
          <button type="button" class="copy-btn" disabled={offset === 0} onclick={() => goPage(offset / PAGE - 1)}>{t("incident.prev")}</button>
          <span class="c-faint">{t("incident.page", { page: offset / PAGE + 1, pages })}</span>
          <button type="button" class="copy-btn" disabled={offset / PAGE + 1 >= pages} onclick={() => goPage(offset / PAGE + 1)}>{t("incident.next")}</button>
        </p>
      {/if}
      {/if}
    </section>

    <section class="inc-sec" aria-labelledby="inc-activity-title">
      <h3 id="inc-activity-title">{t("incident.activityTitle")}</h3>
      {#if activity.length}
        <ol class="inc-timeline">
          {#each activity as entry, i (i)}
            <li>
              <b>{activityLabel(entry)}</b>
              {#if entry.by} · {entry.by}{/if}
              · <time datetime={entry.at} title={fmtExact(entry.at)}>{fmtRelative(entry.at, now)}</time>
            </li>
          {/each}
        </ol>
      {:else}
        <p class="c-faint">—</p>
      {/if}
      <h3 id="inc-notes-title">{t("incident.notes")}</h3>
      {#if notes.length}
        <ul class="inc-notes">
          {#each notes as note (note.id)}
            <li>
              <span class="c-faint">{note.author} · <time datetime={note.created_at} title={fmtExact(note.created_at)}>{fmtRelative(note.created_at, now)}</time></span>
              <p>{note.text}</p>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="c-faint">{t("incident.noNotes")}</p>
      {/if}
      {#if !ro}
        <form class="inc-note-form" onsubmit={addNote}>
          <label class="fld">
            <span>{t("incident.addNote")}</span>
            <textarea rows="3" maxlength={NOTE_MAX_LENGTH} bind:value={noteText} placeholder={t("incident.notePlaceholder")}></textarea>
          </label>
          <div class="row-actions">
            <span class="c-faint" aria-live="polite">{noteText.length}/{NOTE_MAX_LENGTH}</span>
            <button type="submit" class="copy-btn primary" disabled={noteBusy || !noteText.trim()}>{t("incident.addNoteButton")}</button>
          </div>
        </form>
      {/if}
    </section>
  {/if}
</aside>
