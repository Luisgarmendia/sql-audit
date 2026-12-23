<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import {
    DAYS,
    firesALot,
    formFromTemplate,
    inputNames,
    serverErrorField,
    templateBody,
    validateTemplateForm,
  } from "./alarmTemplates.js";
  import { getLocale, t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";
  import AlarmPreview from "./AlarmPreview.svelte";
  import ChannelForm from "./ChannelForm.svelte";
  import ChannelPicker from "./ChannelPicker.svelte";

  // The one panel that adjusts, previews and activates a recommended alarm.
  let { template: current, now = Date.now(), onClose, onActivated, onConflict } = $props();

  // A catalog refresh must not reset what is being typed.
  const template = untrack(() => current);
  const names = inputNames(template);
  const has = (name) => names.includes(name);
  const title = template.name?.[getLocale()] || template.name?.es || template.key;

  let form = $state(formFromTemplate(template));
  let errors = $state({});
  let formError = $state("");
  let submitting = $state(false);
  let channelList = $state([]);
  let channelsError = $state("");
  let channelFormOpen = $state(false);
  let panelEl = $state();
  let range = $state("24h");
  let preview = $state(null);
  let previewLoading = $state(false);
  let previewError = $state("");
  let previewSeq = 0;
  let previewTimer = null;

  let accountsLabel = $derived(
    t("rec.form.accounts." + (template.key === "restore" || template.key === "ssms" ? template.key : "other"))
  );

  // Channels and silence do not change what the preview counts.
  let previewKey = $derived.by(() => {
    const invalid = validateTemplateForm(form, template);
    delete invalid.silence_minutes;
    if (Object.keys(invalid).length > 0) return "";
    const body = templateBody(form, template);
    delete body.channel_ids;
    delete body.silence_minutes;
    return JSON.stringify(body);
  });

  async function runPreview() {
    clearTimeout(previewTimer);
    if (!previewKey) return;
    const seq = ++previewSeq;
    previewLoading = true;
    previewError = "";
    try {
      const data = await apiJSON("/api/alarm-templates/" + encodeURIComponent(template.key) + "/preview", {
        method: "POST",
        body: { ...JSON.parse(previewKey), range },
      });
      if (seq === previewSeq) preview = data;
    } catch (err) {
      if (seq !== previewSeq) return;
      preview = null;
      previewError = t("alarmPreview.failed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === previewSeq) previewLoading = false;
    }
  }

  $effect(() => {
    void previewKey;
    void range;
    untrack(() => {
      clearTimeout(previewTimer);
      previewSeq++;
      preview = null;
      previewError = "";
      previewLoading = Boolean(previewKey);
      if (previewKey) previewTimer = setTimeout(runPreview, 350);
    });
  });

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
      form.channelIds = [...new Set([...form.channelIds, created.id])];
    }
  }

  function toggleDay(day, checked) {
    form.days = checked ? [...form.days, day] : form.days.filter((item) => item !== day);
  }

  async function submit(event) {
    event.preventDefault();
    formError = "";
    errors = Object.fromEntries(
      Object.entries(validateTemplateForm(form, template)).map(([name, key]) => [name, t(key)])
    );
    if (Object.keys(errors).length > 0) return;
    submitting = true;
    try {
      const rule = await apiJSON("/api/alarm-templates/" + encodeURIComponent(template.key) + "/activate", {
        method: "POST",
        body: { ...templateBody(form, template), name: title },
      });
      onActivated?.(rule, title);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (err?.status === 409) {
        formError = t("rec.err.active");
        onConflict?.();
      } else if (err?.status === 404) {
        formError = t("rec.err.gone");
      } else {
        const field = serverErrorField(message);
        if (has(field)) errors = { [field]: t("rec.err.server", { message }) };
        else formError = t("rec.err.failed", { message });
      }
    } finally {
      submitting = false;
    }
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
    panelEl?.querySelector("form input, form textarea")?.focus();
    return () => {
      clearTimeout(previewTimer);
      previewSeq++;
    };
  });
</script>

{#snippet fieldError(name)}
  {#if errors[name]}<em class="fld-err" role="alert">{errors[name]}</em>{/if}
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel" aria-label={t("rec.form.title", { name: title })} bind:this={panelEl} onkeydown={keydown}>
  <header class="panel-head">
    <h2>{t("rec.form.title", { name: title })}</h2>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>
  {#if channelFormOpen}
    <ChannelForm onClose={() => (channelFormOpen = false)} onSaved={channelCreated} />
  {/if}
  <form class="form-grid" onsubmit={submit} novalidate>
    {#if has("accounts")}
      <label class="fld wide">
        <span>{accountsLabel}</span>
        <textarea rows="2" bind:value={form.accounts} aria-invalid={errors.accounts ? "true" : undefined}></textarea>
        <small>{t("rec.form.listHelp")}</small>
        {@render fieldError("accounts")}
      </label>
    {/if}
    {#if has("threshold")}
      <label class="fld">
        <span>{t("rec.form.threshold")}</span>
        <input bind:value={form.threshold} inputmode="numeric" aria-invalid={errors.threshold ? "true" : undefined} />
        {@render fieldError("threshold")}
      </label>
    {/if}
    {#if has("window_seconds")}
      <label class="fld">
        <span>{t("rec.form.window")}</span>
        <input bind:value={form.windowMin} inputmode="decimal" aria-invalid={errors.window_seconds ? "true" : undefined} />
        {@render fieldError("window_seconds")}
      </label>
    {/if}
    {#if has("after_failures")}
      <label class="fld">
        <span>{t("rec.form.failCount")}</span>
        <input bind:value={form.failCount} inputmode="numeric" aria-invalid={errors.after_failures ? "true" : undefined} />
        {@render fieldError("after_failures")}
      </label>
      <label class="fld">
        <span>{t("rec.form.failWindow")}</span>
        <input bind:value={form.failWindowMin} inputmode="decimal" />
      </label>
    {/if}
    {#if has("first_seen")}
      <label class="fld">
        <span>{t("rec.form.learningDays")}</span>
        <input bind:value={form.learningDays} inputmode="numeric" aria-invalid={errors.first_seen ? "true" : undefined} />
        {@render fieldError("first_seen")}
      </label>
    {/if}
    {#if has("rows_over")}
      <label class="fld">
        <span>{t("rec.form.rowsOver")}</span>
        <input bind:value={form.rowsOver} inputmode="numeric" aria-invalid={errors.rows_over ? "true" : undefined} />
        {@render fieldError("rows_over")}
      </label>
    {/if}
    {#if has("silence_minutes")}
      <label class="fld">
        <span>{t("ruleForm.silence")}</span>
        <input type="number" min="0" step="1" bind:value={form.silence} aria-invalid={errors.silence_minutes ? "true" : undefined} />
        <small>{t("ruleForm.silenceHelp")}</small>
        {@render fieldError("silence_minutes")}
      </label>
    {/if}
    {#if has("outside_schedule")}
      <fieldset class="fld-group wide">
        <legend>{t("rec.form.schedule")}</legend>
        {#each DAYS as day (day)}
          <label class="check">
            <input type="checkbox" checked={form.days.includes(day)} onchange={(e) => toggleDay(day, e.currentTarget.checked)} />
            <span>{t("days." + day)}</span>
          </label>
        {/each}
        <label class="fld"><span>{t("rec.form.from")}</span><input bind:value={form.from} placeholder="08:00" /></label>
        <label class="fld"><span>{t("rec.form.to")}</span><input bind:value={form.to} placeholder="18:00" /></label>
        {#if platformZone.zone}<small class="c-faint">{t("rec.form.scheduleZone", { zone: platformZone.zone })}</small>{/if}
        {@render fieldError("outside_schedule")}
      </fieldset>
    {/if}
    {#if has("exclude_principals")}
      <label class="fld wide">
        <span>{t("rec.form.exclude")}</span>
        <input bind:value={form.exclude} aria-invalid={errors.exclude_principals ? "true" : undefined} />
        <small>{t("rec.form.listHelp")}</small>
        {@render fieldError("exclude_principals")}
      </label>
    {/if}
    {#if has("channel_ids")}
      <ChannelPicker
        channels={channelList}
        selected={form.channelIds}
        idPrefix="template-channels"
        legend={t("ruleForm.channel")}
        error={errors.channel_ids || channelsError}
        onChange={(ids) => (form.channelIds = ids)}
        onCreate={() => (channelFormOpen = true)}
      />
    {/if}
    <section class="panel preview-panel wide" aria-label={t("alarmPreview.title")}>
      <header class="panel-head"><h2>{t("alarmPreview.title")}</h2></header>
      <AlarmPreview
        {preview}
        loading={previewLoading}
        error={previewError}
        {range}
        onRange={(next) => (range = next)}
        onRefresh={runPreview}
        refreshDisabled={!previewKey}
        disabledMessage={previewKey ? "" : t("rec.form.previewAccounts")}
        {now}
      />
      {#if firesALot(preview, form.threshold)}
        <p class="form-warn" role="status">{t("rec.form.fireALot")}</p>
      {/if}
    </section>
    {#if form.channelIds.length === 0}
      <p class="form-warn wide" role="status">{t("rec.form.noChannel")}</p>
    {/if}
    {#if formError}
      <p class="form-error wide" role="alert">{formError}</p>
    {/if}
    <div class="form-actions wide">
      <button type="submit" class="copy-btn primary" disabled={submitting}>
        {submitting ? t("rec.form.submitting") : t("rec.form.submit")}
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.cancel")}</button>
    </div>
  </form>
</section>

<style>
  .form-warn {
    margin: 4px 0;
    color: var(--warn);
    font-size: 11.5px;
  }
</style>
