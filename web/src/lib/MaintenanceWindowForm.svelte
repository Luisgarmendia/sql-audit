<script>
  import { untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { t } from "./i18n.svelte.js";
  import {
    MAINTENANCE_NOTE_MAX,
    maintenanceWindowPayload,
    maintenanceWindowPath,
    maintenanceWindowsPath,
    windowFormFrom,
  } from "./maintenanceWindows.js";

  let { window = null, instances = [], zone = "America/Tegucigalpa", onClose, onSaved } = $props();

  const initial = untrack(() => windowFormFrom(window, zone));

  let instance_id = $state(initial.instance_id);
  let starts_local = $state(initial.starts_local);
  let ends_local = $state(initial.ends_local);
  let note = $state(initial.note);
  let errors = $state({});
  let saveError = $state("");
  let saving = $state(false);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function keydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose?.();
    }
  }

  async function submit(event) {
    event?.preventDefault?.();
    saveError = "";
    const form = { instance_id, starts_local, ends_local, note };
    const check = maintenanceWindowPayload(form, zone);
    errors = check.errors;
    if (!check.ok) return;
    saving = true;
    try {
      const saved = window
        ? await apiJSON(maintenanceWindowPath(window.id), { method: "PUT", body: check.body })
        : await apiJSON(maintenanceWindowsPath(), { method: "POST", body: check.body });
      onSaved?.(saved);
    } catch (err) {
      saveError = t("maintenance.saveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel mw-form-panel" aria-labelledby="mw-form-title" onkeydown={keydown}>
  <header class="panel-head">
    <h3 id="mw-form-title" class="section-title">
      {window ? t("maintenance.editTitle") : t("maintenance.newTitle")}
    </h3>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>
  <form class="form-grid" onsubmit={submit} novalidate>
    <label class="fld">
      <span>{t("maintenance.fInstance")}</span>
      <select bind:value={instance_id}>
        <option value="">{t("maintenance.allInstances")}</option>
        {#each instances || [] as inst (inst.id)}
          <option value={inst.id}>{inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id}</option>
        {/each}
        {#if instance_id && !(instances || []).some((inst) => inst.id === instance_id)}
          <option value={instance_id}>{instance_id}</option>
        {/if}
      </select>
    </label>
    <label class="fld">
      <span>{t("maintenance.fStarts")}</span>
      <input
        type="datetime-local"
        bind:value={starts_local}
        aria-invalid={errors.starts_local ? "true" : undefined}
      />
      {#if errors.starts_local}<em class="fld-err" role="alert">{t(errors.starts_local)}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("maintenance.fEnds")}</span>
      <input
        type="datetime-local"
        bind:value={ends_local}
        aria-invalid={errors.ends_local ? "true" : undefined}
      />
      {#if errors.ends_local}<em class="fld-err" role="alert">{t(errors.ends_local)}</em>{/if}
    </label>
    <label class="fld wide">
      <span>{t("maintenance.fNote")}</span>
      <textarea
        rows="2"
        maxlength={MAINTENANCE_NOTE_MAX}
        bind:value={note}
        placeholder={t("maintenance.fNoteHelp")}
      ></textarea>
      {#if errors.note}<em class="fld-err" role="alert">{t(errors.note)}</em>{/if}
    </label>
    <p class="form-hint wide">{t("maintenance.fZoneNote", { zone })}</p>
    {#if saveError}<p class="form-error wide" role="alert">{saveError}</p>{/if}
    <div class="form-actions wide">
      <button type="submit" class="copy-btn primary" disabled={saving}>
        {saving ? t("maintenance.saving") : t("maintenance.save")}
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.cancel")}</button>
    </div>
  </form>
</section>

<style>
  .mw-form-panel {
    margin-bottom: 10px;
  }
</style>
