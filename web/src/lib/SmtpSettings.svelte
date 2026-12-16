<script>
  import { onMount } from "svelte";
  import { apiJSON } from "./api.js";
  import { t } from "./i18n.svelte.js";

  const TLS_MODES = ["starttls", "tls", "none"];
  const EMAIL_RE = /^[^\s@,]+@[^\s@,]+\.[^\s@,]+$/;

  let loading = $state(true);
  let loadError = $state("");
  let configured = $state(false);
  let passwordSet = $state(false);
  let host = $state("");
  let port = $state(587);
  let user = $state("");
  let password = $state("");
  let from = $state("");
  let tls = $state("starttls");
  let testTo = $state("");
  let testToTouched = false;

  let busy = $state(false); // save / disable in flight
  let testing = $state(false);
  let confirmDisable = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let testError = $state("");
  let testNotice = $state("");

  let anyBusy = $derived(busy || testing || loading);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  const PASSWORD_REQUIRED = "password required when host, port or user changes";
  const API_ERRORS = {
    [PASSWORD_REQUIRED]: "smtp.err.passwordRequired",
    "host must not be blank": "smtp.err.hostBlank",
    "port must be between 1 and 65535": "smtp.err.portRange",
    "tls must be starttls, tls or none": "smtp.err.tlsInvalid",
    "smtp settings storage is not available": "smtp.err.storageUnavailable",
    "SMTP is not configured": "smtp.err.notConfigured",
    "no recipient: provide to, or configure from or user": "smtp.err.noRecipient",
    "to must be a comma-separated list of valid email addresses": "smtp.err.toInvalid",
    "request body too large": "smtp.err.bodyTooLarge",
    "invalid JSON body": "smtp.err.invalidBody",
    "SMTP test failed: connection failed": "smtp.err.test.connectionFailed",
    "SMTP test failed: TLS handshake failed": "smtp.err.test.tlsFailed",
    "SMTP test failed: authentication failed": "smtp.err.test.authFailed",
    "SMTP test failed: sender or recipient rejected": "smtp.err.test.rejected",
    "SMTP test failed: send failed": "smtp.err.test.sendFailed",
  };

  // Known API error text -> localized message; unknown errors keep the raw server text.
  function apiErrMsg(err) {
    const key = API_ERRORS[errMsg(err).trim()];
    return key ? t(key) : errMsg(err);
  }

  let passwordEl = $state();

  function apply(data) {
    host = data?.host ?? "";
    port = data?.port || 587;
    user = data?.user ?? "";
    from = data?.from ?? "";
    tls = TLS_MODES.includes(data?.tls) ? data.tls : "starttls";
    passwordSet = !!data?.password_set;
    configured = host !== "";
    password = "";
    if (!testToTouched) testTo = from || user;
  }

  async function load() {
    loading = true;
    loadError = "";
    try {
      apply(await apiJSON("/api/settings/smtp"));
    } catch (err) {
      loadError = t("smtp.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(load);

  function clearMessages() {
    saveError = "";
    saveNotice = "";
    testError = "";
    testNotice = "";
  }

  async function put(body, okMessage) {
    busy = true;
    try {
      apply(await apiJSON("/api/settings/smtp", { method: "PUT", body }));
      saveNotice = okMessage;
    } catch (err) {
      saveError = apiErrMsg(err);
      if (errMsg(err).trim() === PASSWORD_REQUIRED) passwordEl?.focus();
    } finally {
      busy = false;
    }
  }

  async function save(event) {
    event?.preventDefault();
    if (anyBusy) return;
    clearMessages();
    confirmDisable = false;
    const portNum = Number(port);
    if (host.trim() === "") {
      saveError = t("smtp.hostRequired");
      return;
    }
    if (port === "" || port === null || !Number.isInteger(portNum) || portNum < 1 || portNum > 65535) {
      saveError = t("smtp.portInvalid");
      return;
    }
    if (from.trim() !== "" && !EMAIL_RE.test(from.trim())) {
      saveError = t("smtp.fromInvalid");
      return;
    }
    await put(
      {
        host: host.trim(),
        port: portNum,
        user: user.trim(),
        password,
        from: from.trim(),
        tls,
      },
      t("smtp.saved"),
    );
  }

  async function disable() {
    if (anyBusy) return;
    clearMessages();
    confirmDisable = false;
    await put({ host: "", port: Number(port) || 587, user: "", password: "", from: "", tls }, t("smtp.disabled"));
  }

  async function sendTest() {
    if (anyBusy) return;
    clearMessages();
    const to = testTo.trim();
    if (to !== "" && !EMAIL_RE.test(to)) {
      testError = t("smtp.toInvalid");
      return;
    }
    testing = true;
    try {
      await apiJSON("/api/settings/smtp/test", { method: "POST", body: to ? { to } : {} });
      testNotice = t("smtp.testSent", { to: to || from || user });
    } catch (err) {
      testError = apiErrMsg(err);
    } finally {
      testing = false;
    }
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("smtp.title")}</h2>
  {#if !loading && !loadError}
    <span class="smtp-badge" class:on={configured} role="status">
      {configured ? t("smtp.configured") : t("smtp.notConfigured")}
    </span>
  {/if}
</div>
<section class="panel setting-panel" aria-busy={loading}>
  {#if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {:else if loading}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else}
    <form class="form-grid" onsubmit={save} novalidate>
      <label class="fld">
        <span>{t("smtp.host")}</span>
        <input bind:value={host} autocomplete="off" spellcheck="false" placeholder="smtp.example.com" />
      </label>
      <label class="fld">
        <span>{t("smtp.port")}</span>
        <input type="number" min="1" max="65535" step="1" inputmode="numeric" bind:value={port} />
      </label>
      <label class="fld">
        <span>{t("smtp.security")}</span>
        <select bind:value={tls}>
          {#each TLS_MODES as mode (mode)}
            <option value={mode}>{t("smtp.tls." + mode)}</option>
          {/each}
        </select>
      </label>
      <label class="fld">
        <span>{t("smtp.user")}</span>
        <input bind:value={user} autocomplete="off" spellcheck="false" />
      </label>
      <label class="fld">
        <span>{t("smtp.password")}{#if passwordSet} <em class="smtp-set">{t("smtp.passwordSet")}</em>{/if}</span>
        <input
          type="password"
          bind:this={passwordEl}
          bind:value={password}
          autocomplete="new-password"
          placeholder={passwordSet ? t("smtp.passwordKeep") : ""}
        />
      </label>
      <label class="fld">
        <span>{t("smtp.from")}</span>
        <input type="email" bind:value={from} autocomplete="off" spellcheck="false" placeholder="alerts@example.com" />
      </label>
      <div class="form-actions wide smtp-actions">
        <button type="submit" class="copy-btn primary" disabled={anyBusy}>
          {busy && !confirmDisable ? t("server.saving") : t("smtp.save")}
        </button>
        {#if configured}
          {#if confirmDisable}
            <span class="smtp-confirm" role="group" aria-label={t("smtp.disable")}>
              <span>{t("smtp.disableConfirm")}</span>
              <button type="button" class="copy-btn" onclick={disable} disabled={anyBusy}>{t("common.confirm")}</button>
              <button type="button" class="copy-btn" onclick={() => (confirmDisable = false)} disabled={anyBusy}>{t("common.cancel")}</button>
            </span>
          {:else}
            <button type="button" class="copy-btn" onclick={() => (confirmDisable = true)} disabled={anyBusy}>
              {t("smtp.disable")}
            </button>
          {/if}
        {/if}
      </div>
    </form>
    {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
    {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}

    <div class="smtp-test">
      <label class="fld smtp-to">
        <span>{t("smtp.to")}</span>
        <input
          type="email"
          bind:value={testTo}
          oninput={() => (testToTouched = true)}
          autocomplete="off"
          spellcheck="false"
          onkeydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              sendTest();
            }
          }}
        />
      </label>
      <button type="button" class="copy-btn" onclick={sendTest} disabled={anyBusy || !configured}>
        {testing ? t("smtp.testing") : t("smtp.test")}
      </button>
    </div>
    {#if testError}<p class="form-error" role="alert">{testError}</p>{/if}
    {#if testNotice}<p class="form-ok" role="status">{testNotice}</p>{/if}
    <p class="form-hint">{t("smtp.note")}</p>
  {/if}
</section>

<style>
  .smtp-badge {
    padding: 1px 8px;
    border: 1px solid var(--line-2);
    border-radius: 9px;
    font-size: 10px;
    font-weight: 600;
    color: var(--muted);
    white-space: nowrap;
  }
  .smtp-badge.on {
    color: var(--ok);
    border-color: var(--ok);
  }
  .smtp-set {
    font-style: normal;
    color: var(--ok);
  }
  .smtp-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .smtp-confirm {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    color: var(--warn);
    font-size: 11px;
  }
  .smtp-test {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 8px 14px;
    margin-top: 6px;
  }
  .smtp-to {
    flex: 1 1 240px;
    max-width: 420px;
  }
  @media (max-width: 600px) {
    .smtp-to {
      max-width: none;
    }
  }
</style>
