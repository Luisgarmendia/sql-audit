<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtDateTime, fmtExact } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    TLS_FILE_ACCEPT,
    TLS_PATH,
    daysRemainingLabelKey,
    daysRemainingLevel,
    mapPortalTls,
    readFileText,
    tlsErrorHost,
    tlsErrorKey,
  } from "./portalTls.js";

  // Settings → Portal TLS certificate: inspect the active certificate served
  // by controld and replace the configured certificate/key pair.
  let { refreshToken = 0 } = $props();

  let loaded = $state(false);
  let loading = $state(false);
  let loadError = $state("");
  let forbidden = $state(false);
  let tls = $state(null);
  let certPem = $state("");
  let keyPem = $state("");
  let errors = $state({});
  let busy = $state(false);
  let actionError = $state("");
  let notice = $state("");

  let viewer = $derived(isViewer());
  let view = $derived(mapPortalTls(tls));
  let cert = $derived(view.certificate);
  let daysLevel = $derived(cert ? daysRemainingLevel(cert.days_remaining) : "unknown");
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadTls() {
    if (viewer) return;
    loading = true;
    loadError = "";
    try {
      tls = await apiJSON(TLS_PATH);
      loaded = true;
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      loadError = t("tls.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    if (!viewer) loadTls();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (!viewer) loadTls();
      });
    }
  });

  async function onCertFile(event) {
    const file = event?.currentTarget?.files?.[0] ?? event?.target?.files?.[0];
    if (!file || busy) return;
    actionError = "";
    try {
      certPem = await readFileText(file);
      errors = { ...errors, cert: "" };
    } catch (err) {
      actionError = t("tls.err.readFailed", { error: errMsg(err) });
    }
  }

  async function onKeyFile(event) {
    const file = event?.currentTarget?.files?.[0] ?? event?.target?.files?.[0];
    if (!file || busy) return;
    actionError = "";
    try {
      keyPem = await readFileText(file);
      errors = { ...errors, key: "" };
    } catch (err) {
      actionError = t("tls.err.readFailed", { error: errMsg(err) });
    }
  }

  function formError(err) {
    const key = tlsErrorKey(err?.status, err?.message);
    if (!key) return errMsg(err);
    if (key === "tls.err.hostMismatch") {
      return t(key, { host: tlsErrorHost(err?.message) || "—" });
    }
    return t(key);
  }

  function daysLabel(certificate) {
    if (!certificate) return t("tls.daysRemaining", { days: 0 });
    const level = daysRemainingLevel(certificate.days_remaining);
    if (level === "expired") return t("tls.expired");
    if (level === "unknown") return "—";
    return t(daysRemainingLabelKey(certificate.days_remaining), { days: certificate.days_remaining });
  }

  async function submit(event) {
    event?.preventDefault?.();
    if (viewer || busy) return;
    actionError = "";
    notice = "";
    const next = {};
    if (!certPem.trim()) next.cert = "tls.err.certRequired";
    if (!keyPem.trim()) next.key = "tls.err.keyRequired";
    errors = next;
    if (Object.keys(next).length > 0) return;
    busy = true;
    try {
      await apiJSON(TLS_PATH, {
        method: "PUT",
        body: { cert_pem: certPem, key_pem: keyPem },
      });
      certPem = "";
      keyPem = "";
      errors = {};
      notice = t("tls.updated");
      await loadTls();
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      actionError = t("tls.updateFailed") + ": " + formError(err);
    } finally {
      busy = false;
    }
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("tls.title")}</h2>
</div>
<section class="panel setting-panel tls-panel" aria-busy={!loaded && !loadError && !viewer && !forbidden}>
  <p class="form-hint">{t("tls.intro")}</p>
  {#if viewer || forbidden}
    <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
  {:else if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={loadTls}>{t("common.retry")}</button>
    </div>
  {:else if !loaded}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else if !view.managed}
    <div class="tls-not-managed" role="note">
      <p>{t("tls.notManaged")}</p>
      {#if view.reason}
        <p class="form-hint">{t("tls.reason", { reason: view.reason })}</p>
      {/if}
    </div>
  {:else}
    <div class="section-head tls-head">
      <h3 class="section-title">{t("tls.currentTitle")}</h3>
      <button type="button" class="copy-btn" onclick={loadTls} disabled={loading}>
        ↻ {t("tls.refresh")}
      </button>
    </div>
    {#if cert}
      <dl class="tls-facts">
        <dt>{t("tls.subject")}</dt>
        <dd>{cert.subject || "—"}</dd>
        <dt>{t("tls.issuer")}</dt>
        <dd>{cert.issuer || "—"}</dd>
        <dt>{t("tls.sans")}</dt>
        <dd>
          {#if cert.dns_names.length > 0}
            <ul class="tls-sans">
              {#each cert.dns_names as name (name)}
                <li>{name}</li>
              {/each}
            </ul>
          {:else}
            {t("tls.noSans")}
          {/if}
        </dd>
        <dt>{t("tls.notBefore")}</dt>
        <dd>
          {#if cert.not_before}
            <time datetime={cert.not_before} title={fmtExact(cert.not_before)}>{fmtDateTime(cert.not_before)}</time>
          {:else}—{/if}
        </dd>
        <dt>{t("tls.notAfter")}</dt>
        <dd>
          {#if cert.not_after}
            <time datetime={cert.not_after} title={fmtExact(cert.not_after)}>{fmtDateTime(cert.not_after)}</time>
          {:else}—{/if}
          <span class={"tls-days days-" + daysLevel} role="status">{daysLabel(cert)}</span>
        </dd>
        <dt>{t("tls.fingerprint")}</dt>
        <dd><code class="mono tls-fingerprint">{cert.fingerprint_sha256 || "—"}</code></dd>
      </dl>
      {#if daysLevel === "warn"}
        <p class="tls-warning" role="alert">{t("tls.expiringSoon")}</p>
      {/if}
    {:else}
      <p class="c-faint">—</p>
    {/if}
    {#if !view.host_matches}
      <p class="tls-warning" role="alert">{t("tls.hostMismatch")}</p>
    {/if}

    <div class="section-head tls-head">
      <h3 class="section-title">{t("tls.updateTitle")}</h3>
    </div>
    <p class="form-hint">{t("tls.updateIntro")}</p>
    <form class="form-grid tls-form" onsubmit={submit} novalidate>
      <div class="fld wide">
        <label class="tls-field-label" for="tls-cert-pem">{t("tls.certLabel")}</label>
        <textarea
          id="tls-cert-pem"
          rows="5"
          spellcheck="false"
          autocomplete="off"
          placeholder="-----BEGIN CERTIFICATE-----"
          bind:value={certPem}
          disabled={busy}
          aria-invalid={errors.cert ? "true" : undefined}
          aria-describedby={"tls-cert-help" + (errors.cert ? " tls-cert-err" : "")}
        ></textarea>
        <div class="tls-file-row">
          <label for="tls-cert-file">{t("tls.certFile")}</label>
          <input
            id="tls-cert-file"
            type="file"
            accept={TLS_FILE_ACCEPT}
            onchange={onCertFile}
            disabled={busy}
          />
        </div>
        <small id="tls-cert-help">{t("tls.certHelp")}</small>
        {#if errors.cert}
          <em id="tls-cert-err" class="fld-err" role="alert">{t(errors.cert)}</em>
        {/if}
      </div>
      <div class="fld wide">
        <label class="tls-field-label" for="tls-key-pem">{t("tls.keyLabel")}</label>
        <textarea
          id="tls-key-pem"
          rows="5"
          spellcheck="false"
          autocomplete="off"
          placeholder="-----BEGIN PRIVATE KEY-----"
          bind:value={keyPem}
          disabled={busy}
          aria-invalid={errors.key ? "true" : undefined}
          aria-describedby={"tls-key-help" + (errors.key ? " tls-key-err" : "")}
        ></textarea>
        <div class="tls-file-row">
          <label for="tls-key-file">{t("tls.keyFile")}</label>
          <input
            id="tls-key-file"
            type="file"
            accept={TLS_FILE_ACCEPT}
            onchange={onKeyFile}
            disabled={busy}
          />
        </div>
        <small id="tls-key-help">{t("tls.keyHelp")}</small>
        {#if errors.key}
          <em id="tls-key-err" class="fld-err" role="alert">{t(errors.key)}</em>
        {/if}
      </div>
      <div class="form-actions wide">
        <button type="submit" class="copy-btn primary" disabled={busy}>
          {busy ? t("tls.updating") : t("tls.update")}
        </button>
      </div>
    </form>
    {#if actionError}<p class="form-error" role="alert">{actionError}</p>{/if}
    {#if notice}<p class="form-ok" role="status">{notice}</p>{/if}
  {/if}
</section>

<style>
  .tls-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .tls-head {
    margin-top: 4px;
  }
  .tls-not-managed {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 6px 8px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
    background: var(--bg);
    color: var(--muted);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .tls-not-managed p {
    margin: 0;
  }
  .tls-facts {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 16px;
    margin: 0;
    font-size: 12px;
  }
  .tls-facts dt {
    color: var(--faint);
  }
  .tls-facts dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .tls-sans {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .tls-sans li {
    padding: 0 5px;
    border: 1px solid var(--line-2);
    border-radius: 9px;
    background: var(--bg);
    color: var(--text);
    font-size: 10.5px;
  }
  .tls-days {
    display: inline-block;
    margin-left: 6px;
    padding: 1px 6px;
    border: 1px solid var(--line-2);
    border-radius: 9px;
    font-size: 10px;
    font-weight: 600;
    white-space: nowrap;
  }
  .tls-days.days-ok {
    border-color: var(--ok);
    color: var(--ok);
  }
  .tls-days.days-warn {
    border-color: var(--warn);
    background: var(--warn-soft);
    color: var(--warn);
  }
  .tls-days.days-expired {
    border-color: var(--fail);
    background: var(--fail-soft);
    color: var(--fail);
  }
  .tls-days.days-unknown {
    color: var(--faint);
  }
  .tls-warning {
    margin: 0;
    padding: 4px 8px;
    border: 1px solid var(--warn);
    border-radius: 4px;
    background: var(--warn-soft);
    color: var(--warn);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .tls-fingerprint {
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .tls-form {
    grid-template-columns: 1fr;
  }
  .tls-field-label {
    font-size: 10.5px;
    color: var(--faint);
    letter-spacing: 0.04em;
  }
  .tls-file-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 8px;
    color: var(--muted);
    font-size: 10.5px;
  }
  .tls-file-row input[type="file"] {
    max-width: 100%;
    font-size: 10.5px;
    color: var(--text);
  }
  @media (max-width: 640px) {
    .tls-facts {
      grid-template-columns: 1fr;
      gap: 2px;
    }
    .tls-facts dd {
      margin-bottom: 6px;
    }
    .tls-days {
      margin-left: 0;
      margin-top: 2px;
    }
  }
</style>
