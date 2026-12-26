<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtExact } from "./format.js";
  import { localeTag, t } from "./i18n.svelte.js";
  import {
    BACKUP_CADENCES,
    BACKUP_WEEKDAYS,
    backupFormFrom,
    backupPayload,
    backupRunPath,
    backupSchedulePath,
    backupStatusKey,
    backupsPath,
    formatBackupBytes,
    formatBackupLocal,
    mapBackupRow,
    mapBackupSchedule,
    mapBackups,
    validateBackupForm,
  } from "./backup.js";

  // Settings → Backups: scheduled backup settings, passphrase status, manual
  // run and the list of platform backups. The server owns the passphrase and
  // decides whether a run or schedule is allowed; the UI only reports status.
  let { refreshToken = 0 } = $props();

  let loaded = $state(false);
  let loadError = $state("");
  let forbidden = $state(false);
  let schedule = $state(null);
  let form = $state(backupFormFrom(null));
  let errors = $state({});
  let saving = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let runBusy = $state(false);
  let runError = $state("");
  let runNotice = $state("");
  let backups = $state(null);
  let backupsLoading = $state(false);
  let backupsError = $state("");

  let viewer = $derived(isViewer());
  let scheduleView = $derived(mapBackupSchedule(schedule));
  let backupList = $derived(mapBackups(backups));

  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function applySchedule(data) {
    schedule = data;
    form = backupFormFrom(data);
  }

  async function loadSchedule() {
    if (viewer) return;
    loadError = "";
    try {
      applySchedule(await apiJSON(backupSchedulePath()));
      loaded = true;
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      loadError = t("backup.loadFailed") + ": " + errMsg(err);
    }
  }

  async function loadBackups() {
    if (viewer) return;
    backupsLoading = true;
    backupsError = "";
    try {
      backups = await apiJSON(backupsPath());
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      backupsError = t("backup.listLoadFailed") + ": " + errMsg(err);
    } finally {
      backupsLoading = false;
    }
  }

  function reload() {
    loadSchedule();
    loadBackups();
  }

  onMount(() => {
    if (!viewer) reload();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (!viewer) reload();
      });
    }
  });

  async function save(event) {
    event?.preventDefault?.();
    saveError = "";
    saveNotice = "";
    const check = validateBackupForm(form);
    errors = check.errors;
    if (!check.ok) return;
    saving = true;
    try {
      const res = await apiJSON(backupSchedulePath(), { method: "PUT", body: backupPayload(form) });
      applySchedule(res);
      saveNotice = t("backup.saved");
    } catch (err) {
      saveError = t("backup.saveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }

  async function runBackup() {
    if (viewer || runBusy) return;
    runBusy = true;
    runError = "";
    runNotice = "";
    try {
      const res = await apiJSON(backupRunPath(), { method: "POST" });
      runNotice = t("backup.runDone", { name: mapBackupRow(res).name });
      await loadBackups();
      await loadSchedule();
    } catch (err) {
      const msg = err?.status === 409 ? t("backup.runConflict") : errMsg(err);
      runError = t("backup.runFailed") + ": " + msg;
    } finally {
      runBusy = false;
    }
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("backup.title")}</h2>
</div>
<section class="panel setting-panel backup-panel" aria-busy={!loaded && !loadError && !viewer && !forbidden}>
  <p class="form-hint">{t("backup.intro")}</p>
  {#if viewer || forbidden}
    <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
  {:else if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={loadSchedule}>{t("common.retry")}</button>
    </div>
  {:else if !loaded}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else}
    <form class="form-grid" onsubmit={save} novalidate>
      <label class="check wide">
        <input type="checkbox" bind:checked={form.enabled} />
        {t("backup.enabled")}
      </label>
      <label class="fld">
        <span>{t("backup.fCadence")}</span>
        <select bind:value={form.cadence}>
          {#each BACKUP_CADENCES as item (item)}
            <option value={item}>{t("backup.cadence." + item)}</option>
          {/each}
        </select>
        {#if errors.cadence}<em class="fld-err" role="alert">{t(errors.cadence)}</em>{/if}
      </label>
      {#if form.cadence === "weekly"}
        <label class="fld">
          <span>{t("backup.fWeekday")}</span>
          <select
            bind:value={form.weekday}
            aria-invalid={errors.weekday ? "true" : undefined}
            aria-describedby={errors.weekday ? "backup-weekday-err" : undefined}
          >
            <option value="">—</option>
            {#each BACKUP_WEEKDAYS as day (day)}
              <option value={String(day)}>{t("backup.weekday." + day)}</option>
            {/each}
          </select>
          {#if errors.weekday}<em id="backup-weekday-err" class="fld-err" role="alert">{t(errors.weekday)}</em>{/if}
        </label>
      {/if}
      <label class="fld">
        <span>{t("backup.fTime")}</span>
        <input
          type="time"
          step="60"
          bind:value={form.time_of_day}
          aria-invalid={errors.time_of_day ? "true" : undefined}
          aria-describedby={errors.time_of_day ? "backup-time-err" : undefined}
        />
        {#if errors.time_of_day}<em id="backup-time-err" class="fld-err" role="alert">{t(errors.time_of_day)}</em>{/if}
      </label>
      <label class="fld wide">
        <span>{t("backup.fDestination")}</span>
        <input
          type="text"
          bind:value={form.destination}
          autocomplete="off"
          spellcheck="false"
          placeholder="D:\SqlAuditBackups"
          aria-invalid={errors.destination ? "true" : undefined}
          aria-describedby={"backup-dest-help" + (errors.destination ? " backup-dest-err" : "")}
        />
        <small id="backup-dest-help">{t("backup.fDestinationHelp")}</small>
        {#if errors.destination}<em id="backup-dest-err" class="fld-err" role="alert">{t(errors.destination)}</em>{/if}
      </label>
      <label class="fld">
        <span>{t("backup.fRetention")}</span>
        <input
          type="number"
          min="1"
          max="50"
          step="1"
          inputmode="numeric"
          bind:value={form.retention_count}
          aria-invalid={errors.retention_count ? "true" : undefined}
          aria-describedby={"backup-retention-help" + (errors.retention_count ? " backup-retention-err" : "")}
        />
        <small id="backup-retention-help">{t("backup.fRetentionHelp")}</small>
        {#if errors.retention_count}
          <em id="backup-retention-err" class="fld-err" role="alert">{t(errors.retention_count)}</em>
        {/if}
      </label>
      <div class="form-actions wide">
        <button type="submit" class="copy-btn primary" disabled={saving}>
          {saving ? t("backup.saving") : t("backup.save")}
        </button>
      </div>
    </form>
    {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
    {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}

    <div class="backup-status">
      <p
        class={scheduleView.passphrase_configured ? "form-ok" : "backup-warning"}
        role={scheduleView.passphrase_configured ? "status" : "alert"}
      >
        {scheduleView.passphrase_configured ? t("backup.passphraseOk") : t("backup.passphraseMissing")}
      </p>
      <p class="form-hint">{t("backup.timezone", { zone: scheduleView.timezone || "—" })}</p>
      <p class="form-hint backup-run">
        <span>{t("backup.lastRun")}:</span>
        {#if scheduleView.last_run_at}
          <time datetime={scheduleView.last_run_at} title={fmtExact(scheduleView.last_run_at)}
            >{formatBackupLocal(scheduleView.last_run_at, scheduleView.timezone, localeTag())}</time
          >
          {#if scheduleView.last_status}
            <span class={"backup-status-tag " + scheduleView.last_status}
              >{t(backupStatusKey(scheduleView.last_status))}</span
            >
          {/if}
        {:else}
          <span class="c-faint">{t("backup.neverRun")}</span>
        {/if}
      </p>
      {#if scheduleView.last_error}
        <p class="form-error" role="alert">{t("backup.lastError", { error: scheduleView.last_error })}</p>
      {/if}
      {#if scheduleView.last_file}
        <p class="form-hint mono">{t("backup.lastFile", { file: scheduleView.last_file })}</p>
      {/if}
    </div>

    <div class="form-actions">
      <button type="button" class="copy-btn primary" onclick={runBackup} disabled={runBusy || saving}>
        {runBusy ? t("backup.running") : t("backup.runNow")}
      </button>
    </div>
    {#if runError}<p class="form-error" role="alert">{runError}</p>{/if}
    {#if runNotice}<p class="form-ok" role="status">{runNotice}</p>{/if}

    <div class="section-head">
      <h3 class="section-title">{t("backup.listTitle")}</h3>
      <button type="button" class="copy-btn" onclick={loadBackups} disabled={backupsLoading}>
        ↻ {t("backup.refresh")}
      </button>
    </div>
    {#if backupList.directory}
      <p class="form-hint mono">{t("backup.directory", { dir: backupList.directory })}</p>
    {/if}
    {#if backupsError}
      <div class="error-banner" role="alert">
        <span>{backupsError}</span>
        <button type="button" class="copy-btn" onclick={loadBackups}>{t("common.retry")}</button>
      </div>
    {/if}
    {#if backupList.backups.length === 0 && !backupsLoading && !backupsError}
      <p class="c-faint">{t("backup.empty")}</p>
    {:else if backupList.backups.length > 0}
      <div class="table-wrap">
        <table class="deck backup-deck" aria-busy={backupsLoading}>
          <caption class="sr-only">{t("backup.caption")}</caption>
          <thead>
            <tr>
              <th scope="col">{t("backup.thName")}</th>
              <th scope="col">{t("backup.thSize")}</th>
              <th scope="col">{t("backup.thCreated")}</th>
            </tr>
          </thead>
          <tbody>
            {#each backupList.backups as row (row.name)}
              <tr>
                <td class="mono backup-name">{row.name || "—"}</td>
                <td>{formatBackupBytes(row.size_bytes, localeTag())}</td>
                <td>
                  <time datetime={row.created_at} title={fmtExact(row.created_at)}
                    >{formatBackupLocal(row.created_at, scheduleView.timezone, localeTag())}</time
                  >
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else if backupsLoading}
      <p class="c-faint" role="status">{t("common.loading")}</p>
    {/if}
  {/if}
</section>

<style>
  .backup-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .backup-status {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 4px;
  }
  .backup-status p {
    margin: 0;
  }
  .backup-warning {
    margin: 0;
    color: var(--warn);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .backup-status-tag {
    font-weight: 600;
  }
  .backup-status-tag.ok {
    color: var(--ok);
  }
  .backup-status-tag.error {
    color: var(--fail);
  }
  .backup-run {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
  }
  .backup-name {
    font-size: 11px;
    overflow-wrap: anywhere;
  }
</style>
