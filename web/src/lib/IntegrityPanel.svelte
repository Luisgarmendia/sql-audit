<script>
  import { onDestroy, onMount } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import { displayZone, fmtDateTime, fmtExact, fmtNumber, fmtUtc } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    mapReconciliation,
    reconciliationPath,
    sealsExportPath,
    sealsPath,
    shortHash,
    verifyPath,
  } from "./integrity.js";

  let { instance, now = 0, onClose, onSeals } = $props();

  let ro = $derived(auth.role === "viewer");
  let loading = $state(true);
  let recon = $state(null);
  let seals = $state(null);
  let reconError = $state("");
  let sealsError = $state("");
  let verifyResult = $state(null);
  let verifyError = $state("");
  let verifying = $state(false);
  let sealNotice = $state("");
  let sealError = $state("");
  let sealBusy = $state(false);
  let exportNotice = $state("");
  let exportError = $state("");
  let exportBusy = $state(false);

  let alive = true;
  let rec = $derived(recon ? mapReconciliation(recon) : null);
  let sealRows = $derived(Array.isArray(seals) ? seals : []);
  let zoneLabel = $derived(displayZone() || "UTC");

  const STATE_GLYPH = { ok: "●", falta: "■", sobra: "▲" };

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function currentNow() {
    return typeof now === "number" && now > 0 ? now : Date.now();
  }

  async function loadReconciliation() {
    reconError = "";
    try {
      const data = await apiJSON(reconciliationPath(instance.id));
      if (!alive) return;
      recon = data;
    } catch (err) {
      if (!alive) return;
      reconError = t("integrity.reconciliation.loadFailed") + ": " + errMsg(err);
    }
  }

  async function loadSeals() {
    sealsError = "";
    try {
      const data = await apiJSON(sealsPath(instance.id));
      if (!alive) return;
      const rows = Array.isArray(data) ? data : [];
      seals = rows;
      onSeals?.(rows);
    } catch (err) {
      if (!alive) return;
      sealsError = t("integrity.seals.loadFailed") + ": " + errMsg(err);
    }
  }

  async function load() {
    loading = true;
    await Promise.all([loadReconciliation(), loadSeals()]);
    if (alive) loading = false;
  }

  // Host view refresh action and "r" shortcut reload both blocks.
  export function reload() {
    return load();
  }

  async function verify() {
    if (verifying) return;
    verifying = true;
    verifyError = "";
    verifyResult = null;
    try {
      const data = await apiJSON(verifyPath(instance.id, seals || [], currentNow()));
      verifyResult = {
        valid: data?.valid === true,
        checked: typeof data?.checked === "number" && Number.isFinite(data.checked) ? data.checked : 0,
        mismatches: Array.isArray(data?.mismatches) ? data.mismatches : [],
      };
    } catch (err) {
      verifyError = t("integrity.verifyFailed") + ": " + errMsg(err);
    } finally {
      verifying = false;
    }
  }

  async function sealNow() {
    if (ro || sealBusy) return;
    sealBusy = true;
    sealError = "";
    sealNotice = "";
    try {
      const res = await apiJSON("/api/integrity/seal", {
        method: "POST",
        body: { instance_id: instance.id },
      });
      const created =
        typeof res?.created === "number" && Number.isFinite(res.created) ? Math.trunc(res.created) : 0;
      sealNotice = t("integrity.sealCreated", { count: fmtNumber(created) });
      await loadSeals();
    } catch (err) {
      sealError = t("integrity.sealFailed") + ": " + errMsg(err);
    } finally {
      sealBusy = false;
    }
  }

  async function exportSeals() {
    if (exportBusy) return;
    exportBusy = true;
    exportError = "";
    exportNotice = "";
    try {
      const { blob, filename } = await apiDownload(sealsExportPath(instance.id));
      const saved = await downloadBlob(filename || "integrity-seals-" + instance.id + ".json", blob);
      if (saved) exportNotice = t("integrity.exported", { name: saved.filename });
    } catch (err) {
      exportError = t("integrity.exportFailed") + ": " + errMsg(err);
    } finally {
      exportBusy = false;
    }
  }

  onMount(() => {
    load();
  });

  onDestroy(() => {
    alive = false;
  });
</script>

<section class="panel integrity-panel" aria-labelledby="integrity-title">
  <header class="panel-head">
    <h2 id="integrity-title">{t("integrity.title", { id: instance.id })}</h2>
    {#if onClose}
      <button type="button" class="copy-btn" onclick={() => onClose?.()}>{t("common.close")}</button>
    {/if}
  </header>

  {#if loading && recon === null && seals === null}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else}
    <section class="integrity-block" aria-labelledby="integrity-recon-title">
      <h3 id="integrity-recon-title">{t("integrity.reconciliation.title")}</h3>
      <p class="form-hint">{t("integrity.reconciliation.note")}</p>

      {#if reconError}
        <div class="error-banner" role="alert">
          <span>{reconError}</span>
          <button type="button" class="copy-btn" onclick={loadReconciliation}>{t("common.retry")}</button>
        </div>
      {:else if rec && rec.rows.length === 0}
        <p class="c-faint" role="status">{t("integrity.reconciliation.empty")}</p>
      {:else if rec}
        <p class="integrity-summary" role="status">
          {t("integrity.reconciliation.summary", {
            files: fmtNumber(rec.summary.files),
            delivered: fmtNumber(rec.summary.delivered),
            stored: fmtNumber(rec.summary.stored),
            state: rec.summary.ok ? t("integrity.reconciliation.ok") : t("integrity.reconciliation.mismatch"),
          })}
        </p>
        {#if rec.startedAt}
          <p class="form-hint">
            {t("integrity.reconciliation.since", { when: fmtDateTime(rec.startedAt, fmtUtc) })}
          </p>
        {/if}
        <div class="table-wrap">
          <table class="deck integrity-table">
            <caption class="sr-only">{t("integrity.reconciliation.title")} · {instance.id}</caption>
            <thead>
              <tr>
                <th scope="col">{t("integrity.thFile")}</th>
                <th scope="col">{t("integrity.thDelivered")}</th>
                <th scope="col">{t("integrity.thStored")}</th>
                <th scope="col">{t("integrity.thDifference")}</th>
                <th scope="col">{t("integrity.thState")}</th>
              </tr>
            </thead>
            <tbody>
              {#each rec.rows as row, index (row.fileName + ":" + index)}
                <tr>
                  <td class="mono file-cell">{row.fileName || "—"}</td>
                  <td class="num">{fmtNumber(row.delivered)}</td>
                  <td class="num">{fmtNumber(row.stored)}</td>
                  <td class="num">{row.difference > 0 ? "+" : ""}{fmtNumber(row.difference)}</td>
                  <td class={"int-state state-" + row.status}>
                    <span aria-hidden="true">{STATE_GLYPH[row.status]}</span>
                    {t("integrity.state." + row.status)}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>

    <section class="integrity-block" aria-labelledby="integrity-seals-title">
      <div class="integrity-head">
        <h3 id="integrity-seals-title">{t("integrity.seals.title")}</h3>
        <div class="panel-actions">
          <button
            type="button"
            class="copy-btn primary"
            disabled={ro || sealBusy}
            title={ro ? t("auth.needsAdmin") : undefined}
            onclick={sealNow}
          >{sealBusy ? t("integrity.sealing") : t("integrity.sealNow")}</button>
          <a
            class="copy-btn"
            href={sealsExportPath(instance.id)}
            download
            aria-busy={exportBusy ? "true" : undefined}
            onclick={(event) => {
              event.preventDefault();
              exportSeals();
            }}
          >{exportBusy ? t("integrity.exporting") : t("integrity.exportJson")}</a>
          <button type="button" class="copy-btn" disabled={verifying} onclick={verify}>
            {verifying ? t("integrity.verifying") : t("integrity.verify")}
          </button>
          {#if ro}<span class="form-hint">{t("auth.needsAdmin")}</span>{/if}
        </div>
      </div>
      <p class="form-hint">{t("integrity.seals.note")}</p>

      {#if sealNotice}<p class="form-ok" role="status">{sealNotice}</p>{/if}
      {#if sealError}<p class="form-error" role="alert">{sealError}</p>{/if}
      {#if exportNotice}<p class="form-ok" role="status">{exportNotice}</p>{/if}
      {#if exportError}<p class="form-error" role="alert">{exportError}</p>{/if}
      {#if verifyError}<p class="form-error" role="alert">{verifyError}</p>{/if}

      {#if verifyResult}
        <div class={"verify-result " + (verifyResult.valid ? "ok" : "fail")} role="status" aria-live="polite">
          {#if verifyResult.valid}
            <p>
              {verifyResult.checked === 0
                ? t("integrity.verifyValidNone")
                : t("integrity.verifyValid", { checked: fmtNumber(verifyResult.checked) })}
            </p>
          {:else}
            <p><b>{t("integrity.verifyInvalid", { count: fmtNumber(verifyResult.mismatches.length) })}</b></p>
            <ul>
              {#each verifyResult.mismatches as mismatch, index (index)}
                <li>
                  {t("integrity.mismatchPeriod", {
                    start: fmtDateTime(mismatch.period_start, fmtUtc),
                    end: fmtDateTime(mismatch.period_end, fmtUtc),
                  })} · {t("integrity.reason." + mismatch.reason)}
                </li>
              {/each}
            </ul>
          {/if}
        </div>
      {/if}

      {#if sealsError}
        <div class="error-banner" role="alert">
          <span>{sealsError}</span>
          <button type="button" class="copy-btn" onclick={loadSeals}>{t("common.retry")}</button>
        </div>
      {:else if seals !== null && sealRows.length === 0}
        <p class="c-faint" role="status">{t("integrity.seals.empty")}</p>
      {:else if sealRows.length > 0}
        <div class="table-wrap">
          <table class="deck integrity-table">
            <caption class="sr-only">{t("integrity.seals.caption", { id: instance.id })}</caption>
            <thead>
              <tr>
                <th scope="col">{t("integrity.thPeriod", { zone: zoneLabel })}</th>
                <th scope="col">{t("integrity.thEvents")}</th>
                <th scope="col">{t("integrity.thHash")}</th>
              </tr>
            </thead>
            <tbody>
              {#each sealRows as seal, index (seal.id ?? seal.period_start ?? index)}
                <tr>
                  <td class="period-cell">
                    <time datetime={seal.period_start} title={fmtExact(seal.period_start)}>
                      {fmtDateTime(seal.period_start, fmtUtc)}
                    </time>
                    –
                    <time datetime={seal.period_end} title={fmtExact(seal.period_end)}>
                      {fmtDateTime(seal.period_end, fmtUtc)}
                    </time>
                  </td>
                  <td class="num">{fmtNumber(seal.event_count || 0)}</td>
                  <td class="mono hash-cell" title={seal.hash || ""}>{shortHash(seal.hash) || "—"}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>
  {/if}
</section>

<style>
  .integrity-panel {
    max-width: 100%;
  }
  .integrity-block {
    margin-top: 10px;
  }
  .integrity-block:first-of-type {
    margin-top: 0;
  }
  .integrity-block h3 {
    margin: 0 0 4px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text);
  }
  .integrity-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px 10px;
  }
  .integrity-head h3 {
    margin: 0;
  }
  .integrity-summary {
    margin: 4px 0;
    color: var(--text);
  }
  .integrity-table {
    min-width: 420px;
  }
  .integrity-table thead th:first-child {
    width: auto;
    padding-left: 9px;
    padding-right: 9px;
  }
  .file-cell,
  .hash-cell,
  .period-cell {
    overflow-wrap: anywhere;
  }
  .int-state {
    font-weight: 600;
    white-space: nowrap;
  }
  .state-ok {
    color: var(--ok);
  }
  .state-falta {
    color: var(--fail);
  }
  .state-sobra {
    color: var(--warn);
  }
  .verify-result {
    margin: 6px 0;
    padding: 6px 8px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
  }
  .verify-result p {
    margin: 0;
  }
  .verify-result ul {
    margin: 4px 0 0;
    padding-left: 18px;
  }
  .verify-result.ok {
    border-color: var(--ok);
    background: var(--bg-3);
    color: var(--ok);
  }
  .verify-result.fail {
    border-color: var(--fail);
    background: var(--fail-soft);
    color: var(--fail);
  }
  .copy-btn {
    text-decoration: none;
  }
  @media (max-width: 600px) {
    .integrity-head {
      align-items: flex-start;
    }
    .integrity-table {
      min-width: 360px;
    }
  }
</style>
