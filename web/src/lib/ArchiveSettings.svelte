<script>
  import { onMount, untrack } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import {
    archiveDaysPath,
    archiveVerifyPath,
    consultSession,
    keyStatus,
    mapArchiveDays,
    mapVerifyResult,
    PUBLIC_KEY_FILENAME,
    validateArchiveForm,
    validateConsultRange,
  } from "./archive.js";
  import { fmtBytes, fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";

  // Settings → Archivo: cold archive settings, signing key, archived days with
  // verification, and the consult launcher (opens the archived audit log).
  let { refreshToken = 0, onConsult } = $props();

  const PAGE = 50;
  let ro = $derived(auth.role === "viewer");

  let loaded = $state(false);
  let loadError = $state("");
  let enabled = $state(false);
  let destination = $state("");
  let keyState = $state({ ok: true, error: "" });
  let saving = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let fieldError = $state("");
  let keyBusy = $state(false);
  let keyMsg = $state("");
  let keyMsgError = $state(false);

  let days = $state({ rows: [], total: 0 });
  let offset = $state(0);
  let daysLoading = $state(false);
  let daysError = $state("");
  let verifying = $state("");
  let verifyResults = $state({}); // day -> mapped verify result or { error }

  let fromDay = $state("");
  let toDay = $state("");
  let consultError = $state("");
  let consulting = $state(false);

  let lastToken = untrack(() => refreshToken);
  let seq = 0;

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadSettings() {
    loadError = "";
    try {
      const data = await apiJSON("/api/settings/archive");
      enabled = data?.enabled === true;
      destination = typeof data?.destination === "string" ? data.destination : "";
      keyState = keyStatus(data);
      loaded = true;
    } catch (err) {
      loadError = t("archive.loadFailed") + ": " + errMsg(err);
    }
  }

  async function loadDays() {
    const mine = ++seq;
    daysLoading = true;
    daysError = "";
    try {
      const data = await apiJSON(archiveDaysPath({ limit: PAGE, offset }));
      if (mine !== seq) return;
      days = mapArchiveDays(data);
    } catch (err) {
      if (mine !== seq) return;
      daysError = t("archive.daysLoadFailed") + ": " + errMsg(err);
    } finally {
      if (mine === seq) daysLoading = false;
    }
  }

  function reload() {
    loadSettings();
    loadDays();
  }

  onMount(() => {
    if (!ro) reload();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (!ro) reload();
      });
    }
  });

  function page(delta) {
    const next = Math.max(0, offset + delta * PAGE);
    if (next === offset || next >= days.total) return;
    offset = next;
    loadDays();
  }

  async function save(event) {
    event.preventDefault();
    saveError = "";
    saveNotice = "";
    fieldError = "";
    const check = validateArchiveForm({ enabled, destination });
    if (!check.ok) {
      fieldError = t("archive.err." + check.error);
      return;
    }
    saving = true;
    try {
      const res = await apiJSON("/api/settings/archive", {
        method: "PUT",
        body: { enabled, destination: destination.trim() },
      });
      enabled = res?.enabled === true;
      destination = typeof res?.destination === "string" ? res.destination : destination;
      saveNotice = t("archive.saved");
      loadSettings();
    } catch (err) {
      saveError = t("archive.saveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }

  async function downloadKey() {
    keyBusy = true;
    keyMsg = "";
    keyMsgError = false;
    try {
      const { blob, filename } = await apiDownload("/api/settings/archive/public-key");
      const saved = await downloadBlob(filename || PUBLIC_KEY_FILENAME, blob);
      if (saved) keyMsg = t("archive.keyDownloaded", { name: saved.filename });
    } catch (err) {
      keyMsgError = true;
      keyMsg = t("archive.keyFailed") + ": " + errMsg(err);
    } finally {
      keyBusy = false;
    }
  }

  async function verify(day) {
    verifying = day;
    try {
      const res = await apiJSON(archiveVerifyPath(day), { method: "POST" });
      verifyResults = { ...verifyResults, [day]: mapVerifyResult(res) };
    } catch (err) {
      verifyResults = { ...verifyResults, [day]: { error: t("archive.verifyError", { day }) + ": " + errMsg(err) } };
    } finally {
      verifying = "";
      loadDays();
    }
  }

  async function consult(event) {
    event.preventDefault();
    consultError = "";
    const check = validateConsultRange(fromDay, toDay);
    if (!check.ok) {
      consultError = t("archive.consultErr." + check.error);
      return;
    }
    consulting = true;
    try {
      const res = await apiJSON("/api/archive/consult", {
        method: "POST",
        body: { from_day: fromDay, to_day: toDay },
      });
      const session = consultSession(res);
      if (!session) throw new Error(t("archive.consultFailed"));
      onConsult?.(session);
    } catch (err) {
      consultError = t("archive.consultFailed") + ": " + errMsg(err);
    } finally {
      consulting = false;
    }
  }

  function unitLabel(row) {
    return row.late ? row.day + " · " + t("archive.late", { n: row.segment }) : row.day;
  }
  function statusGlyph(status) {
    return status === "verified" ? "●" : status === "failed" ? "■" : "○";
  }
  function fileLabel(file) {
    return file.late ? t("archive.late", { n: file.segment }) : file.day;
  }
  let shownFrom = $derived(days.total === 0 ? 0 : offset + 1);
  let shownTo = $derived(Math.min(offset + PAGE, days.total));
</script>

<div class="section-head">
  <h2 class="section-title">{t("archive.title")}</h2>
</div>
<section class="panel setting-panel archive-panel" aria-labelledby="archive-intro">
  <p id="archive-intro" class="form-hint">{t("archive.intro")}</p>
  {#if ro}
    <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
  {:else}
    {#if loadError}
      <div class="error-banner" role="alert">
        <span>{loadError}</span>
        <button type="button" class="copy-btn" onclick={loadSettings}>{t("common.retry")}</button>
      </div>
    {/if}
    {#if loaded}
      <form class="form-grid" onsubmit={save} novalidate>
        <label class="check wide">
          <input type="checkbox" bind:checked={enabled} />
          {t("archive.enabled")}
        </label>
        <label class="fld wide">
          <span>{t("archive.destination")}</span>
          <input
            type="text"
            bind:value={destination}
            autocomplete="off"
            spellcheck="false"
            placeholder="D:\SqlAuditArchive"
            aria-invalid={fieldError ? "true" : undefined}
            aria-describedby={"archive-dest-help" + (fieldError ? " archive-dest-err" : "")}
          />
          <small id="archive-dest-help">{t("archive.destinationHelp")}</small>
          {#if fieldError}<em id="archive-dest-err" class="fld-err">{fieldError}</em>{/if}
        </label>
        <div class="form-actions wide">
          <button type="submit" class="copy-btn primary" disabled={saving}>
            {saving ? t("archive.saving") : t("archive.save")}
          </button>
        </div>
      </form>
      {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
      {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}

      <h3 class="section-title">{t("archive.keyTitle")}</h3>
      {#if keyState.ok}
        <p class="form-ok" role="status">{t("archive.keyOk")}</p>
      {:else}
        <p class="form-error" role="alert">{t("archive.keyError", { error: keyState.error })}</p>
        <p class="form-hint">{t("archive.keyErrorHelp")}</p>
      {/if}
      <div class="form-actions">
        <button type="button" class="copy-btn" onclick={downloadKey} disabled={keyBusy}>
          {keyBusy ? t("archive.downloadingKey") : t("archive.downloadKey")}
        </button>
        <span class="form-hint">{t("archive.keyHelp")}</span>
      </div>
      {#if keyMsg}<p class={keyMsgError ? "form-error" : "form-ok"} role={keyMsgError ? "alert" : "status"}>{keyMsg}</p>{/if}

      <div class="section-head">
        <h3 class="section-title">{t("archive.daysTitle")}</h3>
        <button type="button" class="copy-btn" onclick={loadDays} disabled={daysLoading}>↻ {t("archive.refresh")}</button>
      </div>
      {#if daysError}
        <div class="error-banner" role="alert">
          <span>{daysError}</span>
          <button type="button" class="copy-btn" onclick={loadDays}>{t("common.retry")}</button>
        </div>
      {/if}
      {#if days.rows.length === 0 && !daysLoading && !daysError}
        <p class="c-faint">{t("archive.daysNone")}</p>
      {:else if days.rows.length > 0}
        <div class="table-wrap">
          <table class="deck archive-deck" aria-busy={daysLoading}>
            <caption class="sr-only">{t("archive.caption")}</caption>
            <thead>
              <tr>
                <th scope="col">{t("archive.thDay")}</th>
                <th scope="col">{t("archive.thRows")}</th>
                <th scope="col">{t("archive.thSize")}</th>
                <th scope="col">{t("archive.thStatus")}</th>
                <th scope="col">{t("archive.thLocation")}</th>
                <th scope="col" class="col-actions">{t("archive.thActions")}</th>
              </tr>
            </thead>
            <tbody>
              {#each days.rows as row (row.id)}
                <tr>
                  <td class="c-action">{unitLabel(row)}</td>
                  <td>{fmtNumber(row.rows)}</td>
                  <td>{fmtBytes(row.bytes)}</td>
                  <td>
                    <span class={"arch-status " + row.status}>
                      <span aria-hidden="true">{statusGlyph(row.status)}</span>
                      {t("archive.status." + row.status)}
                    </span>
                    {#if row.reason}<span class="form-hint arch-reason">{row.reason}</span>{/if}
                    {#if row.verifiedAt}
                      <time class="c-faint arch-reason" datetime={row.verifiedAt} title={fmtExact(row.verifiedAt)}
                        >{t("archive.verifiedAt", { when: fmtRelative(row.verifiedAt, Date.now()) })}</time
                      >
                    {/if}
                  </td>
                  <td class="mono arch-path">{row.path || "—"}</td>
                  <td class="col-actions">
                    {#if !row.late}
                      <button
                        type="button"
                        class="copy-btn"
                        disabled={verifying !== ""}
                        aria-label={t("archive.verifyAria", { day: row.day })}
                        onclick={() => verify(row.day)}
                      >
                        {verifying === row.day ? t("archive.verifying") : t("archive.verify")}
                      </button>
                    {/if}
                  </td>
                </tr>
                {#if !row.late && verifyResults[row.day]}
                  {@const result = verifyResults[row.day]}
                  <tr class="verify-detail">
                    <td colspan="6">
                      {#if result.error}
                        <p class="form-error" role="alert">{result.error}</p>
                      {:else}
                        <p class={result.ok ? "form-ok" : "form-error"} role={result.ok ? "status" : "alert"}>
                          {result.ok
                            ? t("archive.verifyOk", { day: result.day, count: result.files.filter((f) => !f.skipped).length })
                            : t("archive.verifyFailed", { day: result.day, failed: result.failed, count: result.files.filter((f) => !f.skipped).length })}
                        </p>
                        <ul class="verify-files">
                          {#each result.files as file (file.id)}
                            <li class={file.skipped ? "skip" : file.ok ? "ok" : "bad"}>
                              {t("archive.verifyFile", {
                                label: fileLabel(file),
                                result: file.skipped
                                  ? t("archive.fileSkipped")
                                  : file.ok
                                    ? t("archive.fileOk")
                                    : t("archive.fileFailed", { error: file.error }),
                              })}
                            </li>
                          {/each}
                        </ul>
                      {/if}
                    </td>
                  </tr>
                {/if}
              {/each}
            </tbody>
          </table>
        </div>
        <div class="form-actions">
          <button type="button" class="copy-btn" onclick={() => page(-1)} disabled={offset === 0 || daysLoading}>{t("archive.prev")}</button>
          <span class="form-hint" role="status">{t("archive.page", { from: shownFrom, to: shownTo, total: days.total })}</span>
          <button type="button" class="copy-btn" onclick={() => page(1)} disabled={offset + PAGE >= days.total || daysLoading}>{t("archive.next")}</button>
        </div>
      {/if}

      <h3 class="section-title">{t("archive.consultTitle")}</h3>
      <p class="form-hint">{t("archive.consultHelp")}</p>
      <form class="form-grid" onsubmit={consult} novalidate>
        <label class="fld">
          <span>{t("archive.consultFrom")}</span>
          <input type="date" bind:value={fromDay} aria-describedby={consultError ? "archive-consult-err" : undefined} aria-invalid={consultError ? "true" : undefined} />
        </label>
        <label class="fld">
          <span>{t("archive.consultTo")}</span>
          <input type="date" bind:value={toDay} aria-describedby={consultError ? "archive-consult-err" : undefined} aria-invalid={consultError ? "true" : undefined} />
        </label>
        <div class="form-actions setting-actions">
          <button type="submit" class="copy-btn primary" disabled={consulting}>
            {consulting ? t("archive.consulting") : t("archive.consult")}
          </button>
        </div>
      </form>
      {#if consultError}<p id="archive-consult-err" class="form-error" role="alert">{consultError}</p>{/if}
    {:else if !loadError}
      <p class="c-faint" role="status">{t("common.loading")}</p>
    {/if}
  {/if}
</section>

<style>
  .archive-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .archive-panel :global(.wide) {
    grid-column: 1 / -1;
  }
  .arch-status {
    font-weight: 600;
  }
  .arch-status.verified {
    color: var(--ok);
  }
  .arch-status.failed {
    color: var(--fail);
  }
  .arch-status.archived,
  .arch-status.unknown {
    color: var(--muted);
  }
  .arch-reason {
    display: block;
    font-size: 10.5px;
  }
  .arch-path {
    overflow-wrap: anywhere;
    font-size: 11px;
  }
  .verify-detail td {
    background: var(--bg-3);
    font-size: 11px;
  }
  .verify-files {
    margin: 2px 0 4px;
    padding-left: 18px;
  }
  .verify-files li.bad {
    color: var(--fail);
  }
  .verify-files li.ok {
    color: var(--ok);
  }
</style>
