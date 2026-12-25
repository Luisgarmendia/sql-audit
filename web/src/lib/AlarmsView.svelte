<script>
  import { onMount, tick, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { filterSummaryParts } from "./alarmFilter.js";
  import { ALARM_STATUSES, GROUP_BY_FIELDS } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";
  import { conditionTexts } from "./ruleConditions.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");
  import AlarmPreview from "./AlarmPreview.svelte";
  import RuleForm from "./RuleForm.svelte";
  import IncidentDetail from "./IncidentDetail.svelte";
  import MaintenanceWindows from "./MaintenanceWindows.svelte";
  import RecommendedAlerts from "./RecommendedAlerts.svelte";

  const GROUP_BY_VALUES = new Set(GROUP_BY_FIELDS.map((field) => field.value));
  const CHANNEL_VALUES = ["log", "webhook", "email", "slack"];

  function groupByLabel(value) {
    return GROUP_BY_VALUES.has(value) ? t("groupBy." + value) : value;
  }

  function channelLabel(value) {
    return value ? (CHANNEL_VALUES.includes(value) ? t("channel." + value) : value) : "—";
  }

  let {
    status,
    onStatusChange,
    rule = "",
    onRuleChange,
    onOpenEvents,
    onOpenAudit,
    incidentId = "",
    onIncidentChange,
    onIncidentsChanged,
    now,
    refreshToken = 0,
    instances = [],
    onOpenSettings,
    ruleFormOpen = $bindable(false),
    summary = $bindable({ open: null, ack: null, rules: null }),
  } = $props();

  let incidents = $state(null);
  let rules = $state(null);
  let incLoading = $state(true);
  let ruleLoading = $state(true);
  let incError = $state("");
  let ruleError = $state("");
  let actionError = $state("");
  let notice = $state("");
  let editingRule = $state(null);
  let selectedId = $state(null);
  let confirmId = $state(null);
  let busyId = $state(null);

  let incSeq = 0;
  let ruleSeq = 0;
  let lastToken = untrack(() => refreshToken);
  let newRuleBtn = $state();
  let ruleSelectEl = $state();
  let previewPanelEl = $state();
  let previewRuleId = $state(null);
  let savedPreview = $state(null);
  let savedPreviewLoading = $state(false);
  let savedPreviewError = $state("");
  let savedPreviewRange = $state("24h");
  let savedPreviewSeq = 0;
  let previewReturnFocus = null;

  let previewRule = $derived((rules || []).find((r) => r.id === previewRuleId) || null);

  let activeStatuses = $derived(
    status === "all" ? ["open", "ack", "resolved"] : status === "active" ? ["open", "ack"] : [status]
  );

  async function loadIncidents() {
    const seq = ++incSeq;
    incLoading = true;
    try {
      const requested = status === "all" ? ["all"] : activeStatuses;
      const lists = await Promise.all(
        requested.map((s) => {
          const params = new URLSearchParams();
          params.set("status", s);
          if (rule) params.set("rule_id", rule);
          return apiJSON("/api/incidents?" + params.toString());
        })
      );
      if (seq !== incSeq) return;
      const rows = lists.flat().filter(Boolean);
      rows.sort((a, b) => String(b.last_event_at || b.opened_at).localeCompare(String(a.last_event_at || a.opened_at)));
      incidents = rows;
      incError = "";
      if (!rows.some((r) => r.id === selectedId)) selectedId = rows[0]?.id ?? null;
      refreshSummary();
    } catch (err) {
      if (seq !== incSeq) return;
      incError = t("alarms.loadIncidentsFailed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === incSeq) incLoading = false;
    }
  }

  async function loadRules() {
    const seq = ++ruleSeq;
    ruleLoading = true;
    try {
      const rows = await apiJSON("/api/alarm-rules");
      if (seq !== ruleSeq) return;
      rules = rows || [];
      ruleError = "";
      refreshSummary();
    } catch (err) {
      if (seq !== ruleSeq) return;
      ruleError = t("alarms.loadRulesFailed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === ruleSeq) ruleLoading = false;
    }
  }

  function refreshSummary() {
    const count = (s) => (incidents ? incidents.filter((i) => i.status === s).length : null);
    summary = { open: count("open"), ack: count("ack"), rules: rules ? rules.length : null };
  }

  function reload() {
    loadIncidents();
    loadRules();
  }

  // Reload when the status/rule filter changes or the app-level refresh fires.
  $effect(() => {
    void status;
    void rule;
    loadIncidents();
  });
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      reload();
    }
  });
  onMount(loadRules);

  async function act(path, options, failKey) {
    actionError = "";
    try {
      await apiJSON(path, options);
    } catch (err) {
      actionError = t(failKey) + ": " + (err instanceof Error ? err.message : String(err));
    }
  }

  async function incidentAction(inc, verb) {
    if (!inc || busyId) return;
    if (verb === "ack" && inc.status !== "open") return;
    if (verb === "resolve" && inc.status === "resolved") return;
    busyId = inc.id;
    await act(
      "/api/incidents/" + encodeURIComponent(inc.id) + "/" + verb,
      { method: "POST" },
      verb === "ack" ? "alarms.ackFailed" : "alarms.resolveFailed"
    );
    busyId = null;
    loadIncidents();
    onIncidentsChanged?.();
  }

  function openIncident(id) {
    selectedId = id;
    onIncidentChange?.(id);
  }

  function closeIncident() {
    const id = incidentId;
    if (!id) return;
    onIncidentChange?.("");
    tick().then(() => {
      document.querySelector('tr.inc-row[data-id="' + CSS.escape(id) + '"]')?.focus();
    });
  }

  function rowClick(event, inc) {
    if (event.target.closest?.("button")) return;
    openIncident(inc.id);
  }

  function rowKeydown(event, inc) {
    if (event.key !== "Enter" || event.target !== event.currentTarget) return;
    event.preventDefault();
    event.stopPropagation();
    if (incidentId === inc.id) closeIncident();
    else openIncident(inc.id);
  }

  function editRuleById(ruleId) {
    const target = (rules || []).find((r) => r.id === ruleId);
    if (target) openEditRule(target);
  }

  async function toggleRule(rule) {
    await act(
      "/api/alarm-rules/" + encodeURIComponent(rule.id),
      { method: "PATCH", body: { enabled: !rule.enabled } },
      "alarms.updateRuleFailed"
    );
    loadRules();
  }

  async function deleteRule(target) {
    confirmId = null;
    await act("/api/alarm-rules/" + encodeURIComponent(target.id), { method: "DELETE" }, "alarms.deleteRuleFailed");
    if (previewRuleId === target.id) {
      previewReturnFocus = null;
      closeSavedPreview();
    }
    if (rule === target.id) onRuleChange?.("");
    loadRules();
  }

  async function loadSavedPreview(rangeValue = savedPreviewRange) {
    const id = previewRuleId;
    if (!id) return;
    const seq = ++savedPreviewSeq;
    savedPreviewLoading = true;
    savedPreviewError = "";
    try {
      const params = new URLSearchParams();
      if (rangeValue) params.set("range", rangeValue);
      const data = await apiJSON(
        "/api/alarm-rules/" + encodeURIComponent(id) + "/preview?" + params.toString()
      );
      if (seq !== savedPreviewSeq || previewRuleId !== id) return;
      savedPreview = data;
    } catch (err) {
      if (seq !== savedPreviewSeq || previewRuleId !== id) return;
      savedPreview = null;
      savedPreviewError =
        t("alarmPreview.failed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === savedPreviewSeq) savedPreviewLoading = false;
    }
  }

  function openSavedPreview(target, trigger) {
    if (previewRuleId === target.id) {
      closeSavedPreview();
      return;
    }
    savedPreviewSeq++;
    previewRuleId = target.id;
    savedPreviewRange = "24h";
    savedPreview = null;
    savedPreviewError = "";
    savedPreviewLoading = false;
    previewReturnFocus = trigger || null;
    loadSavedPreview("24h");
    tick().then(() => previewPanelEl?.focus?.());
  }

  function closeSavedPreview() {
    if (!previewRuleId) return;
    savedPreviewSeq++;
    previewRuleId = null;
    savedPreview = null;
    savedPreviewError = "";
    savedPreviewLoading = false;
    const target = previewReturnFocus;
    previewReturnFocus = null;
    tick().then(() => {
      if (target && document.contains(target) && typeof target.focus === "function") {
        target.focus();
      }
    });
  }

  function setSavedPreviewRange(next) {
    if (next === savedPreviewRange) return;
    savedPreviewRange = next;
    savedPreview = null;
    savedPreviewError = "";
    loadSavedPreview(next);
  }

  function savedPreviewKeydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closeSavedPreview();
    }
  }

  async function showRuleIncidents(target) {
    if (!target) return;
    if (previewRuleId) {
      previewReturnFocus = null;
      closeSavedPreview();
    }
    onRuleChange?.(target.id);
    await tick();
    ruleSelectEl?.focus();
  }

  function fmtWindow(seconds) {
    if (!seconds) return "—";
    if (seconds % 3600 === 0) return seconds / 3600 + "h";
    if (seconds % 60 === 0) return seconds / 60 + "m";
    return seconds + "s";
  }

  function filterSummary(filter) {
    const parts = filterSummaryParts(
      filter,
      (op) => t("ruleForm.operator." + op),
      t("ruleForm.filterAnd")
    );
    return parts.length ? parts.join(" ") : t("alarms.allEvents");
  }

  async function moveSelection(delta) {
    if (!incidents || incidents.length === 0) return;
    const index = incidents.findIndex((i) => i.id === selectedId);
    const next = incidents[Math.max(0, Math.min(incidents.length - 1, index === -1 ? 0 : index + delta))];
    selectedId = next.id;
    if (incidentId) onIncidentChange?.(next.id);
    await tick();
    document.querySelector('tr.inc-row[data-id="' + CSS.escape(next.id) + '"]')?.focus();
  }

  function handleKeydown(event) {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    if (document.getElementById("paletteLayer")) return;
    if (event.key === "Escape" && previewRuleId) {
      event.preventDefault();
      closeSavedPreview();
      return;
    }
    if (event.key === "Escape" && incidentId && !ruleFormOpen) {
      event.preventDefault();
      closeIncident();
      return;
    }
    const tag = event.target?.tagName || "";
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || event.target?.isContentEditable) return;
    const selected = incidents?.find((i) => i.id === selectedId);
    if (event.key === "j" || event.key === "ArrowDown") {
      event.preventDefault();
      moveSelection(1);
    } else if (event.key === "k" || event.key === "ArrowUp") {
      event.preventDefault();
      moveSelection(-1);
    } else if (event.key === "a") {
      event.preventDefault();
      incidentAction(selected, "ack");
    } else if (event.key === "x") {
      event.preventDefault();
      incidentAction(selected, "resolve");
    } else if (event.key === "n" && !ruleFormOpen && !ro) {
      event.preventDefault();
      openNewRule();
    }
  }

  async function showRule(ruleId) {
    await tick();
    const row = document.getElementById("rule-row-" + ruleId);
    row?.scrollIntoView({ block: "center" });
    row?.focus();
  }

  function templateActivated(saved, name) {
    notice = t("rec.done", { name: saved?.name || name });
    loadRules();
  }

  function closeRuleForm() {
    ruleFormOpen = false;
    editingRule = null;
    tick().then(() => newRuleBtn?.focus());
  }

  function openNewRule() {
    notice = "";
    editingRule = null;
    ruleFormOpen = true;
  }

  function openEditRule(target) {
    notice = "";
    editingRule = target;
    ruleFormOpen = true;
  }

  function ruleSaved(saved) {
    const savedName = saved?.name || editingRule?.name || "";
    closeRuleForm();
    notice = t("alarms.ruleSaved", { name: savedName });
    loadRules();
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<section class="content alarms" aria-busy={incLoading || ruleLoading}>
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

  <div class="section-head" id="alarms-incidents">
    <h2 class="section-title">{t("alarms.incidents", { count: incidents ? fmtNumber(incidents.length) : "…" })}</h2>
    <span class="section-tools">
      <label class="f">
        <span class="f-label">{t("alarms.rule")}</span>
        <select
          bind:this={ruleSelectEl}
          value={rule}
          onchange={(e) => onRuleChange?.(e.currentTarget.value)}
        >
          <option value="">{t("alarms.allRules")}</option>
          {#each rules || [] as r (r.id)}
            <option value={r.id}>{r.name}</option>
          {/each}
          {#if rule && rules && !rules.some((r) => r.id === rule)}
            <option value={rule}>{rule}</option>
          {/if}
        </select>
      </label>
      <label class="f">
        <span class="f-label">{t("alarms.status")}</span>
        <select value={status} onchange={(e) => onStatusChange(e.currentTarget.value)}>
          {#each ALARM_STATUSES as s (s.value)}<option value={s.value}>{t("alarmStatus." + s.value)}</option>{/each}
        </select>
      </label>
      <span class="list-hint"><kbd>j</kbd>/<kbd>k</kbd> {t("alarms.move")} · <kbd>⏎</kbd> {t("alarms.details")} · <kbd>a</kbd> {t("alarms.ack")} · <kbd>x</kbd> {t("alarms.resolve")}</span>
    </span>
  </div>

  {#if incError}
    <div class="error-banner" role="alert">
      <span>{incError}</span>
      <button type="button" class="copy-btn" onclick={loadIncidents}>{t("common.retry")}</button>
    </div>
  {/if}

  <div class="inc-layout" class:with-detail={Boolean(incidentId)}>
  <div class="table-wrap">
    <table class="deck alarms-deck" aria-busy={incLoading}>
      <caption class="sr-only">{t("alarms.captionIncidents")}</caption>
      <thead>
        <tr>
          <th>{t("alarms.thRule")}</th><th>{t("alarms.thGroupKey")}</th><th class="num">{t("alarms.thEvents")}</th><th>{t("alarms.thOpened")}</th>
          <th>{t("alarms.thLastEvent")}</th><th>{t("alarms.thStatus")}</th><th class="col-actions">{t("alarms.thActions")}</th>
        </tr>
      </thead>
      <tbody>
        {#if incidents === null && incLoading}
          {#each Array.from({ length: 3 }) as _, i (i)}
            <tr class="skeleton-row" aria-hidden="true">
              {#each Array.from({ length: 7 }) as _, c (c)}<td><span class="skeleton-bar short"></span></td>{/each}
            </tr>
          {/each}
        {:else if incidents === null}
          <tr class="empty-row"><td colspan="7"><p>{t("alarms.unableIncidents")}</p></td></tr>
        {:else if incidents.length === 0}
          <tr class="empty-row">
            <td colspan="7">
              {#if rule}
                <p>{t("alarms.emptyRule")}</p>
                <p>{t("alarms.emptyRuleHint")}</p>
              {:else if status === "active"}
                <p>{t("alarms.emptyActive")}</p>
              {:else if status === "all"}
                <p>{t("alarms.emptyAll")}</p>
              {:else}
                <p>{t("alarms.emptyStatus", { status: t("alarmStatus." + status) })}</p>
              {/if}
              <p>{t("alarms.emptyIncidentsHint")}</p>
            </td>
          </tr>
        {:else}
          {#each incidents as inc (inc.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <tr
              class="inc-row"
              class:is-selected={inc.id === selectedId}
              data-id={inc.id}
              tabindex="0"
              aria-selected={inc.id === selectedId}
              aria-expanded={inc.id === incidentId}
              onclick={(event) => rowClick(event, inc)}
              onkeydown={(event) => rowKeydown(event, inc)}
              onfocus={() => (selectedId = inc.id)}
            >
              <td class="c-action">{inc.rule_name || inc.rule_id}</td>
              <td class="c-dim">{inc.group_key || "—"}</td>
              <td class="num">{fmtNumber(inc.event_count || 0)}</td>
              <td><time datetime={inc.opened_at} title={fmtExact(inc.opened_at)}>{fmtRelative(inc.opened_at, now)}</time></td>
              <td><time datetime={inc.last_event_at} title={fmtExact(inc.last_event_at)}>{fmtRelative(inc.last_event_at, now)}</time></td>
              <td><span class={"inc-status st-" + inc.status}>{t("alarmStatus." + inc.status)}</span></td>
              <td class="col-actions">
                <span class="row-actions">
                  <button type="button" class="copy-btn" disabled={ro || inc.status !== "open" || busyId === inc.id} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => incidentAction(inc, "ack")}>{t("alarms.ackButton")}</button>
                  <button type="button" class="copy-btn" disabled={ro || inc.status === "resolved" || busyId === inc.id} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => incidentAction(inc, "resolve")}>{t("alarms.resolveButton")}</button>
                </span>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  {#if incidentId}
    {#key incidentId}
      <IncidentDetail
        id={incidentId}
        {now}
        {ro}
        {refreshToken}
        onClose={closeIncident}
        onAction={(verb, inc) => incidentAction(inc, verb)}
        onEditRule={editRuleById}
        onRuleChanged={loadRules}
        {onOpenAudit}
      />
    {/key}
  {/if}
  </div>

  <div class="section-head">
    <h2 class="section-title">{t("alarms.rules", { count: rules ? fmtNumber(rules.length) : "…" })}</h2>
    <span class="section-tools">
      <button type="button" class="copy-btn primary" bind:this={newRuleBtn} disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={openNewRule} aria-expanded={ruleFormOpen}>
        {t("alarms.newRule")} <kbd>n</kbd>
      </button>
    </span>
  </div>

  {#if ruleFormOpen}
    {#key editingRule?.id || "new"}
      <RuleForm {instances} {now} {onOpenSettings} rule={editingRule} onClose={closeRuleForm} onCreated={() => { closeRuleForm(); loadRules(); }} onSaved={ruleSaved} />
    {/key}
  {/if}

  {#if previewRuleId}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <section
      class="panel preview-panel"
      aria-labelledby="saved-preview-title"
      tabindex="-1"
      bind:this={previewPanelEl}
      onkeydown={savedPreviewKeydown}
    >
      <header class="panel-head">
        <h2 id="saved-preview-title">
          {t("alarms.previewFor", { name: previewRule?.name || previewRuleId })}
        </h2>
        <button type="button" class="copy-btn" onclick={closeSavedPreview}>
          {t("common.close")} <kbd>esc</kbd>
        </button>
      </header>
      <AlarmPreview
        preview={savedPreview}
        loading={savedPreviewLoading}
        error={savedPreviewError}
        range={savedPreviewRange}
        onRange={setSavedPreviewRange}
        onRefresh={() => loadSavedPreview()}
        {now}
      />
    </section>
  {/if}

  {#if ruleError}
    <div class="error-banner" role="alert">
      <span>{ruleError}</span>
      <button type="button" class="copy-btn" onclick={loadRules}>{t("common.retry")}</button>
    </div>
  {/if}

  <div class="table-wrap">
    <table class="deck alarms-deck rules-deck" aria-busy={ruleLoading}>
      <caption class="sr-only">{t("alarms.captionRules")}</caption>
      <thead>
        <tr>
          <th>{t("alarms.thName")}</th><th>{t("alarms.thFilter")}</th><th>{t("alarms.thGroupBy")}</th><th>{t("alarms.thThreshold")}</th>
          <th>{t("alarms.thChannel")}</th><th>{t("alarms.thEnabled")}</th><th class="col-actions">{t("alarms.thActions")}</th>
        </tr>
      </thead>
      <tbody>
        {#if rules === null && ruleLoading}
          {#each Array.from({ length: 3 }) as _, i (i)}
            <tr class="skeleton-row" aria-hidden="true">
              {#each Array.from({ length: 7 }) as _, c (c)}<td><span class="skeleton-bar short"></span></td>{/each}
            </tr>
          {/each}
        {:else if rules === null}
          <tr class="empty-row"><td colspan="7"><p>{t("alarms.unableRules")}</p></td></tr>
        {:else if rules.length === 0}
          <tr class="empty-row">
            <td colspan="7">
              <p>{t("alarms.noneRules")}</p>
              <p>{t("alarms.noneRulesHintPrefix")} <kbd>n</kbd> {t("alarms.noneRulesHintSuffix")}</p>
            </td>
          </tr>
        {:else}
          {#each rules as rule (rule.id)}
            <tr id={"rule-row-" + rule.id} tabindex="-1">
              <td class="c-action">{rule.name}</td>
              <td class="c-dim">
                {filterSummary(rule.filter)}
                {#each conditionTexts(rule, t, platformZone.zone) as text (text)}<div class="c-faint">{text}</div>{/each}
              </td>
              <td class="c-dim">{rule.group_by && rule.group_by.length ? rule.group_by.map(groupByLabel).join(", ") : "—"}</td>
              <td>
                {t("alarms.thresholdIn", { threshold: rule.threshold, window: fmtWindow(rule.window_seconds) })}
                {#if rule.silence_minutes > 0}
                  <span class="c-faint"> · {t("alarms.silenceBadge", { n: rule.silence_minutes })}</span>
                {/if}
              </td>
              <td class="c-dim" title={rule.notify_target || ""}>{channelLabel(rule.notify_channel)}{rule.notify_target ? " → " + rule.notify_target : ""}</td>
              <td>
                <button
                  type="button"
                  class={"toggle " + (rule.enabled ? "on" : "off")}
                  role="switch"
                  aria-checked={rule.enabled}
                  aria-label={t("alarms.toggleAria", { name: rule.name })}
                  disabled={ro}
                  title={ro ? t("auth.needsAdmin") : undefined}
                  onclick={() => toggleRule(rule)}
                >{rule.enabled ? t("common.on") : t("common.off")}</button>
              </td>
              <td class="col-actions">
                <span class="row-actions">
                  {#if confirmId === rule.id}
                    <span role="alert">{t("alarms.deleteConfirm", { name: rule.name })}</span>
                    <button type="button" class="copy-btn danger" onclick={() => deleteRule(rule)}>{t("common.confirm")}</button>
                    <button type="button" class="copy-btn" onclick={() => (confirmId = null)}>{t("common.cancel")}</button>
                  {:else}
                    <button type="button" class="copy-btn" onclick={() => onOpenEvents?.(rule)}>{t("alarms.eventsAction")}</button>
                    <button type="button" class="copy-btn" onclick={() => showRuleIncidents(rule)}>{t("alarms.incidentsAction")}</button>
                    <button
                      type="button"
                      class="copy-btn"
                      aria-expanded={previewRuleId === rule.id}
                      onclick={(event) => openSavedPreview(rule, event.currentTarget)}
                    >{t("alarms.previewAction")}</button>
                    <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => openEditRule(rule)}>{t("common.edit")}</button>
                    <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => (confirmId = rule.id)}>{t("common.delete")}</button>
                  {/if}
                </span>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  <MaintenanceWindows {instances} {now} {refreshToken} />

  <RecommendedAlerts {rules} {instances} {ro} {now} onShowRule={showRule} onEditRule={editRuleById} onActivated={templateActivated} />
</section>
