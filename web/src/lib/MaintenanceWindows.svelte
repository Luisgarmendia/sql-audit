<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtExact, fmtZoned, knownZone } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    maintenanceWindowPath,
    maintenanceWindowsPath,
    windowState,
  } from "./maintenanceWindows.js";
  import { platformZone } from "./platformZone.svelte.js";
  import MaintenanceWindowForm from "./MaintenanceWindowForm.svelte";

  let { instances = [], now = Date.now(), refreshToken = 0 } = $props();

  let zone = $derived(knownZone(platformZone.zone || "America/Tegucigalpa"));
  let viewer = $derived(isViewer());

  let windows = $state(null);
  let loading = $state(true);
  let error = $state("");
  let actionError = $state("");
  let notice = $state("");
  let formOpen = $state(false);
  let editing = $state(null);
  let confirmId = $state(null);
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadWindows() {
    loading = true;
    try {
      const rows = await apiJSON(maintenanceWindowsPath());
      windows = Array.isArray(rows) ? rows : [];
      error = "";
    } catch (err) {
      error = t("maintenance.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(loadWindows);
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(loadWindows);
    }
  });

  function instanceLabel(id) {
    if (!id) return t("maintenance.allInstances");
    const inst = (instances || []).find((item) => item.id === id);
    if (!inst) return id;
    return inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id;
  }

  function openNew() {
    if (viewer) return;
    actionError = "";
    notice = "";
    editing = null;
    formOpen = true;
  }

  function openEdit(win) {
    if (viewer) return;
    actionError = "";
    notice = "";
    editing = win;
    formOpen = true;
  }

  function closeForm() {
    formOpen = false;
    editing = null;
  }

  function windowSaved() {
    closeForm();
    notice = t("maintenance.saved");
    loadWindows();
  }

  async function deleteWindow(target) {
    if (viewer || !target) return;
    actionError = "";
    notice = "";
    confirmId = null;
    try {
      await apiJSON(maintenanceWindowPath(target.id), { method: "DELETE" });
      notice = t("maintenance.deleted");
      await loadWindows();
    } catch (err) {
      actionError = t("maintenance.deleteFailed") + ": " + errMsg(err);
    }
  }
</script>

<section class="maintenance" aria-labelledby="maintenance-title">
  <div class="section-head">
    <h2 id="maintenance-title" class="section-title">{t("maintenance.title")}</h2>
    <span class="section-tools">
      <span class="form-hint">{t("reports.zoneNote", { zone })}</span>
      <button
        type="button"
        class="copy-btn primary"
        disabled={viewer}
        title={viewer ? t("auth.needsAdmin") : undefined}
        onclick={openNew}
      >{t("maintenance.new")}</button>
    </span>
  </div>
  <p class="form-hint">{t("maintenance.explanation")}</p>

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

  {#if formOpen}
    {#key editing?.id || "new"}
      <MaintenanceWindowForm
        window={editing}
        {instances}
        {zone}
        onClose={closeForm}
        onSaved={windowSaved}
      />
    {/key}
  {/if}

  {#if error}
    <div class="error-banner" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={loadWindows}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if loading && windows === null}
    <p class="note" role="status">{t("maintenance.loading")}</p>
  {:else if windows && windows.length === 0}
    <div class="empty-row"><p>{t("maintenance.empty")}</p></div>
  {:else if windows}
    <ul class="mw-list" aria-label={t("maintenance.title")}>
      {#each windows as win (win.id)}
        {@const state = windowState(win, now)}
        <li class={"mw-card mw-" + state}>
          <div class="mw-head">
            <b class="mw-instance">{instanceLabel(win.instance_id)}</b>
            <span class={"mw-badge st-" + state}>{t("maintenance.state." + state)}</span>
          </div>
          <p class="mw-when">
            <time datetime={win.starts_at} title={fmtExact(win.starts_at)}>{fmtZoned(win.starts_at, zone)}</time>
            →
            <time datetime={win.ends_at} title={fmtExact(win.ends_at)}>{fmtZoned(win.ends_at, zone)}</time>
            <span class="c-faint"> ({zone})</span>
          </p>
          {#if win.note}
            <p class="mw-note">{win.note}</p>
          {/if}
          {#if win.created_by}
            <p class="c-faint mw-created">{t("maintenance.createdBy", { name: win.created_by })}</p>
          {/if}
          <div class="row-actions">
            <button
              type="button"
              class="copy-btn"
              disabled={viewer}
              title={viewer ? t("auth.needsAdmin") : undefined}
              onclick={() => openEdit(win)}
            >{t("common.edit")}</button>
            {#if confirmId === win.id}
              <span role="alert">{t("maintenance.deleteConfirm")}</span>
              <button type="button" class="copy-btn danger" onclick={() => deleteWindow(win)}>{t("common.confirm")}</button>
              <button type="button" class="copy-btn" onclick={() => (confirmId = null)}>{t("common.cancel")}</button>
            {:else}
              <button
                type="button"
                class="copy-btn"
                disabled={viewer}
                title={viewer ? t("auth.needsAdmin") : undefined}
                onclick={() => (confirmId = win.id)}
              >{t("common.delete")}</button>
            {/if}
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .maintenance {
    margin: 14px 0 4px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    min-width: 0;
  }
  .mw-list {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 6px;
  }
  .mw-card {
    border: 1px solid var(--line);
    border-left: 2px solid var(--line-2);
    border-radius: 4px;
    padding: 7px 9px;
    background: var(--bg-2);
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .mw-card.mw-active {
    border-left-color: var(--ok);
  }
  .mw-card.mw-upcoming {
    border-left-color: var(--accent);
  }
  .mw-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 4px 8px;
  }
  .mw-instance {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .mw-badge {
    padding: 1px 7px;
    border: 1px solid var(--line-2);
    border-radius: 10px;
    font-size: 10px;
    white-space: nowrap;
  }
  .mw-badge.st-active {
    color: var(--ok);
    border-color: var(--ok);
  }
  .mw-badge.st-upcoming {
    color: var(--accent);
    border-color: var(--accent);
  }
  .mw-badge.st-past {
    color: var(--faint);
  }
  .mw-when {
    margin: 0;
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .mw-note {
    margin: 0;
    font-size: 11.5px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .mw-created {
    margin: 0;
    font-size: 10px;
  }
  @media (max-width: 700px) {
    .mw-list {
      grid-template-columns: 1fr;
    }
  }
</style>
