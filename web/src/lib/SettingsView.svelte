<script>
  import { onMount, untrack } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { fmtBytes, fmtExact, fmtNumber, fmtRelative, fmtUtc } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import SmtpSettings from "./SmtpSettings.svelte";

  let { refreshToken = 0 } = $props();

  let storage = $state(null);
  let loading = $state(true);
  let loadError = $state("");
  let retention = $state("");
  let saving = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let backupBusy = $state(false);
  let backupError = $state("");
  let backupNotice = $state("");

  let loadSeq = 0;
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadStorage() {
    const seq = ++loadSeq;
    loading = true;
    loadError = "";
    try {
      const data = await apiJSON("/api/storage");
      if (seq !== loadSeq) return;
      storage = data;
      retention = data?.retention_days ?? 0;
      loading = false;
    } catch (err) {
      if (seq !== loadSeq) return;
      loading = false;
      loadError = t("settings.loadFailed") + ": " + errMsg(err);
    }
  }

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(loadStorage);
    }
  });

  onMount(loadStorage);

  async function saveRetention(event) {
    event.preventDefault();
    saveError = "";
    saveNotice = "";
    const value =
      retention === "" || retention === null || retention === undefined ? NaN : Number(retention);
    if (!Number.isInteger(value) || value < 0) {
      saveError = t("settings.retentionInvalid");
      return;
    }
    saving = true;
    try {
      const res = await apiJSON("/api/storage", {
        method: "PATCH",
        body: { retention_days: value },
      });
      const saved = res?.retention_days ?? value;
      storage = { ...(storage || {}), retention_days: saved };
      retention = saved;
      saveNotice = t("settings.retentionSaved");
    } catch (err) {
      saveError = t("settings.retentionSaveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }

  function fallbackBackupName() {
    const d = new Date();
    const pad = (n) => String(n).padStart(2, "0");
    return (
      "sqlaudit-backup-" +
      d.getFullYear() +
      pad(d.getMonth() + 1) +
      pad(d.getDate()) +
      "-" +
      pad(d.getHours()) +
      pad(d.getMinutes()) +
      pad(d.getSeconds()) +
      ".zip"
    );
  }

  async function downloadBackup() {
    if (backupBusy) return;
    backupBusy = true;
    backupError = "";
    backupNotice = "";
    try {
      const { blob, filename } = await apiDownload("/api/backup");
      const suggested = filename || fallbackBackupName();
      const saved = await downloadBlob(suggested, blob);
      if (!saved) return;
      backupNotice = t("settings.backupDownloaded") + ": " + (saved.filename || suggested);
    } catch (err) {
      backupError = t("settings.backupFailed") + ": " + errMsg(err);
    } finally {
      backupBusy = false;
    }
  }
</script>

<section class="content settings" aria-busy={loading}>
  <div class="section-head">
    <h2 class="section-title">{t("settings.storageTitle")}</h2>
  </div>

  {#if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={loadStorage}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if storage === null && loading}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else if storage}
    <div class="settings-grid">
      <article class="panel setting-card">
        <h3 class="section-title">{t("settings.dbSize")}</h3>
        <p class="setting-value">{fmtBytes((storage.db_bytes || 0) + (storage.wal_bytes || 0))}</p>
        <p class="c-faint setting-note">
          {t("settings.dbBreakdown", {
            db: fmtBytes(storage.db_bytes || 0),
            wal: fmtBytes(storage.wal_bytes || 0),
          })}
        </p>
      </article>
      <article class="panel setting-card">
        <h3 class="section-title">{t("settings.eventsCount")}</h3>
        <p class="setting-value">{fmtNumber(storage.events || 0)}</p>
      </article>
      <article class="panel setting-card">
        <h3 class="section-title">{t("settings.oldestEvent")}</h3>
        {#if storage.oldest_event_at}
          <p class="setting-value setting-date">
            <time datetime={storage.oldest_event_at} title={fmtExact(storage.oldest_event_at)}
              >{fmtUtc(storage.oldest_event_at)}</time
            >
          </p>
          <p class="c-faint setting-note">{fmtRelative(storage.oldest_event_at, Date.now())}</p>
        {:else}
          <p class="setting-value">—</p>
          <p class="c-faint setting-note">{t("settings.noEvents")}</p>
        {/if}
      </article>
      <article class="panel setting-card">
        <h3 class="section-title">{t("settings.newestEvent")}</h3>
        {#if storage.newest_event_at}
          <p class="setting-value setting-date">
            <time datetime={storage.newest_event_at} title={fmtExact(storage.newest_event_at)}
              >{fmtUtc(storage.newest_event_at)}</time
            >
          </p>
          <p class="c-faint setting-note">{fmtRelative(storage.newest_event_at, Date.now())}</p>
        {:else}
          <p class="setting-value">—</p>
          <p class="c-faint setting-note">{t("settings.noEvents")}</p>
        {/if}
      </article>
    </div>

    <div class="section-head">
      <h2 class="section-title">{t("settings.retentionTitle")}</h2>
    </div>
    <section class="panel setting-panel">
      <form class="form-grid" onsubmit={saveRetention} novalidate>
        <label class="fld">
          <span>{t("settings.retentionLabel")}</span>
          <input
            type="number"
            min="0"
            step="1"
            inputmode="numeric"
            bind:value={retention}
            aria-describedby="retention-help"
          />
          <small id="retention-help">{t("settings.retentionHelp")}</small>
        </label>
        <div class="form-actions setting-actions">
          <button type="submit" class="copy-btn primary" disabled={saving}>
            {saving ? t("server.saving") : t("common.save")}
          </button>
        </div>
      </form>
      {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
      {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}
    </section>

    <div class="section-head">
      <h2 class="section-title">{t("settings.backupTitle")}</h2>
    </div>
    <section class="panel setting-panel">
      <p class="form-hint setting-warning">{t("settings.backupWarning")}</p>
      <div class="form-actions">
        <button type="button" class="copy-btn primary" onclick={downloadBackup} disabled={backupBusy}>
          {backupBusy ? t("settings.preparingBackup") : t("settings.downloadBackup")}
        </button>
      </div>
      {#if backupError}<p class="form-error" role="alert">{backupError}</p>{/if}
      {#if backupNotice}<p class="form-ok" role="status">{backupNotice}</p>{/if}
    </section>
  {/if}

  <SmtpSettings />
</section>

<style>
  .settings {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .settings-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 10px;
  }
  .setting-card {
    margin: 0;
    padding: 10px 12px;
  }
  .setting-value {
    margin: 4px 0 2px;
    font-size: 16px;
    font-weight: 600;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .setting-date {
    font-size: 12px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .setting-note {
    margin: 0;
    font-size: 10.5px;
  }
  .setting-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .setting-panel .form-grid {
    align-items: end;
  }
  .setting-actions {
    align-self: end;
  }
  .setting-warning {
    margin: 0;
    color: var(--warn);
  }
</style>
