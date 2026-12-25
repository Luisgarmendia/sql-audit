<script>
  import { untrack } from "svelte";
  import { apiDownload, downloadBlob } from "./api.js";
  import { evidenceRangeFromInputs, evidenceRangePath } from "./evidence.js";
  import { isoToZoneInput, knownZone, rangeBounds } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";

  let { filters = {}, now = Date.now(), onClose } = $props();

  const { zone, initialFrom, initialTo } = untrack(() => {
    const activeZone = knownZone(platformZone.zone || "America/Tegucigalpa");
    const bounds = rangeBounds(filters, now);
    const end = bounds.to || new Date(now).toISOString().replace(/\.\d+Z$/, "Z");
    return {
      zone: activeZone,
      initialFrom: bounds.from ? isoToZoneInput(bounds.from, activeZone) : "",
      initialTo: bounds.to || bounds.from ? isoToZoneInput(end, activeZone) : "",
    };
  });

  let fromLocal = $state(initialFrom);
  let toLocal = $state(initialTo);
  let error = $state("");
  let notice = $state("");
  let busy = $state(false);

  function close() {
    onClose?.();
  }

  function keydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  }

  async function submit(event) {
    event?.preventDefault?.();
    if (busy) return;
    error = "";
    notice = "";
    const check = evidenceRangeFromInputs(fromLocal, toLocal, zone);
    if (!check.ok) {
      error = t(check.error);
      return;
    }
    busy = true;
    try {
      const { blob, filename } = await apiDownload(evidenceRangePath(filters, check));
      const saved = await downloadBlob(filename || "evidence.zip", blob);
      notice = t("evidence.done", { file: saved?.filename || filename || "evidence.zip" });
    } catch (err) {
      error = t("evidence.failed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel evidence-panel" aria-labelledby="evidence-title" onkeydown={keydown}>
  <header class="panel-head">
    <h2 id="evidence-title">{t("evidence.title")}</h2>
    <button type="button" class="copy-btn" onclick={close}>{t("common.close")} <kbd>esc</kbd></button>
  </header>
  <p class="form-hint">{t("evidence.desc")}</p>
  <p class="form-hint">{t("evidence.filtersNote")}</p>
  {#if error}
    <div class="error-banner" role="alert"><span>{error}</span></div>
  {/if}
  {#if notice}
    <div class="error-banner notice" role="status"><span>{notice}</span></div>
  {/if}
  <form class="evidence-form" onsubmit={submit}>
    <label class="fld">
      <span>{t("evidence.from")}</span>
      <input
        type="datetime-local"
        bind:value={fromLocal}
        aria-label={t("evidence.from")}
      />
    </label>
    <label class="fld">
      <span>{t("evidence.to")}</span>
      <input
        type="datetime-local"
        bind:value={toLocal}
        aria-label={t("evidence.to")}
      />
    </label>
    <div class="form-actions">
      <button type="submit" class="copy-btn primary" disabled={busy}>
        {busy ? t("evidence.downloading") : t("evidence.download")}
      </button>
      <button type="button" class="copy-btn" onclick={close}>{t("common.cancel")}</button>
    </div>
    <span class="form-hint">{t("evidence.zoneNote", { zone })}</span>
  </form>
</section>

<style>
  .evidence-panel {
    margin-bottom: 8px;
  }
  .evidence-form {
    display: flex;
    align-items: flex-end;
    flex-wrap: wrap;
    gap: 8px 14px;
    margin-top: 6px;
  }
  .evidence-form .fld {
    flex: 1 1 190px;
  }
  @media (max-width: 700px) {
    .evidence-form .fld {
      flex-basis: 100%;
    }
  }
</style>
