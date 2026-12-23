<script>
  import { onDestroy, onMount, tick } from "svelte";
  import { apiJSON } from "./api.js";
  import { fmtDateTime, fmtExact, fmtIso } from "./format.js";
  import { t } from "./i18n.svelte.js";

  // mode "revoke": confirm form (reason required) then the resulting cert list;
  // mode "certs": read-only certificate list for the instance.
  let { instance, mode, onClose, onRevoked } = $props();

  const MAX_REASON = 200;
  // svelte-ignore state_referenced_locally
  let phase = $state(mode); // "revoke" | "certs"; the panel is re-keyed per mode
  let data = $state(null);
  let loading = $state(false);
  let loadError = $state("");
  let reason = $state("");
  let formError = $state("");
  let busy = $state(false);
  let panelEl = $state();
  let returnFocus = null;

  let base = $derived("/api/instances/" + encodeURIComponent(instance.id));
  let reasonLen = $derived(Array.from(reason.trim()).length);

  // Known server messages mapped to the active locale; anything else is shown raw.
  function mapError(err) {
    const msg = err instanceof Error ? err.message : String(err);
    const known = {
      "reason is required": "certs.errReasonRequired",
      "reason must be at most 200 characters": "certs.errReasonTooLong",
      "instance not found": "certs.errNotFound",
      "internal server error": "certs.errInternal",
    };
    return known[msg] ? t(known[msg]) : msg;
  }

  function daysLeft(notAfter) {
    const ms = new Date(notAfter).getTime() - Date.now();
    if (Number.isNaN(ms)) return null;
    return Math.ceil(ms / 86400000);
  }

  function expiry(c) {
    const d = daysLeft(c.not_after);
    if (d === null) return "";
    if (d < 0) return t("certs.expired");
    return t("certs.expiresIn", { n: d });
  }

  function shortSerial(s) {
    return s && s.length > 16 ? s.slice(0, 8) + "…" + s.slice(-8) : s || "—";
  }

  async function loadCerts() {
    loading = true;
    loadError = "";
    try {
      data = await apiJSON(base + "/certificates");
    } catch (err) {
      loadError = t("certs.loadFailed") + ": " + mapError(err);
    } finally {
      loading = false;
    }
  }

  async function submit(ev) {
    ev.preventDefault();
    if (busy) return;
    const trimmed = reason.trim();
    if (!trimmed) {
      formError = t("certs.errReasonRequired");
      return;
    }
    if (reasonLen > MAX_REASON) {
      formError = t("certs.errReasonTooLong");
      return;
    }
    busy = true;
    formError = "";
    try {
      data = await apiJSON(base + "/revoke", { method: "POST", body: { reason: trimmed } });
      phase = "certs";
      onRevoked?.(instance);
    } catch (err) {
      formError = mapError(err);
    } finally {
      busy = false;
    }
  }

  function onPanelKey(ev) {
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      onClose();
    }
  }

  onMount(async () => {
    returnFocus = document.activeElement;
    if (mode === "certs") loadCerts();
    await tick();
    (panelEl?.querySelector("textarea") || panelEl?.querySelector("button"))?.focus();
  });

  onDestroy(() => {
    const el = returnFocus;
    if (el && document.contains(el) && typeof el.focus === "function") el.focus();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel cert-panel" aria-labelledby="cert-title" bind:this={panelEl} onkeydown={onPanelKey}>
  <header class="panel-head">
    <h2 id="cert-title">
      {phase === "revoke" ? t("certs.revokeTitle", { id: instance.id }) : t("certs.title", { id: instance.id })}
    </h2>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>

  {#if phase === "revoke"}
    <form onsubmit={submit}>
      <p class="form-error" role="note">{t("certs.warning")}</p>
      <label class="fld">
        <span>{t("certs.reason")}</span>
        <textarea
          rows="2"
          maxlength={MAX_REASON}
          required
          bind:value={reason}
          aria-invalid={formError ? "true" : undefined}
          disabled={busy}
        ></textarea>
        <small>{reasonLen}/{MAX_REASON}</small>
      </label>
      {#if formError}<p class="form-error" role="alert">{formError}</p>{/if}
      <div class="panel-actions cert-actions">
        <button type="submit" class="copy-btn danger" disabled={busy || reasonLen === 0}>
          {busy ? t("certs.revoking") : t("certs.confirm")}
        </button>
        <button type="button" class="copy-btn" onclick={onClose} disabled={busy}>{t("common.cancel")}</button>
      </div>
    </form>
  {:else if loading}
    <p class="c-faint" role="status">{t("certs.loading")}</p>
  {:else if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={loadCerts}>{t("common.retry")}</button>
    </div>
  {:else if data}
    {#if data.revoked}
      <p role="status">
        <span class="revoked-badge">{t("certs.revoked")}</span>
        <span class="c-dim"> {fmtDateTime(data.revoked_at, fmtIso)}{data.revoked_reason ? " · " + data.revoked_reason : ""}</span>
      </p>
    {/if}
    {#if !data.certificates || data.certificates.length === 0}
      <p class="c-faint">{t("certs.none")}</p>
    {:else}
      <div class="table-wrap">
        <table class="deck">
          <caption class="sr-only">{t("certs.caption", { id: instance.id })}</caption>
          <thead>
            <tr>
              <th>{t("certs.thSerial")}</th>
              <th>{t("certs.thKind")}</th>
              <th>{t("certs.thIssued")}</th>
              <th>{t("certs.thNotAfter")}</th>
              <th>{t("certs.thRevoked")}</th>
            </tr>
          </thead>
          <tbody>
            {#each data.certificates as c (c.serial)}
              <tr>
                <td class="c-action" title={c.serial}>{shortSerial(c.serial)}</td>
                <td class="c-dim">{c.kind}</td>
                <td><time datetime={c.issued_at} title={fmtExact(c.issued_at)}>{fmtDateTime(c.issued_at, fmtIso)}</time></td>
                <td>
                  <time datetime={c.not_after} title={fmtExact(c.not_after)}>{fmtDateTime(c.not_after, fmtIso)}</time>
                  <span class="c-faint"> · {expiry(c)}</span>
                </td>
                <td>
                  {#if c.revoked_at}
                    <span class="revoked-badge">{t("certs.revoked")}</span>
                    <span class="c-dim"> {fmtDateTime(c.revoked_at, fmtIso)}{c.revoked_reason ? " · " + c.revoked_reason : ""}</span>
                  {:else}
                    <span class="c-faint">—</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>
