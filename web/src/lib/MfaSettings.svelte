<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { auth, clearToken } from "./auth.svelte.js";
  import { t } from "./i18n.svelte.js";
  import {
    mapMfaEnrollment,
    mapMfaState,
    mfaConfirmPath,
    mfaDisablePath,
    mfaEnrollPath,
    mfaErrorKey,
    mfaPath,
    mfaStateKey,
    mfaStatus,
    otpauthDisplay,
    supportsMfa,
    validateMfaCode,
    validateMfaPassword,
  } from "./security.js";

  // Settings → Security → TOTP MFA: enroll, confirm and disable for directory
  // (LDAP) sessions. The secret, otpauth URI and recovery codes are shown once.
  let { refreshToken = 0 } = $props();

  let loaded = $state(false);
  let loadError = $state("");
  let unavailable = $state(false);
  let mfa = $state({ enrolled: false, pending: false });
  let loading = $state(false);
  let confirmCode = $state("");
  let disableCode = $state("");
  let confirmPassword = $state("");
  let disablePassword = $state("");
  let errors = $state({});
  let busy = $state("");
  let actionError = $state("");
  let notice = $state("");
  let enrollment = $state(null);
  let copied = $state("");

  let allowed = $derived(supportsMfa(auth.method));
  let state = $derived(mfaStatus(mfa));
  let otpauth = $derived(enrollment ? otpauthDisplay(enrollment.otpauth_uri) : "");
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  // Retry-After seconds -> "5 min 30 s"; empty when absent.
  function waitText(secs) {
    if (!Number.isFinite(secs) || secs < 1) return "";
    const min = Math.floor(secs / 60);
    const sec = secs % 60;
    if (min === 0) return t("login.waitSec", { sec });
    return sec === 0 ? t("login.waitMin", { min }) : t("login.waitMinSec", { min, sec });
  }

  function actionMessage(err, fallbackKey) {
    if (err?.status === 429) {
      const wait = waitText(err.retry_after);
      return wait ? t("security.mfa.lockedOutWait", { wait }) : t("security.mfa.lockedOut");
    }
    if (err?.status === 401) return t("security.mfa.wrongPassword");
    const key = mfaErrorKey(errMsg(err));
    return key ? t(key) : t(fallbackKey) + ": " + errMsg(err);
  }

  async function loadMfa() {
    if (!supportsMfa(auth.method)) {
      unavailable = true;
      return;
    }
    loading = true;
    loadError = "";
    try {
      mfa = mapMfaState(await apiJSON(mfaPath()));
      loaded = true;
    } catch (err) {
      if (err?.status === 403) {
        unavailable = true;
        return;
      }
      loadError = t("security.mfa.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    if (allowed) loadMfa();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (allowed) loadMfa();
      });
    }
  });

  async function enrollMfa(event) {
    event?.preventDefault?.();
    if (!allowed || busy) return;
    actionError = "";
    notice = "";
    busy = "enroll";
    try {
      const res = await apiJSON(mfaEnrollPath(), { method: "POST" });
      enrollment = mapMfaEnrollment(res);
      copied = "";
      errors = {};
      await loadMfa();
    } catch (err) {
      if (err?.status === 403) {
        unavailable = true;
        return;
      }
      actionError = actionMessage(err, "security.mfa.enrollFailed");
      if (err?.status === 409) await loadMfa();
    } finally {
      busy = "";
    }
  }

  async function confirmMfa(event) {
    event?.preventDefault?.();
    if (!allowed || busy) return;
    actionError = "";
    notice = "";
    const check = validateMfaCode(confirmCode);
    const pwCheck = validateMfaPassword(confirmPassword);
    errors = { ...errors, confirm: check.error, confirmPassword: pwCheck.error };
    if (!check.ok || !pwCheck.ok) return;
    const password = pwCheck.value;
    confirmPassword = "";
    busy = "confirm";
    try {
      await apiJSON(mfaConfirmPath(), {
        method: "POST",
        body: { code: check.value, password },
      });
      confirmCode = "";
      enrollment = null;
      copied = "";
      errors = {};
      // The server invalidates every session when MFA changes.
      clearToken(t("security.mfa.sessionChanged"));
    } catch (err) {
      if (err?.status === 403) {
        unavailable = true;
        return;
      }
      errors = { ...errors, confirm: "", confirmPassword: "" };
      actionError = actionMessage(err, "security.mfa.confirmFailed");
    } finally {
      busy = "";
    }
  }

  async function disableMfa(event) {
    event?.preventDefault?.();
    if (!allowed || busy) return;
    actionError = "";
    notice = "";
    const check = validateMfaCode(disableCode);
    const pwCheck = validateMfaPassword(disablePassword);
    errors = { ...errors, disable: check.error, disablePassword: pwCheck.error };
    if (!check.ok || !pwCheck.ok) return;
    const password = pwCheck.value;
    disablePassword = "";
    busy = "disable";
    try {
      await apiJSON(mfaDisablePath(), {
        method: "POST",
        body: { code: check.value, password },
      });
      disableCode = "";
      enrollment = null;
      copied = "";
      errors = {};
      // The server invalidates every session when MFA changes.
      clearToken(t("security.mfa.sessionChanged"));
    } catch (err) {
      if (err?.status === 403) {
        unavailable = true;
        return;
      }
      errors = { ...errors, disable: "", disablePassword: "" };
      actionError = actionMessage(err, "security.mfa.disableFailed");
    } finally {
      busy = "";
    }
  }

  async function copyValue(value, key) {
    if (!value) return;
    try {
      await navigator.clipboard.writeText(value);
      copied = key;
    } catch {
      copied = "fail";
    }
  }

  function copySecret() {
    return copyValue(enrollment?.secret, "secret");
  }

  function copyUri() {
    return copyValue(otpauth, "uri");
  }

  function copyCodes() {
    return copyValue(enrollment?.recovery_codes?.join("\n") || "", "codes");
  }

  function dismissEnrollment() {
    enrollment = null;
    copied = "";
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("security.mfa.title")}</h2>
</div>
<section
  class="panel setting-panel security-panel"
  aria-busy={!loaded && !loadError && allowed && !unavailable}
>
  <p class="form-hint">{t("security.mfa.intro")}</p>
  {#if !allowed || unavailable}
    <p class="form-hint" role="status">{t("security.mfa.ldapOnly")}</p>
  {:else}
    <div class="security-mfa-status">
      <span>{t("security.mfa.status")}:</span>
      <span class={"security-badge state-" + state}>{t(mfaStateKey(state))}</span>
      <button type="button" class="copy-btn" onclick={loadMfa} disabled={loading}>
        ↻ {t("security.refresh")}
      </button>
    </div>
    {#if enrollment}
      <div class="security-secret" role="alert">
        <p class="security-secret-title">{t("security.mfa.enrollWarning")}</p>
        <span class="form-hint">{t("security.mfa.secretLabel")}</span>
        <code class="security-secret-value">{enrollment.secret || "—"}</code>
        <div class="form-actions">
          <button type="button" class="copy-btn" onclick={copySecret}>
            {copied === "secret" ? t("common.copied") : t("security.mfa.copySecret")}
          </button>
        </div>
        {#if otpauth}
          <span class="form-hint">{t("security.mfa.otpauthLabel")}</span>
          <code class="security-secret-value">{otpauth}</code>
          <div class="form-actions">
            <button type="button" class="copy-btn" onclick={copyUri}>
              {copied === "uri" ? t("common.copied") : t("security.mfa.copyUri")}
            </button>
          </div>
        {/if}
        <span class="form-hint">{t("security.mfa.recoveryCodes")}</span>
        <ul class="security-mfa-codes">
          {#each enrollment.recovery_codes as item (item)}
            <li><code>{item}</code></li>
          {/each}
        </ul>
        <div class="form-actions">
          <button type="button" class="copy-btn" onclick={copyCodes}>
            {copied === "codes" ? t("common.copied") : t("security.mfa.copyCodes")}
          </button>
          <button type="button" class="copy-btn" onclick={dismissEnrollment}>
            {t("security.mfa.dismissCodes")}
          </button>
        </div>
        {#if copied === "fail"}
          <p class="form-error" role="alert">{t("common.copyFailed")}</p>
        {/if}
      </div>
    {/if}
    {#if actionError}<p class="form-error" role="alert">{actionError}</p>{/if}
    {#if notice}<p class="form-ok" role="status">{notice}</p>{/if}
    {#if loadError}
      <div class="error-banner" role="alert">
        <span>{loadError}</span>
        <button type="button" class="copy-btn" onclick={loadMfa}>{t("common.retry")}</button>
      </div>
    {:else if !loaded}
      <p class="c-faint" role="status">{t("common.loading")}</p>
    {:else if state !== "active"}
      <form class="form-grid" onsubmit={confirmMfa} novalidate>
        <label class="fld">
          <span>{t("security.mfa.codeLabel")}</span>
          <input
            type="text"
            bind:value={confirmCode}
            autocomplete="one-time-code"
            spellcheck="false"
            placeholder={t("security.mfa.codePlaceholder")}
            aria-invalid={errors.confirm ? "true" : undefined}
          />
          <small>{t("security.mfa.codeHint")}</small>
          {#if errors.confirm}
            <em class="fld-err" role="alert">{t(errors.confirm)}</em>
          {/if}
        </label>
        <label class="fld">
          <span>{t("security.mfa.passwordLabel")}</span>
          <input
            type="password"
            bind:value={confirmPassword}
            autocomplete="current-password"
            aria-invalid={errors.confirmPassword ? "true" : undefined}
          />
          <small>{t("security.mfa.passwordHint")}</small>
          {#if errors.confirmPassword}
            <em class="fld-err" role="alert">{t(errors.confirmPassword)}</em>
          {/if}
        </label>
        <div class="form-actions">
          <button type="button" class="copy-btn primary" disabled={busy === "enroll"} onclick={enrollMfa}>
            {busy === "enroll" ? t("security.mfa.enrolling") : t("security.mfa.enroll")}
          </button>
          <button type="submit" class="copy-btn primary" disabled={busy === "confirm"}>
            {busy === "confirm" ? t("security.mfa.confirming") : t("security.mfa.confirm")}
          </button>
        </div>
      </form>
    {:else}
      <form class="form-grid" onsubmit={disableMfa} novalidate>
        <label class="fld">
          <span>{t("security.mfa.codeLabel")}</span>
          <input
            type="text"
            bind:value={disableCode}
            autocomplete="one-time-code"
            spellcheck="false"
            placeholder={t("security.mfa.codePlaceholder")}
            aria-invalid={errors.disable ? "true" : undefined}
          />
          <small>{t("security.mfa.codeHint")}</small>
          {#if errors.disable}
            <em class="fld-err" role="alert">{t(errors.disable)}</em>
          {/if}
        </label>
        <label class="fld">
          <span>{t("security.mfa.passwordLabel")}</span>
          <input
            type="password"
            bind:value={disablePassword}
            autocomplete="current-password"
            aria-invalid={errors.disablePassword ? "true" : undefined}
          />
          <small>{t("security.mfa.passwordHint")}</small>
          {#if errors.disablePassword}
            <em class="fld-err" role="alert">{t(errors.disablePassword)}</em>
          {/if}
        </label>
        <div class="form-actions">
          <button type="submit" class="copy-btn danger" disabled={busy === "disable"}>
            {busy === "disable" ? t("security.mfa.disabling") : t("security.mfa.disable")}
          </button>
        </div>
      </form>
    {/if}
  {/if}
</section>
