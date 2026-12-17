<script>
  import { onMount } from "svelte";
  import { apiJSON } from "./api.js";
  import { t } from "./i18n.svelte.js";

  const DEFAULT_FILTER = "(&(objectClass=user)(sAMAccountName={username}))";

  let loading = $state(true);
  let loadError = $state("");
  let passwordSet = $state(false);
  let enabled = $state(false);
  let url = $state("");
  let startTls = $state(false);
  let skipVerify = $state(false);
  let caPem = $state("");
  let bindDn = $state("");
  let bindPassword = $state("");
  let baseDn = $state("");
  let userFilter = $state(DEFAULT_FILTER);
  let adminGroup = $state("");
  let viewerGroup = $state("");
  let sessionHours = $state(8);

  let busy = $state(false);
  let testing = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let testUser = $state("");
  let testPass = $state("");
  let testError = $state("");
  let testResult = $state(null);

  let anyBusy = $derived(busy || testing || loading);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  const API_ERRORS = {
    "invalid username or password": "ldap.err.invalidCredentials",
    "user is not in an allowed group": "ldap.err.notInGroup",
    "directory login is not configured": "ldap.err.notConfigured",
    "forbidden": "auth.needsAdmin",
    "directory unavailable": "ldap.err.directoryUnavailable",
    "url must be ldaps://host[:port] or ldap://host[:port] with start_tls": "ldap.err.urlInvalid",
    "user_filter must contain {username}": "ldap.err.filterPlaceholder",
    "ca_pem must contain a PEM certificate": "ldap.err.caPemInvalid",
    "session_hours must be between 1 and 720": "ldap.err.hoursRange",
    "base_dn is required when enabled": "ldap.err.baseDnRequired",
    "admin_group_dn or viewer_group_dn is required when enabled": "ldap.err.groupRequired",
    "bind_password required when url or bind_dn changes": "ldap.err.passwordRequired",
    "directory settings storage is not available": "ldap.err.storageUnavailable",
    "directory is not configured": "ldap.err.notConfiguredTest",
    "username and password are required": "ldap.err.testCredsRequired",
    "request body too large": "smtp.err.bodyTooLarge",
    "invalid JSON body": "smtp.err.invalidBody",
  };

  // Known API error text -> localized message; unknown errors keep the raw server text.
  function apiErrMsg(err) {
    const raw = errMsg(err).trim();
    const key = API_ERRORS[raw];
    if (key) return t(key);
    if (/^plain ldap:\/\/ requires start_tls/.test(raw)) return t("ldap.err.insecureUrl");
    const testPrefix = "directory test failed: ";
    if (raw.startsWith(testPrefix)) return t("ldap.err.testFailed") + ": " + raw.slice(testPrefix.length);
    return errMsg(err);
  }

  let passwordEl = $state();

  function apply(data) {
    enabled = !!data?.enabled;
    url = data?.url ?? "";
    startTls = !!data?.start_tls;
    skipVerify = !!data?.insecure_skip_verify;
    caPem = data?.ca_pem ?? "";
    bindDn = data?.bind_dn ?? "";
    passwordSet = !!data?.bind_password_set;
    baseDn = data?.base_dn ?? "";
    userFilter = data?.user_filter || DEFAULT_FILTER;
    adminGroup = data?.admin_group_dn ?? "";
    viewerGroup = data?.viewer_group_dn ?? "";
    sessionHours = data?.session_hours || 8;
    bindPassword = "";
  }

  async function load() {
    loading = true;
    loadError = "";
    try {
      apply(await apiJSON("/api/settings/ldap"));
    } catch (err) {
      loadError = t("ldap.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(load);

  async function save(event) {
    event?.preventDefault();
    if (anyBusy) return;
    saveError = "";
    saveNotice = "";
    const hours = Number(sessionHours);
    if (enabled) {
      if (url.trim() === "" || baseDn.trim() === "") {
        saveError = t("ldap.requiredFields");
        return;
      }
      if (/^ldap:\/\//i.test(url.trim()) && !startTls) {
        saveError = t("ldap.plainRejected");
        return;
      }
    }
    if (!Number.isInteger(hours) || hours < 1 || hours > 720) {
      saveError = t("ldap.hoursInvalid");
      return;
    }
    busy = true;
    try {
      apply(
        await apiJSON("/api/settings/ldap", {
          method: "PUT",
          body: {
            enabled,
            url: url.trim(),
            start_tls: startTls,
            insecure_skip_verify: skipVerify,
            ca_pem: caPem,
            bind_dn: bindDn.trim(),
            bind_password: bindPassword,
            base_dn: baseDn.trim(),
            user_filter: userFilter.trim(),
            admin_group_dn: adminGroup.trim(),
            viewer_group_dn: viewerGroup.trim(),
            session_hours: hours,
          },
        }),
      );
      saveNotice = t("ldap.saved");
    } catch (err) {
      saveError = apiErrMsg(err);
      if (/^bind_password required/.test(errMsg(err).trim())) passwordEl?.focus();
    } finally {
      busy = false;
    }
  }

  async function runTest() {
    if (anyBusy) return;
    testError = "";
    testResult = null;
    if (testUser.trim() === "" || testPass === "") {
      testError = t("ldap.testRequired");
      return;
    }
    testing = true;
    try {
      const res = await apiJSON("/api/settings/ldap/test", {
        method: "POST",
        body: { username: testUser.trim(), password: testPass },
      });
      if (res?.ok && res.user) testResult = res.user;
      else testError = apiErrMsg(new Error(res?.error || t("ldap.testFailed")));
    } catch (err) {
      testError = apiErrMsg(err);
    } finally {
      testPass = "";
      testing = false;
    }
  }

  function testKey(ev) {
    if (ev.key === "Enter") {
      ev.preventDefault();
      runTest();
    }
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("ldap.title")}</h2>
  {#if !loading && !loadError}
    <span class="smtp-badge" class:on={enabled} role="status">
      {enabled ? t("ldap.enabled") : t("ldap.disabled")}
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
      <label class="check wide">
        <input type="checkbox" bind:checked={enabled} /> {t("ldap.enable")}
      </label>
      <label class="fld">
        <span>{t("ldap.url")}</span>
        <input bind:value={url} autocomplete="off" spellcheck="false" placeholder="ldaps://dc.example.com:636" />
      </label>
      <label class="fld">
        <span>{t("ldap.sessionHours")}</span>
        <input type="number" min="1" max="720" step="1" inputmode="numeric" bind:value={sessionHours} />
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={startTls} /> {t("ldap.startTls")}
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={skipVerify} /> {t("ldap.skipVerify")}
      </label>
      {#if skipVerify}
        <p class="ldap-warn wide" role="alert">{t("ldap.skipVerifyWarn")}</p>
      {/if}
      <label class="fld wide">
        <span>{t("ldap.caPem")}</span>
        <textarea bind:value={caPem} spellcheck="false" autocomplete="off" placeholder="-----BEGIN CERTIFICATE-----"></textarea>
      </label>
      <label class="fld">
        <span>{t("ldap.bindDn")}</span>
        <input bind:value={bindDn} autocomplete="off" spellcheck="false" />
      </label>
      <label class="fld">
        <span>{t("ldap.bindPassword")}{#if passwordSet} <em class="smtp-set">{t("smtp.passwordSet")}</em>{/if}</span>
        <input
          type="password"
          bind:this={passwordEl}
          bind:value={bindPassword}
          autocomplete="new-password"
          placeholder={passwordSet ? t("smtp.passwordKeep") : ""}
        />
      </label>
      <label class="fld">
        <span>{t("ldap.baseDn")}</span>
        <input bind:value={baseDn} autocomplete="off" spellcheck="false" placeholder="DC=example,DC=com" />
      </label>
      <label class="fld">
        <span>{t("ldap.userFilter")}</span>
        <input bind:value={userFilter} autocomplete="off" spellcheck="false" />
      </label>
      <label class="fld">
        <span>{t("ldap.adminGroup")}</span>
        <input bind:value={adminGroup} autocomplete="off" spellcheck="false" placeholder="CN=SQLAudit-Admins,OU=Groups,DC=example,DC=com" />
      </label>
      <label class="fld">
        <span>{t("ldap.viewerGroup")}</span>
        <input bind:value={viewerGroup} autocomplete="off" spellcheck="false" placeholder="CN=SQLAudit-Viewers,OU=Groups,DC=example,DC=com" />
      </label>
      <div class="form-actions wide">
        <button type="submit" class="copy-btn primary" disabled={anyBusy}>
          {busy ? t("server.saving") : t("ldap.save")}
        </button>
      </div>
    </form>
    {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
    {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}

    <div class="smtp-test">
      <label class="fld smtp-to">
        <span>{t("login.userLabel")}</span>
        <input bind:value={testUser} autocomplete="off" spellcheck="false" onkeydown={testKey} />
      </label>
      <label class="fld smtp-to">
        <span>{t("login.passwordLabel")}</span>
        <input type="password" bind:value={testPass} autocomplete="off" onkeydown={testKey} />
      </label>
      <button type="button" class="copy-btn" onclick={runTest} disabled={anyBusy}>
        {testing ? t("smtp.testing") : t("ldap.test")}
      </button>
    </div>
    {#if testError}<p class="form-error" role="alert">{testError}</p>{/if}
    {#if testResult}
      <p class="form-ok" role="status">
        {t("ldap.testOk", {
          user: testResult.display_name || testResult.username,
          role: t(testResult.role === "viewer" ? "auth.roleViewer" : "auth.roleAdmin"),
        })}
      </p>
    {/if}
    <p class="form-hint">{t("ldap.note")}</p>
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
  .smtp-test {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 8px 14px;
    margin-top: 6px;
  }
  .smtp-to {
    flex: 1 1 200px;
    max-width: 280px;
  }
</style>
