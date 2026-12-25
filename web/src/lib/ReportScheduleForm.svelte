<script>
  import { untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import ChannelPicker from "./ChannelPicker.svelte";
  import { t } from "./i18n.svelte.js";
  import {
    RISK_PRESETS,
    presetLabelKey,
  } from "./reports.js";
  import {
    SCHEDULE_CADENCES,
    SCHEDULE_FORMATS,
    SCHEDULE_KINDS,
    SCHEDULE_RANGES,
    SCHEDULE_WEEKDAYS,
    scheduleFormFrom,
    scheduleListPath,
    schedulePath,
    schedulePayload,
    validateScheduleForm,
  } from "./reportSchedules.js";

  let {
    schedule = null,
    channels = [],
    instances = [],
    channelsError = "",
    onClose,
    onSaved,
  } = $props();

  const initial = untrack(() => scheduleFormFrom(schedule));

  let name = $state(initial.name);
  let kind = $state(initial.kind);
  let instance_id = $state(initial.instance_id);
  let principal = $state(initial.principal);
  let preset = $state(initial.preset);
  let range = $state(initial.range);
  let cadence = $state(initial.cadence);
  let weekday = $state(initial.weekday);
  let time_of_day = $state(initial.time_of_day);
  let format = $state(initial.format);
  let channel_ids = $state(initial.channel_ids);
  let enabled = $state(initial.enabled);
  let errors = $state({});
  let saveError = $state("");
  let saving = $state(false);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function calmKey(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose?.();
    }
  }

  function presetText(value) {
    const key = presetLabelKey(value);
    return key ? t(key) : value;
  }

  async function submit(event) {
    event?.preventDefault?.();
    saveError = "";
    const form = {
      name,
      kind,
      instance_id,
      principal,
      preset,
      range,
      cadence,
      weekday,
      time_of_day,
      format,
      channel_ids,
      enabled,
    };
    const check = validateScheduleForm(form);
    errors = check.errors;
    if (!check.ok) return;
    saving = true;
    try {
      const body = schedulePayload(form);
      const saved = schedule
        ? await apiJSON(schedulePath(schedule.id), { method: "PUT", body })
        : await apiJSON(scheduleListPath(), { method: "POST", body });
      onSaved?.(saved);
    } catch (err) {
      saveError = t("schedules.saveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel schedule-form-panel" aria-labelledby="schedule-form-title" onkeydown={calmKey}>
  <header class="panel-head">
    <h3 id="schedule-form-title" class="section-title">
      {schedule ? t("schedules.formEditTitle", { name: schedule.name }) : t("schedules.formNewTitle")}
    </h3>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>
  <form class="form-grid" onsubmit={submit} novalidate>
    <label class="fld">
      <span>{t("schedules.fName")}</span>
      <input
        bind:value={name}
        maxlength="200"
        autocomplete="off"
        aria-invalid={errors.name ? "true" : undefined}
        aria-describedby={errors.name ? "schedule-name-err" : undefined}
      />
      {#if errors.name}<em class="fld-err" id="schedule-name-err" role="alert">{t(errors.name)}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("schedules.fKind")}</span>
      <select bind:value={kind}>
        {#each SCHEDULE_KINDS as item (item)}
          <option value={item}>{t("schedules.kind." + item)}</option>
        {/each}
      </select>
      {#if errors.kind}<em class="fld-err" role="alert">{t(errors.kind)}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("schedules.fInstance")}</span>
      <select bind:value={instance_id}>
        <option value="">{t("reports.allInstances")}</option>
        {#each instances || [] as inst (inst.id)}
          <option value={inst.id}>{inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id}</option>
        {/each}
        {#if instance_id && !(instances || []).some((inst) => inst.id === instance_id)}
          <option value={instance_id}>{instance_id}</option>
        {/if}
      </select>
    </label>
    {#if kind === "principal"}
      <label class="fld">
        <span>{t("schedules.fPrincipal")}</span>
        <input
          bind:value={principal}
          autocomplete="off"
          spellcheck="false"
          placeholder="*"
          aria-describedby="schedule-principal-help"
        />
        <small id="schedule-principal-help">{t("schedules.fPrincipalHelp")}</small>
      </label>
    {/if}
    {#if kind === "risk"}
      <label class="fld">
        <span>{t("schedules.fPreset")}</span>
        <select bind:value={preset}>
          <option value="">{t("schedules.fPresetDefault")}</option>
          {#each RISK_PRESETS as item (item)}
            <option value={item}>{presetText(item)}</option>
          {/each}
        </select>
      </label>
    {/if}
    <label class="fld">
      <span>{t("schedules.fRange")}</span>
      <select bind:value={range}>
        {#each SCHEDULE_RANGES as item (item)}
          <option value={item}>{t("range." + item)}</option>
        {/each}
      </select>
      {#if errors.range}<em class="fld-err" role="alert">{t(errors.range)}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("schedules.fCadence")}</span>
      <select bind:value={cadence}>
        {#each SCHEDULE_CADENCES as item (item)}
          <option value={item}>{t("schedules.cadence." + item)}</option>
        {/each}
      </select>
      {#if errors.cadence}<em class="fld-err" role="alert">{t(errors.cadence)}</em>{/if}
    </label>
    {#if cadence === "weekly"}
      <label class="fld">
        <span>{t("schedules.fWeekday")}</span>
        <select bind:value={weekday}>
          {#each SCHEDULE_WEEKDAYS as day (day)}
            <option value={String(day)}>{t("schedules.weekday." + day)}</option>
          {/each}
        </select>
        {#if errors.weekday}<em class="fld-err" role="alert">{t(errors.weekday)}</em>{/if}
      </label>
    {/if}
    <label class="fld">
      <span>{t("schedules.fTime")}</span>
      <input
        type="time"
        bind:value={time_of_day}
        step="60"
        aria-invalid={errors.time_of_day ? "true" : undefined}
      />
      {#if errors.time_of_day}<em class="fld-err" role="alert">{t(errors.time_of_day)}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("schedules.fFormat")}</span>
      <select bind:value={format}>
        {#each SCHEDULE_FORMATS as item (item)}
          <option value={item}>{t("schedules.format." + item)}</option>
        {/each}
      </select>
      {#if errors.format}<em class="fld-err" role="alert">{t(errors.format)}</em>{/if}
    </label>
    <div class="fld wide">
      <ChannelPicker
        channels={channels}
        selected={channel_ids}
        onChange={(ids) => (channel_ids = ids)}
        legend={t("schedules.fChannels")}
        idPrefix="schedule-channels"
        help={t("schedules.noChannelHint")}
        error={errors.channel_ids ? t(errors.channel_ids) : channelsError}
      />
    </div>
    <label class="fld check schedule-enabled">
      <input type="checkbox" bind:checked={enabled} />
      <span>{t("schedules.fEnabled")}</span>
    </label>
    {#if saveError}<p class="form-error wide" role="alert">{saveError}</p>{/if}
    <div class="form-actions wide">
      <button type="submit" class="copy-btn primary" disabled={saving}>
        {saving ? t("schedules.saving") : t("schedules.save")}
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.cancel")}</button>
    </div>
  </form>
</section>

<style>
  .schedule-form-panel {
    margin-bottom: 10px;
  }
  .schedule-enabled {
    align-self: end;
    min-height: 28px;
  }
</style>
