<script>
  import { apiDownload, downloadViaObjectUrl } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { t } from "./i18n.svelte.js";
  import ReleaseNotes from "./ReleaseNotes.svelte";
  import {
    fallbackInstallerFilename,
    showInstallerButton,
    updateDownloadErrorKey,
  } from "./update.js";
  import { checkUpdate, updateState } from "./updateState.svelte.js";

  let update = $derived(updateState.info);
  let checking = $derived(updateState.checking);
  let checkError = $derived(updateState.error);
  let downloading = $state(false);
  let downloadError = $state("");
  let downloadNotice = $state("");
  let notesOpen = $state(false);
  let notes = $derived(update?.notes ?? []);

  let current = $derived(update?.current_version || "");
  let latest = $derived(update?.latest_version || "");
  let hasUpdate = $derived(update?.update_available === true);
  let canInstall = $derived(showInstallerButton(isViewer() ? "viewer" : "admin", update));

  async function downloadInstaller() {
    if (downloading || !canInstall) return;
    downloading = true;
    downloadError = "";
    downloadNotice = "";
    try {
      const { blob, filename } = await apiDownload("/api/update/installer");
      const suggested = filename || fallbackInstallerFilename(latest);
      downloadViaObjectUrl(suggested, blob);
      downloadNotice = t("update.downloaded", { filename: suggested });
    } catch (err) {
      const key = updateDownloadErrorKey(err);
      downloadError =
        key === "update.errorStatus"
          ? t(key, { status: err?.status ?? "?" })
          : t(key);
    } finally {
      downloading = false;
    }
  }

</script>

<div class="update-notice" role="group" aria-label={t("update.region")}>
  {#if current && hasUpdate && latest}
    <span class="update-version" title={t("update.current", { version: current })}>
      v{current} <span aria-hidden="true">→</span>
      <b>v{latest}</b>
    </span>
  {/if}

  <button
    type="button"
    class="mini-btn update-check"
    onclick={checkUpdate}
    disabled={checking}
    aria-busy={checking}
    title={t("update.checkTitle")}
  >
    ↻ {checking ? t("update.checking") : t("update.check")}
  </button>

  {#if notes.length}
    <button type="button" class="copy-btn" aria-haspopup="dialog" onclick={() => (notesOpen = true)}>
      {t("notes.show")}
    </button>
  {/if}

  {#if hasUpdate}
    <span class="update-available" role="status" aria-live="polite">
      {latest ? t("update.available", { version: latest }) : t("update.availableGeneric")}
    </span>
    {#if canInstall}
      <button
        type="button"
        class="copy-btn primary update-download"
        onclick={downloadInstaller}
        disabled={downloading}
        aria-busy={downloading}
      >
        {downloading ? t("update.downloading") : t("update.download")}
      </button>
      {#if downloading}
        <progress class="update-progress" aria-label={t("update.downloading")}></progress>
      {/if}
    {/if}
  {/if}

  {#if checkError}
    <span class="update-error" role="alert">{checkError}</span>
  {/if}
  {#if downloadError}
    <span class="update-error" role="alert">{downloadError}</span>
  {/if}
  {#if downloadNotice}
    <span class="update-ok" role="status">{downloadNotice}</span>
  {/if}
</div>

{#if notesOpen && notes.length}
  <ReleaseNotes title={t("notes.pendingTitle")} releases={notes} onClose={() => (notesOpen = false)} />
{/if}

<style>
  .update-notice {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 8px;
    min-width: 0;
    font-size: 11px;
    color: var(--muted);
  }
  .update-version {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
    color: var(--faint);
    font-variant-numeric: tabular-nums;
  }
  .update-version b {
    color: var(--accent);
    font-weight: 600;
  }
  .update-available {
    white-space: nowrap;
    color: var(--accent);
  }
  .update-error {
    color: var(--fail);
  }
  .update-ok {
    color: var(--ok);
  }
  .update-progress {
    width: 48px;
    height: 4px;
    accent-color: var(--accent);
  }
  @media (max-width: 720px) {
    .update-available {
      white-space: normal;
    }
  }
</style>
