<script>
  import { onDestroy, onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import {
    FILTER_KEYS,
    FILTER_OPERATORS,
    MAX_CONDITIONS,
    MAX_IN_VALUES,
    addCondition,
    composeAlarmFilter,
    defaultFilterRows,
    isListOperator,
    isNegatedOperator,
    makeFilterRow,
    removeCondition,
    usedFilterKeys,
    validateFilterRows,
  } from "./alarmFilter.js";
  import { formStateFromRule, ruleBodyFromForm, ruleUpdateBodyFromForm } from "./alarmRuleForm.js";
  import { CATEGORIES, GROUP_BY_FIELDS, categoryLabel } from "./constants.js";
  import { t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";
  import { conditionFormFromRule, conditionPreviewFromForm, DAYS, validateConditionForm } from "./ruleConditions.js";
  import AlarmPreview from "./AlarmPreview.svelte";
  import ChannelForm from "./ChannelForm.svelte";
  import ChannelPicker from "./ChannelPicker.svelte";

  let { instances = [], now = Date.now(), onClose, onCreated, onSaved, onOpenSettings, rule = null } = $props();

  let rowSeq = 0;
  function nextRowId() {
    rowSeq += 1;
    return "filter-row-" + rowSeq;
  }

  const initial = untrack(() => {
    if (rule) return formStateFromRule(rule, nextRowId);
    return {
      name: "",
      rows: defaultFilterRows(nextRowId),
      preserved: {},
      groupBy: [],
      threshold: "5",
      windowMin: "10",
      silence: 0,
      channel: "log",
      target: "",
      channelIds: [],
      enabled: true,
      conditions: conditionFormFromRule(null),
    };
  });

  let name = $state(initial.name);
  let rows = $state(initial.rows);
  let preservedFilter = $state(initial.preserved);
  let rowErrors = $state({});
  let groupBy = $state(initial.groupBy);
  let threshold = $state(initial.threshold);
  let windowMin = $state(initial.windowMin);
  let silence = $state(initial.silence);
  let channelIds = $state(initial.channelIds);
  let conditions = $state(initial.conditions);
  let channelList = $state([]);
  let channelsError = $state("");
  let channelFormOpen = $state(false);
  let enabled = $state(initial.enabled);
  let submitting = $state(false);
  let errors = $state({});
  let formError = $state("");
  let smtpError = $state(false);
  let firstEl = $state();
  let returnFocus = null;

  let previewRange = $state("24h");
  let preview = $state(null);
  let previewLoading = $state(false);
  let previewError = $state("");
  let previewSeq = 0;
  let previewTimer = null;

  // Legacy single-target rules (not yet converted to channels) are shown for reference only.
  let legacyText = $derived(
    rule && initial.channelIds.length === 0 && initial.channel !== "log"
      ? t("picker.legacy", { channel: initial.channel, target: initial.target ? " · " + initial.target : "" })
      : ""
  );

  async function loadChannels() {
    channelsError = "";
    try {
      channelList = (await apiJSON("/api/notification-channels")) || [];
    } catch (err) {
      channelsError = t("picker.loadFailed") + ": " + (err instanceof Error ? err.message : String(err));
    }
  }

  function channelCreated(created) {
    channelFormOpen = false;
    if (created?.id) {
      channelList = [...channelList.filter((item) => item.id !== created.id), created];
      channelIds = [...new Set([...channelIds, created.id])];
    }
  }

  function applyTemplate() {
    name = t("ruleForm.templateName");
    rows = [
      makeFilterRow("category", "login", nextRowId()),
      makeFilterRow("action", "LOGIN_FAILED", nextRowId()),
      makeFilterRow("success", "any", nextRowId()),
      makeFilterRow("instance", "", nextRowId()),
    ];
    preservedFilter = {};
    rowErrors = {};
    groupBy = ["principal", "instance_id"];
    threshold = "5";
    windowMin = "10";
    silence = 0;
    conditions = conditionFormFromRule(null);
    errors = {};
    formError = "";
  }

  // Includes fields whose stored condition has no row, so none replaces it.
  let usedKeys = $derived(usedFilterKeys(rows, preservedFilter));
  let freeKey = $derived(FILTER_KEYS.find((candidate) => !usedKeys.has(candidate)));
  let preservedKeys = $derived(Object.keys(preservedFilter));

  function filterKeyLabel(key) {
    return t("ruleForm.filterKey." + key);
  }

  function updateRow(id, patch) {
    rows = rows.map((row) => {
      if (row.id !== id) return row;
      const next = { ...row, ...patch };
      if ("value" in patch || "op" in patch) next.empty = false;
      return next;
    });
    if (rowErrors[id]) {
      const next = { ...rowErrors };
      delete next[id];
      rowErrors = next;
    }
  }

  function changeKey(id, key) {
    const current = rows.find((row) => row.id === id);
    if (!current || current.key === key) return;
    updateRow(id, { key, op: "eq", value: key === "success" ? "any" : "", array: false });
  }

  function changeOperator(id, op) {
    updateRow(id, { op });
  }

  function conditionCount(key) {
    return rows.filter((row) => row.key === key).length;
  }

  function addConditionRow(id) {
    rows = addCondition(rows, id, nextRowId);
  }

  function addRow() {
    const key = freeKey;
    if (!key) return;
    rows = [...rows, makeFilterRow(key, key === "success" ? "any" : "", nextRowId())];
  }

  function removeRow(id) {
    rows = removeCondition(rows, id);
    if (rowErrors[id]) {
      const next = { ...rowErrors };
      delete next[id];
      rowErrors = next;
    }
  }

  function validateRows() {
    const codes = validateFilterRows(rows);
    const next = {};
    for (const [id, code] of Object.entries(codes)) {
      next[id] = t(code, {
        max: code === "ruleForm.filterTooManyConditions" ? MAX_CONDITIONS : MAX_IN_VALUES,
      });
    }
    return next;
  }

  function validate() {
    const next = {};
    if (!name.trim()) next.name = t("ruleForm.requiredName");
    const thresholdValue = Number(threshold);
    if (!Number.isInteger(thresholdValue) || thresholdValue < 1) {
      next.threshold = t("ruleForm.thresholdInvalid");
    }
    const w = Number(windowMin);
    if (!Number.isFinite(w) || w <= 0) next.window = t("ruleForm.windowInvalid");
    const s = silence === "" || silence === null || silence === undefined ? NaN : Number(silence);
    if (!Number.isInteger(s) || s < 0) next.silence = t("ruleForm.silenceInvalid");
    for (const [field, key] of Object.entries(validateConditionForm(conditions))) {
      next[field] = t(key);
    }
    return next;
  }

  function placeServerError(message) {
    const lower = message.toLowerCase();
    if (lower.includes("smtp")) {
      formError = message;
      smtpError = true;
      return;
    }
    if (lower.includes("filter")) {
      const matching = rows.filter((candidate) => lower.includes(candidate.key.toLowerCase()));
      if (matching.length > 0) {
        const next = { ...rowErrors };
        for (const row of matching) next[row.id] = message;
        rowErrors = next;
        return;
      }
    }
    const map = {
      after_failures: "after_failures",
      outside_schedule: "outside_schedule",
      first_seen: "first_seen",
      rows_over: "rows_over",
      classified: "classified",
      name: "name",
      threshold: "threshold",
      window: "window",
      silence: "silence",
      notify: "channels",
      channel: "channels",
    };
    for (const [word, field] of Object.entries(map)) {
      if (lower.includes(word)) {
        errors = { [field]: message };
        return;
      }
    }
    formError = message;
  }

  function buildFilter() {
    return composeAlarmFilter(rows, preservedFilter);
  }

  let rowsValid = $derived.by(() => Object.keys(validateFilterRows(rows)).length === 0);

  let previewDefinition = $derived.by(() => {
    const thresholdValue = Number(threshold);
    if (!Number.isInteger(thresholdValue) || thresholdValue < 1) return null;
    const w = Number(windowMin);
    if (!Number.isFinite(w) || w <= 0) return null;
    if (groupBy.length === 0) return null;
    if (!rowsValid) return null;
    if (Object.keys(validateConditionForm(conditions)).length > 0) return null;
    return {
      filter: buildFilter(),
      group_by: [...groupBy],
      threshold: thresholdValue,
      window_seconds: Math.round(w * 60),
      ...conditionPreviewFromForm(conditions),
    };
  });

  function schedulePreview(definition = previewDefinition, range = previewRange) {
    if (previewTimer) {
      clearTimeout(previewTimer);
      previewTimer = null;
    }
    previewSeq++;
    previewError = "";
    if (!definition) {
      preview = null;
      previewLoading = false;
      return;
    }
    previewLoading = true;
    previewTimer = setTimeout(() => {
      previewTimer = null;
      runPreview(definition, range);
    }, 350);
  }

  async function runPreview(definition = previewDefinition, range = previewRange) {
    if (!definition) return;
    if (previewTimer) {
      clearTimeout(previewTimer);
      previewTimer = null;
    }
    const seq = ++previewSeq;
    previewLoading = true;
    previewError = "";
    try {
      const res = await apiJSON("/api/alarm-rules/preview", {
        method: "POST",
        body: { ...definition, range },
      });
      if (seq !== previewSeq) return;
      preview = res;
    } catch (err) {
      if (seq !== previewSeq) return;
      preview = null;
      previewError =
        t("alarmPreview.failed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === previewSeq) previewLoading = false;
    }
  }

  function refreshPreview() {
    if (!previewDefinition) return;
    runPreview(previewDefinition, previewRange);
  }

  function setPreviewRange(next) {
    if (next === previewRange) return;
    previewRange = next;
    preview = null;
    previewError = "";
  }

  $effect(() => {
    const definition = previewDefinition;
    const range = previewRange;
    untrack(() => schedulePreview(definition, range));
  });

  async function submit(event) {
    event.preventDefault();
    formError = "";
    smtpError = false;
    errors = validate();
    rowErrors = validateRows();
    if (Object.keys(errors).length > 0 || Object.keys(rowErrors).length > 0) return;
    const fields = {
      name,
      rows,
      preserved: preservedFilter,
      groupBy,
      threshold,
      windowMin,
      silence,
      channelIds,
      conditions,
    };
    const body = rule
      ? ruleUpdateBodyFromForm({ ...fields, enabled })
      : ruleBodyFromForm(fields);
    submitting = true;
    try {
      if (rule) {
        const saved = await apiJSON("/api/alarm-rules/" + encodeURIComponent(rule.id), {
          method: "PUT",
          body,
        });
        onSaved?.(saved);
      } else {
        await apiJSON("/api/alarm-rules", { method: "POST", body });
        onCreated?.();
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      placeServerError(message);
      if (rule) formError = t("ruleForm.saveFailed") + ": " + message;
    } finally {
      submitting = false;
    }
  }

  function toggleGroup(value, checked) {
    groupBy = checked ? [...groupBy, value] : groupBy.filter((g) => g !== value);
  }

  function toggleConditionDay(day, checked) {
    conditions.outsideSchedule.days = checked
      ? [...conditions.outsideSchedule.days, day]
      : conditions.outsideSchedule.days.filter((item) => item !== day);
  }

  function keydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  }

  onMount(() => {
    loadChannels();
    returnFocus = document.activeElement;
    firstEl?.focus();
  });

  onDestroy(() => {
    if (previewTimer) clearTimeout(previewTimer);
    previewSeq++;
    const el = returnFocus;
    if (el && document.contains(el) && typeof el.focus === "function") el.focus();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel" aria-labelledby="rule-panel-title" onkeydown={keydown}>
  <header class="panel-head">
    <h2 id="rule-panel-title">{rule ? t("ruleForm.editTitle") : t("ruleForm.title")}</h2>
    <span class="panel-actions">
      {#if !rule}
        <button type="button" class="copy-btn" onclick={applyTemplate}>
          {t("ruleForm.templateButton", { name: t("ruleForm.templateName") })}
        </button>
      {/if}
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
    </span>
  </header>
  {#if channelFormOpen}
    <ChannelForm onClose={() => (channelFormOpen = false)} onSaved={channelCreated} />
  {/if}
  <form class="form-grid" onsubmit={submit} novalidate>
    <label class="fld">
      <span>{t("ruleForm.name")}</span>
      <input bind:this={firstEl} bind:value={name} aria-invalid={errors.name ? "true" : undefined} required />
      {#if errors.name}<em class="fld-err">{errors.name}</em>{/if}
    </label>
    <fieldset class="fld-group filter-editor wide">
      <legend>{t("ruleForm.filtersLegend")}</legend>
      {#if rows.length === 0}
        <p class="c-faint filter-empty">{t("ruleForm.noFilters")}</p>
      {/if}
      {#each rows as row, index (row.id)}
        <div class="filter-row" role="group" aria-label={t("ruleForm.filterRowAria", { n: index + 1 })}>
          <label class="fld filter-key">
            <span>{t("ruleForm.filterKey")}</span>
            <select value={row.key} onchange={(event) => changeKey(row.id, event.currentTarget.value)}>
              {#each FILTER_KEYS as key (key)}
                <option value={key} disabled={key !== row.key && usedKeys.has(key)}>{filterKeyLabel(key)}</option>
              {/each}
            </select>
          </label>
          {#if row.key === "success"}
            <label class="fld filter-op">
              <span>{t("ruleForm.filterValue")}</span>
              <select
                value={row.value}
                aria-label={t("ruleForm.filterValueAria", { key: filterKeyLabel(row.key) })}
                onchange={(event) => updateRow(row.id, { value: event.currentTarget.value })}
              >
                <option value="any">{t("outcome.any")}</option>
                <option value="success">{t("outcome.success")}</option>
                <option value="failed">{t("outcome.failed")}</option>
              </select>
            </label>
          {:else}
            <label class="fld filter-op">
              <span>{t("ruleForm.filterOperator")}</span>
              <select value={row.op} onchange={(event) => changeOperator(row.id, event.currentTarget.value)}>
                {#each FILTER_OPERATORS as op (op)}
                  <option value={op}>{t("ruleForm.operator." + op)}</option>
                {/each}
              </select>
            </label>
            <label class="fld filter-value">
              <span>{isListOperator(row.op) ? t("ruleForm.filterValues") : t("ruleForm.filterValue")}</span>
              {#if isListOperator(row.op)}
                <input
                  value={row.value}
                  placeholder={t("ruleForm.inPlaceholder")}
                  aria-label={t("ruleForm.filterValuesAria", { key: filterKeyLabel(row.key) })}
                  aria-invalid={rowErrors[row.id] ? "true" : undefined}
                  aria-describedby={"filter-in-help-" + row.id}
                  oninput={(event) => updateRow(row.id, { value: event.currentTarget.value })}
                />
                <small id={"filter-in-help-" + row.id}>{t("ruleForm.inHelp", { max: MAX_IN_VALUES })}</small>
              {:else if row.key === "category" && (row.op === "eq" || row.op === "ne")}
                <select
                  value={row.value}
                  aria-label={t("ruleForm.filterValueAria", { key: filterKeyLabel(row.key) })}
                  aria-invalid={rowErrors[row.id] ? "true" : undefined}
                  onchange={(event) => updateRow(row.id, { value: event.currentTarget.value })}
                >
                  <option value="">{t("outcome.any")}</option>
                  {#each CATEGORIES as cat (cat.value)}
                    <option value={cat.value}>{categoryLabel(cat.value)}</option>
                  {/each}
                </select>
              {:else if row.key === "instance" && (row.op === "eq" || row.op === "ne")}
                <select
                  value={row.value}
                  aria-label={t("ruleForm.filterValueAria", { key: filterKeyLabel(row.key) })}
                  aria-invalid={rowErrors[row.id] ? "true" : undefined}
                  onchange={(event) => updateRow(row.id, { value: event.currentTarget.value })}
                >
                  <option value="">{t("outcome.any")}</option>
                  {#each instances as inst (inst.id)}
                    <option value={inst.id}>{inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id}</option>
                  {/each}
                </select>
              {:else}
                <input
                  value={row.value}
                  placeholder={t("ruleForm.filterValuePlaceholder")}
                  aria-label={t("ruleForm.filterValueAria", { key: filterKeyLabel(row.key) })}
                  aria-invalid={rowErrors[row.id] ? "true" : undefined}
                  oninput={(event) => updateRow(row.id, { value: event.currentTarget.value })}
                />
              {/if}
              {#if rowErrors[row.id]}<em class="fld-err" role="alert">{rowErrors[row.id]}</em>{/if}
              {#if isNegatedOperator(row.op)}
                <small class="filter-negation-help">{t("ruleForm.negationHelp")}</small>
              {/if}
            </label>
          {/if}
          <span class="filter-row-actions">
            {#if row.key !== "success"}
              <button
                type="button"
                class="copy-btn"
                title={t("ruleForm.addConditionHelp", { max: MAX_CONDITIONS })}
                disabled={conditionCount(row.key) >= MAX_CONDITIONS}
                onclick={() => addConditionRow(row.id)}
              >{t("ruleForm.addCondition")}</button>
            {/if}
            <button
              type="button"
              class="copy-btn filter-remove"
              aria-label={t("ruleForm.removeCondition", { key: filterKeyLabel(row.key), n: index + 1 })}
              title={t("ruleForm.removeCondition", { key: filterKeyLabel(row.key), n: index + 1 })}
              disabled={rows.length <= 1}
              onclick={() => removeRow(row.id)}
            >×</button>
          </span>
        </div>
      {/each}
      <div class="filter-actions">
        <button type="button" class="copy-btn" onclick={addRow} disabled={!freeKey}>
          {t("ruleForm.addFilter")}
        </button>
        <small>{t("ruleForm.filtersHelp")}</small>
      </div>
      {#if preservedKeys.length}
        <p class="c-faint">{t("ruleForm.preserved", { fields: preservedKeys.join(", ") })}</p>
      {/if}
    </fieldset>
    <fieldset class="fld-group wide conditions-editor">
      <legend>{t("ruleForm.conditionsLegend")}</legend>
      <div class="conditions-row">
        <label class="fld">
          <span>{t("rec.form.failCount")}</span>
          <input
            bind:value={conditions.afterFailures.count}
            inputmode="numeric"
            aria-invalid={errors.after_failures ? "true" : undefined}
          />
        </label>
        <label class="fld">
          <span>{t("rec.form.failWindow")}</span>
          <input bind:value={conditions.afterFailures.minutes} inputmode="decimal" />
        </label>
        {#if errors.after_failures}<em class="fld-err conditions-err" role="alert">{errors.after_failures}</em>{/if}
      </div>
      <div class="conditions-row">
        <span class="f-label">{t("rec.form.schedule")}</span>
        {#each DAYS as day (day)}
          <label class="check">
            <input
              type="checkbox"
              checked={conditions.outsideSchedule.days.includes(day)}
              onchange={(event) => toggleConditionDay(day, event.currentTarget.checked)}
            />
            <span>{t("days." + day)}</span>
          </label>
        {/each}
        <label class="fld">
          <span>{t("rec.form.from")}</span>
          <input bind:value={conditions.outsideSchedule.from} placeholder="08:00" />
        </label>
        <label class="fld">
          <span>{t("rec.form.to")}</span>
          <input bind:value={conditions.outsideSchedule.to} placeholder="18:00" />
        </label>
        {#if platformZone.zone}<small class="c-faint">{t("rec.form.scheduleZone", { zone: platformZone.zone })}</small>{/if}
        {#if errors.outside_schedule}<em class="fld-err conditions-err" role="alert">{errors.outside_schedule}</em>{/if}
      </div>
      <div class="conditions-row">
        <label class="fld">
          <span>{t("rec.form.learningDays")}</span>
          <input
            bind:value={conditions.firstSeen.learningDays}
            inputmode="numeric"
            aria-invalid={errors.first_seen ? "true" : undefined}
          />
        </label>
        {#if errors.first_seen}<em class="fld-err conditions-err" role="alert">{errors.first_seen}</em>{/if}
        <label class="fld">
          <span>{t("rec.form.rowsOver")}</span>
          <input
            bind:value={conditions.rowsOver.value}
            inputmode="numeric"
            aria-invalid={errors.rows_over ? "true" : undefined}
          />
        </label>
        {#if errors.rows_over}<em class="fld-err conditions-err" role="alert">{errors.rows_over}</em>{/if}
      </div>
      <label class="check wide">
        <input type="checkbox" bind:checked={conditions.classified.checked} />
        <span>{t("rec.form.classified")}</span>
      </label>
    </fieldset>
    <label class="fld">
      <span>{t("ruleForm.threshold")}</span>
      <input bind:value={threshold} inputmode="numeric" aria-invalid={errors.threshold ? "true" : undefined} />
      {#if errors.threshold}<em class="fld-err">{errors.threshold}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("ruleForm.window")}</span>
      <input bind:value={windowMin} inputmode="decimal" aria-invalid={errors.window ? "true" : undefined} />
      {#if errors.window}<em class="fld-err">{errors.window}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("ruleForm.silence")}</span>
      <input
        type="number"
        min="0"
        step="1"
        inputmode="numeric"
        bind:value={silence}
        aria-invalid={errors.silence ? "true" : undefined}
        aria-describedby="rule-silence-help"
      />
      <small id="rule-silence-help">{t("ruleForm.silenceHelp")}</small>
      {#if errors.silence}<em class="fld-err">{errors.silence}</em>{/if}
    </label>
    <ChannelPicker
      channels={channelList}
      selected={channelIds}
      idPrefix="rule-channels"
      legend={t("ruleForm.channel")}
      error={errors.channels || channelsError}
      legacy={legacyText}
      onChange={(ids) => (channelIds = ids)}
      onCreate={() => (channelFormOpen = true)}
    />
    {#if rule}
      <label class="check wide">
        <input type="checkbox" bind:checked={enabled} />
        <span>{t("ruleForm.enabled")}</span>
      </label>
    {/if}
    <fieldset class="fld-group wide">
      <legend>{t("ruleForm.groupByLegend")}</legend>
      {#each GROUP_BY_FIELDS as field (field.value)}
        <label class="check">
          <input
            type="checkbox"
            checked={groupBy.includes(field.value)}
            onchange={(e) => toggleGroup(field.value, e.currentTarget.checked)}
          />
          <span>{t("groupBy." + field.value)}</span>
        </label>
      {/each}
    </fieldset>
    <section class="panel preview-panel wide" aria-labelledby="rule-preview-title">
      <header class="panel-head">
        <h2 id="rule-preview-title">{t("alarmPreview.title")}</h2>
      </header>
      <AlarmPreview
        {preview}
        loading={previewLoading}
        error={previewError}
        range={previewRange}
        onRange={setPreviewRange}
        onRefresh={refreshPreview}
        refreshDisabled={!previewDefinition}
        disabledMessage={previewDefinition ? "" : t("alarmPreview.invalid")}
        {now}
      />
    </section>
    {#if formError}
      <p class="form-error wide" role="alert">
        {formError}
        {#if smtpError && onOpenSettings}
          <button type="button" class="copy-btn" onclick={onOpenSettings}>{t("ruleForm.smtpGoSettings")}</button>
        {/if}
      </p>
    {/if}
    <div class="form-actions wide">
      <button type="submit" class="copy-btn primary" disabled={submitting}>
        {submitting
          ? t(rule ? "ruleForm.saving" : "ruleForm.creating")
          : t(rule ? "ruleForm.save" : "ruleForm.create")}
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.cancel")}</button>
    </div>
  </form>
</section>
