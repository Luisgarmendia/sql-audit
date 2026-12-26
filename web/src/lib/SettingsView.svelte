<script>
  import { onMount, tick, untrack } from "svelte";
  import { ApiError, apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { fmtBytes, fmtDateTime, fmtExact, fmtNumber, fmtRelative, isoToInput } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import UpdateNotice from "./UpdateNotice.svelte";
  import ReleaseNotes from "./ReleaseNotes.svelte";
  import { updateState } from "./updateState.svelte.js";
  import SmtpSettings from "./SmtpSettings.svelte";
  import LdapSettings from "./LdapSettings.svelte";
  import ChannelsSettings from "./ChannelsSettings.svelte";
  import DeliveriesSettings from "./DeliveriesSettings.svelte";
  import HealthSettings from "./HealthSettings.svelte";
  import ArchiveSettings from "./ArchiveSettings.svelte";
  import BackupSettings from "./BackupSettings.svelte";
  import SecuritySettings from "./SecuritySettings.svelte";
  import ZoneSettings from "./ZoneSettings.svelte";
  import { indexStatus, lateRowsStatus, validateHotDays } from "./storageSettings.js";

  let { refreshToken = 0, onConsult } = $props();

  let idx = $derived(indexStatus(storage));
  let late = $derived(lateRowsStatus(storage));

  let installedNotes = $derived(updateState.info?.current_notes);
  let notesOpen = $state(false);

  let nowTick = $state(Date.now());
  onMount(() => {
    const id = setInterval(() => (nowTick = Date.now()), 15000);
    return () => clearInterval(id);
  });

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
  let backupOpen = $state(false);
  let passphrase = $state("");
  let passphrase2 = $state("");
  let backupBtn = $state();
  let passInput = $state();

  const MIN_PASS = 12;
  let longEnough = $derived(passphrase.length >= MIN_PASS);
  let matches = $derived(passphrase.length > 0 && passphrase === passphrase2);
  let passValid = $derived(longEnough && matches);
  let strength = $derived.by(() => {
    const p = passphrase;
    if (!p) return 0;
    const classes = [/[a-z]/, /[A-Z]/, /\d/, /[^A-Za-z0-9]/].filter((r) => r.test(p)).length;
    const score = (p.length >= 12 ? 1 : 0) + (p.length >= 16 ? 1 : 0) + (classes >= 3 ? 1 : 0);
    return p.length < MIN_PASS ? 1 : score >= 3 ? 3 : score >= 2 ? 2 : 1;
  });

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
    const check = validateHotDays(retention);
    if (!check.ok) {
      saveError = t("settings.retentionErr." + check.error);
      return;
    }
    const value = check.value;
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
    const now = new Date();
    // Date and minute in the platform zone; seconds are the same in every zone.
    const stamp = isoToInput(now.toISOString()).replace(/[-:]/g, "").replace("T", "-");
    return "sqlaudit-backup-" + stamp + String(now.getUTCSeconds()).padStart(2, "0") + ".sqlbackup";
  }

  function clearPass() {
    passphrase = "";
    passphrase2 = "";
  }

  async function openBackup() {
    backupError = "";
    backupNotice = "";
    backupOpen = true;
    await tick();
    passInput?.focus();
  }

  async function closeBackup() {
    if (backupBusy) return;
    clearPass();
    backupOpen = false;
    await tick();
    backupBtn?.focus();
  }

  function backupKey(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeBackup();
    }
  }

  async function downloadBackup(event) {
    event?.preventDefault();
    if (backupBusy || !passValid) return;
    backupBusy = true;
    backupError = "";
    backupNotice = "";
    const pass = passphrase;
    let ok = false;
    try {
      const { blob, filename } = await apiDownload("/api/backup", {
        method: "POST",
        body: { passphrase: pass },
      });
      clearPass();
      const suggested = filename || fallbackBackupName();
      const saved = await downloadBlob(suggested, blob);
      if (!saved) return;
      ok = true;
      backupNotice = t("settings.backupDownloaded") + ": " + (saved.filename || suggested);
    } catch (err) {
      const msg =
        err instanceof ApiError &&
        err.status === 400 &&
        err.message === "passphrase must be at least 12 characters"
          ? t("settings.backupPassTooShort")
          : errMsg(err);
      backupError = t("settings.backupFailed") + ": " + msg;
    } finally {
      clearPass();
      backupBusy = false;
      if (ok) backupOpen = false;
    }
  }
</script>

<section class="content settings" aria-busy={loading}>
  <div class="section-head">
    <h2 class="section-title">{t("settings.controlPlaneTitle")}</h2>
  </div>
  <section class="panel setting-panel">
    <dl class="cp-facts">
      <dt>{t("settings.cpVersion")}</dt>
      <dd>
        {#if installedNotes}
          <button type="button" class="login-link" aria-haspopup="dialog" title={t("notes.show")} onclick={() => (notesOpen = true)}
            >v{updateState.info.current_version}</button
          >
        {:else}{updateState.info?.current_version ? "v" + updateState.info.current_version : "—"}{/if}
      </dd>
      <dt>{t("settings.cpLastCheck")}</dt>
      <dd>
        {#if updateState.checkedAt}
          {@const iso = new Date(updateState.checkedAt).toISOString()}
          <time datetime={iso} title={fmtExact(iso)}>{fmtRelative(iso, nowTick)} · {fmtDateTime(iso)}</time>
        {:else}—{/if}
      </dd>
      <dt>{t("settings.cpApiBase")}</dt>
      <dd class="mono">{typeof window !== "undefined" ? window.location.origin : ""}</dd>
    </dl>
    <UpdateNotice />
  </section>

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
              >{fmtDateTime(storage.oldest_event_at)}</time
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
              >{fmtDateTime(storage.newest_event_at)}</time
            >
          </p>
          <p class="c-faint setting-note">{fmtRelative(storage.newest_event_at, Date.now())}</p>
        {:else}
          <p class="setting-value">—</p>
          <p class="c-faint setting-note">{t("settings.noEvents")}</p>
        {/if}
      </article>
      <article class="panel setting-card">
        <h3 class="section-title">{t("settings.indexTitle")}</h3>
        <p class={"setting-value index-" + idx.state} role="status">{t(idx.key, idx.vars)}</p>
        {#if idx.state === "building"}
          <progress class="index-progress" max="100" value={idx.vars.percent} aria-label={t("settings.indexTitle")}></progress>
        {/if}
        {#if idx.state === "building" || idx.state === "ready" || idx.state === "unavailable"}
          <p class="c-faint setting-note">
            {t("settings.indexNote" + idx.state[0].toUpperCase() + idx.state.slice(1))}
          </p>
        {/if}
      </article>
      {#if late.pending}
        <article class="panel setting-card">
          <h3 class="section-title">{t("settings.lateRowsTitle")}</h3>
          <p class="setting-value">{t("settings.lateRowsValue", { count: fmtNumber(late.rows) })}</p>
          <p class="c-faint setting-note">{t("settings.lateRowsNote")}</p>
        </article>
      {/if}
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
            max="3650"
            step="1"
            inputmode="numeric"
            bind:value={retention}
            aria-invalid={saveError ? "true" : undefined}
            aria-describedby={"retention-help" + (saveError ? " retention-error" : "")}
          />
          <small id="retention-help">{t("settings.retentionHelp")}</small>
        </label>
        <div class="form-actions setting-actions">
          <button type="submit" class="copy-btn primary" disabled={saving}>
            {saving ? t("server.saving") : t("common.save")}
          </button>
        </div>
      </form>
      {#if saveError}<p id="retention-error" class="form-error" role="alert">{saveError}</p>{/if}
      {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}
    </section>

    <div class="section-head">
      <h2 class="section-title">{t("settings.backupTitle")}</h2>
    </div>
    <section class="panel setting-panel">
      <p class="form-hint setting-warning">{t("settings.backupWarning")}</p>
      {#if !backupOpen}
        <div class="form-actions">
          <button type="button" class="copy-btn primary" bind:this={backupBtn} onclick={openBackup}>
            {t("settings.downloadBackup")}
          </button>
        </div>
      {:else}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <form class="backup-form" onsubmit={downloadBackup} onkeydown={backupKey} novalidate>
          <div class="form-grid">
            <label class="fld">
              <span>{t("settings.backupPass")}</span>
              <input
                type="password"
                autocomplete="new-password"
                spellcheck="false"
                bind:this={passInput}
                bind:value={passphrase}
                aria-describedby="backup-checks"
                disabled={backupBusy}
              />
            </label>
            <label class="fld">
              <span>{t("settings.backupPassConfirm")}</span>
              <input
                type="password"
                autocomplete="new-password"
                spellcheck="false"
                bind:value={passphrase2}
                aria-describedby="backup-checks"
                disabled={backupBusy}
              />
            </label>
          </div>
          <ul class="backup-checks" id="backup-checks" aria-live="polite">
            <li class:ok={longEnough}>{longEnough ? "✓" : "✗"} {t("settings.backupCheckLength")}</li>
            <li class:ok={matches}>{matches ? "✓" : "✗"} {t("settings.backupCheckMatch")}</li>
            {#if passphrase}
              <li class={"strength s" + strength}>
                {t("settings.backupStrength")}: {t("settings.backupStrength" + strength)}
              </li>
            {/if}
          </ul>
          <p class="form-hint setting-warning">{t("settings.backupPassWarning")}</p>
          <div class="form-actions">
            <button type="submit" class="copy-btn primary" disabled={!passValid || backupBusy}>
              {backupBusy ? t("settings.preparingBackup") : t("settings.backupDownloadBtn")}
            </button>
            <button type="button" class="copy-btn" onclick={closeBackup} disabled={backupBusy}>
              {t("common.cancel")}
            </button>
          </div>
        </form>
      {/if}
      {#if backupError}<p class="form-error" role="alert">{backupError}</p>{/if}
      {#if backupNotice}<p class="form-ok" role="status">{backupNotice}</p>{/if}
    </section>
  {/if}

  <ZoneSettings />

  <ArchiveSettings {refreshToken} {onConsult} />

  <BackupSettings {refreshToken} />

  <SecuritySettings {refreshToken} />

  <SmtpSettings />

  <ChannelsSettings {refreshToken} />

  <DeliveriesSettings {refreshToken} />

  <HealthSettings {refreshToken} />

  <LdapSettings />
</section>

{#if notesOpen && installedNotes}
  <ReleaseNotes
    title={t("notes.installedTitle", { version: installedNotes.version })}
    releases={[installedNotes]}
    onClose={() => (notesOpen = false)}
  />
{/if}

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
  .index-progress {
    width: 100%;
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
  .cp-facts {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 16px;
    margin: 0;
    font-size: 12px;
  }
  .cp-facts dt {
    color: var(--faint);
  }
  .cp-facts dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .setting-actions {
    align-self: end;
  }
  .backup-form {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .backup-checks {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    font-size: 11.5px;
    color: var(--faint);
  }
  .backup-checks li.ok,
  .backup-checks li.s3 {
    color: var(--ok, var(--text));
  }
  .backup-checks li.s1 {
    color: var(--warn);
  }
  .setting-warning {
    margin: 0;
    color: var(--warn);
  }
</style>
