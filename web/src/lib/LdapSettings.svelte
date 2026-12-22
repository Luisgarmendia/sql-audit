<script>
  import { onMount } from "svelte";
  import { apiJSON } from "./api.js";
  import { t } from "./i18n.svelte.js";
  import {
    DEFAULT_FILTER,
    MIN_QUERY,
    queryTooLong,
    advancedNonDefault,
    baseDnFromDomain,
    buildUrl,
    certHostHint,
    codeKey,
    downgradeEnabled,
    passwordRequired,
    decomposeUrl,
    groupPlaceholder,
  } from "./ldap.js";

  let loading = $state(true);
  let loadError = $state("");
  let passwordSet = $state(false);
  let enabled = $state(false);
  let host = $state("");
  let security = $state("ldaps");
  let rawUrl = $state(""); // saved URL that does not fit host + security
  let rawStartTls = false;
  let skipVerify = $state(false);
  let caPem = $state("");
  let bindDn = $state("");
  let bindPassword = $state("");
  let baseDn = $state("");
  let baseDnAuto = $state(true); // base DN is the suggestion from the domain (shown, marked "sugerido")
  let userFilter = $state(DEFAULT_FILTER);
  let adminGroup = $state("");
  let viewerGroup = $state("");
  let sessionHours = $state(8);
  let advOpen = $state(false);
  let savedUrl = ""; // stored URL / service account, to detect changes (S12)
  let savedBindDn = "";
  let pwInvalid = $state(false);
  let certHost = $state(""); // certificate host suggested after a TLS hostname error (S11)
  let saved = $state(false); // server + service account are stored: group search works

  let busy = $state(false);
  let testing = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let testUser = $state("");
  let testPass = $state("");
  let testError = $state("");
  let testResult = $state(null);

  let anyBusy = $derived(busy || testing || loading);
  let suggestedBaseDn = $derived(baseDnFromDomain(host));

  $effect(() => {
    if (baseDnAuto) baseDn = suggestedBaseDn;
  });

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

  // Stable API `code` -> plain message; then known texts; unknown errors keep the raw text.
  function apiErrMsg(err) {
    const ck = codeKey(err?.code);
    if (ck) return t(ck);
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
    const parts = decomposeUrl(data?.url ?? "", !!data?.start_tls);
    host = parts?.host ?? "";
    security = parts?.security ?? "ldaps";
    rawUrl = parts ? "" : String(data.url);
    rawStartTls = parts ? false : !!data?.start_tls;
    skipVerify = !!data?.insecure_skip_verify;
    caPem = data?.ca_pem ?? "";
    bindDn = data?.bind_dn ?? "";
    passwordSet = !!data?.bind_password_set;
    baseDn = data?.base_dn ?? "";
    baseDnAuto = baseDn === "";
    userFilter = data?.user_filter || DEFAULT_FILTER;
    adminGroup = data?.admin_group_dn ?? "";
    viewerGroup = data?.viewer_group_dn ?? "";
    sessionHours = data?.session_hours || 8;
    bindPassword = "";
    savedUrl = String(data?.url ?? "");
    savedBindDn = String(data?.bind_dn ?? "");
    saved = !!data?.url && !!data?.bind_dn && passwordSet;
    if (advancedNonDefault({ userFilter, caPem, skipVerify, sessionHours, rawUrl })) {
      advOpen = true;
    }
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
    pwInvalid = false;
    certHost = "";
    const hours = Number(sessionHours);
    const built = host.trim() !== "" ? buildUrl(host, security) : { url: rawUrl.trim(), start_tls: rawStartTls };
    if (enabled && built.url === "") {
      saveError = t("ldap.requiredFields");
      return;
    }
    if (!Number.isInteger(hours) || hours < 1 || hours > 720) {
      saveError = t("ldap.hoursInvalid");
      advOpen = true;
      return;
    }
    if (passwordRequired({ url: built.url, bindDn, savedUrl, savedBindDn, password: bindPassword })) {
      saveError = t("ldap.err.passwordRequired");
      pwInvalid = true;
      passwordEl?.focus();
      return;
    }
    const gate = downgradeEnabled(enabled, adminGroup, viewerGroup);
    busy = true;
    try {
      apply(
        await apiJSON("/api/settings/ldap", {
          method: "PUT",
          body: {
            enabled: gate.enabled,
            url: built.url,
            start_tls: built.start_tls,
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
      saveNotice = gate.downgraded ? t("ldap.savedDisabled") : t("ldap.saved");
    } catch (err) {
      saveError = apiErrMsg(err);
      if (/^bind_password required/.test(errMsg(err).trim())) {
        pwInvalid = true;
        passwordEl?.focus();
      }
    } finally {
      busy = false;
    }
  }

  async function runTest() {
    if (anyBusy) return;
    testError = "";
    testResult = null;
    certHost = "";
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
      certHost = certHostHint(err, host);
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

  // Group pickers: a debounced search against the saved directory settings.
  const SEARCH_DELAY_MS = 300;
  const blankPicker = () => ({ results: [], truncated: false, open: false, active: -1, state: "idle", error: "" });
  const pickers = $state({ admin: blankPicker(), viewer: blankPicker() });
  const timers = {};
  const aborts = {};

  function groupValue(kind) {
    return kind === "admin" ? adminGroup : viewerGroup;
  }

  function onGroupInput(kind, value) {
    if (kind === "admin") adminGroup = value;
    else viewerGroup = value;
    const p = pickers[kind];
    clearTimeout(timers[kind]);
    aborts[kind]?.abort();
    p.active = -1;
    p.error = "";
    const q = value.trim();
    if (!saved || q.length < MIN_QUERY) {
      p.open = false;
      p.state = "idle";
      return;
    }
    if (queryTooLong(q)) {
      p.open = false;
      p.state = "idle";
      p.error = t("ldap.code.query_too_long");
      return;
    }
    p.state = "searching";
    p.open = true;
    timers[kind] = setTimeout(() => searchGroups(kind, q), SEARCH_DELAY_MS);
  }

  async function searchGroups(kind, q) {
    const p = pickers[kind];
    const ctl = new AbortController();
    aborts[kind] = ctl;
    try {
      const res = await apiJSON("/api/settings/ldap/groups?q=" + encodeURIComponent(q), { signal: ctl.signal });
      p.results = res?.groups ?? [];
      p.truncated = !!res?.truncated;
      p.state = "done";
    } catch (err) {
      if (err?.name === "AbortError") return;
      p.results = [];
      p.state = "error";
      p.error = apiErrMsg(err);
      certHost = certHostHint(err, host);
    }
  }

  function pickGroup(kind, g) {
    if (kind === "admin") adminGroup = g.dn;
    else viewerGroup = g.dn;
    const p = pickers[kind];
    p.open = false;
    p.active = -1;
    p.state = "idle";
  }

  function onGroupKey(kind, ev) {
    const p = pickers[kind];
    if (ev.key === "Escape" && p.open) {
      ev.preventDefault();
      p.open = false;
    } else if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      if (!p.results.length || p.state !== "done") return;
      ev.preventDefault();
      p.open = true;
      const n = p.results.length;
      p.active = ev.key === "ArrowDown" ? (p.active + 1) % n : (p.active - 1 + n) % n;
    } else if (ev.key === "Enter" && p.open && p.active >= 0) {
      ev.preventDefault();
      pickGroup(kind, p.results[p.active]);
    }
  }
</script>

{#snippet groupPicker(kind, label)}
  {@const p = pickers[kind]}
  {@const id = "ldap-group-" + kind}
  <div class="fld wide group-picker">
    <label for={id}>{label}</label>
    <input
      {id}
      role="combobox"
      aria-autocomplete="list"
      aria-expanded={p.open && p.state === "done" && p.results.length > 0}
      aria-controls={id + "-list"}
      aria-activedescendant={p.open && p.active >= 0 ? id + "-opt-" + p.active : undefined}
      aria-describedby={id + "-status"}
      value={groupValue(kind)}
      oninput={(e) => onGroupInput(kind, e.currentTarget.value)}
      onkeydown={(e) => onGroupKey(kind, e)}
      onblur={() => (p.open = false)}
      autocomplete="off"
      spellcheck="false"
      placeholder={groupPlaceholder(kind)}
    />
    <ul class="group-list" id={id + "-list"} role="listbox" aria-label={label} hidden={!(p.open && p.state === "done" && p.results.length)}>
      {#each p.results as g, i (g.dn)}
        <li
          id={id + "-opt-" + i}
          role="option"
          aria-selected={i === p.active}
          class:active={i === p.active}
          onmousedown={(e) => {
            e.preventDefault();
            pickGroup(kind, g);
          }}
        >
          <strong>{g.name}</strong>
          <small>{g.dn}</small>
        </li>
      {/each}
    </ul>
    <small id={id + "-status"} role="status">
      {#if !saved}
        {t("ldap.groupDisabled")}
      {:else if p.state === "searching"}
        {t("ldap.groupSearching")}
      {:else if p.state === "done" && p.results.length}
        {t("ldap.groupResults", { n: p.results.length })}{p.truncated ? ". " + t("ldap.groupTruncated") : ""}
      {:else if p.state === "done"}
        {t("ldap.groupNone")}
      {:else if p.state === "idle"}
        {t("ldap.groupMin")}
      {/if}
    </small>
    {#if p.error}<small class="form-error" role="alert">{p.error}</small>{/if}
  </div>
{/snippet}

<div class="section-head">
  <h2 class="section-title">{t("ldap.title")}</h2>
  {#if !loading && !loadError}
    <span class="smtp-badge" class:on={enabled} role="status">
      {enabled ? t("ldap.enabled") : t("ldap.disabled")}
    </span>
  {/if}
</div>
<section class="panel setting-panel ldap-panel" aria-busy={loading}>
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
      <h3 class="wide ldap-sub">{t("ldap.step1")}</h3>
      <label class="fld">
        <span>{t("ldap.url")}</span>
        <input bind:value={host} autocomplete="off" spellcheck="false" placeholder="dc01.zamorano.local" aria-describedby="ldap-host-hint" />
        <small id="ldap-host-hint">{t("ldap.urlHint")}</small>
        {#if certHost}
          <small class="form-error" role="alert">
            {t("ldap.certFor", { host: certHost, server: host.trim().replace(/:\d+$/, "") })}
            <button
              type="button"
              class="copy-btn"
              onclick={() => {
                host = certHost;
                certHost = "";
              }}>{t("ldap.certUse", { host: certHost })}</button>
          </small>
        {/if}
      </label>
      <label class="fld">
        <span>{t("ldap.security")}</span>
        <select bind:value={security}>
          <option value="ldaps">{t("ldap.sec.ldaps")}</option>
          <option value="starttls">{t("ldap.sec.starttls")}</option>
        </select>
      </label>
      <h3 class="wide ldap-sub">{t("ldap.step2")}</h3>
      <label class="fld">
        <span>{t("ldap.bindDn")}</span>
        <input bind:value={bindDn} autocomplete="off" spellcheck="false" aria-describedby="ldap-bind-hint" />
        <small id="ldap-bind-hint">{t("ldap.bindDnHint")}</small>
      </label>
      <label class="fld">
        <span>{t("ldap.bindPassword")}{#if passwordSet}{" "}<em class="smtp-set">{t("smtp.passwordSet")}</em>{/if}</span>
        <input
          type="password"
          bind:this={passwordEl}
          bind:value={bindPassword}
          aria-invalid={pwInvalid}
          oninput={() => (pwInvalid = false)}
          style:border-color={pwInvalid ? "var(--err, #c0392b)" : undefined}
          autocomplete="new-password"
          placeholder={passwordSet ? t("smtp.passwordKeep") : ""}
        />
      </label>
      <label class="fld wide">
        <span>{t("ldap.baseDn")}{#if baseDnAuto && baseDn}{" "}<em class="smtp-set">{t("ldap.suggested")}</em>{/if}</span>
        <input
          value={baseDn}
          oninput={(e) => {
            baseDn = e.currentTarget.value;
            baseDnAuto = baseDn.trim() === "";
          }}
          autocomplete="off"
          spellcheck="false"
          placeholder="DC=example,DC=com"
        />
      </label>
      <h3 class="wide ldap-sub">{t("ldap.groupsTitle")}</h3>
      <p class="form-hint wide">{t("ldap.groupsHint")}</p>
      {@render groupPicker("admin", t("ldap.adminGroup"))}
      {@render groupPicker("viewer", t("ldap.viewerGroup"))}

      <details class="wide ldap-adv" bind:open={advOpen}>
        <summary>{t("ldap.advanced")}</summary>
        <div class="form-grid">
          {#if rawUrl}
            <label class="fld wide">
              <span>{t("ldap.rawUrl")}</span>
              <input bind:value={rawUrl} autocomplete="off" spellcheck="false" />
            </label>
          {/if}
          <label class="fld">
            <span>{t("ldap.sessionHours")}</span>
            <input type="number" min="1" max="720" step="1" inputmode="numeric" bind:value={sessionHours} />
          </label>
          <label class="fld wide">
            <span>{t("ldap.userFilter")}</span>
            <input bind:value={userFilter} autocomplete="off" spellcheck="false" />
          </label>
          <label class="fld wide">
            <span>{t("ldap.caPem")}</span>
            <textarea bind:value={caPem} spellcheck="false" autocomplete="off" placeholder="-----BEGIN CERTIFICATE-----"></textarea>
          </label>
          <label class="check wide">
            <input type="checkbox" bind:checked={skipVerify} /> {t("ldap.skipVerify")}
          </label>
          {#if skipVerify}
            <p class="ldap-warn wide" role="alert">{t("ldap.skipVerifyWarn")}</p>
          {/if}
        </div>
      </details>
      <h3 class="wide ldap-sub">{t("ldap.step4")}</h3>
      <div class="form-actions wide">
        <button type="submit" class="copy-btn primary" disabled={anyBusy}>
          {busy ? t("server.saving") : t("ldap.save")}
        </button>
      </div>
    </form>
    {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
    {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}

    <h3 class="ldap-sub">{t("ldap.test")}</h3>
    <p class="form-hint">{t("ldap.testGuide")}</p>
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
  .ldap-panel {
    max-width: 760px;
  }
  .ldap-sub {
    margin: 10px 0 2px;
    font-size: 13px;
  }
  .ldap-adv > summary {
    cursor: pointer;
    font-weight: 600;
    margin-bottom: 8px;
  }
  .ldap-adv > summary:focus-visible {
    outline: 2px solid currentColor;
    outline-offset: 2px;
  }
  .group-picker {
    position: relative;
  }
  .group-picker > label {
    font-size: inherit;
  }
  .group-list {
    position: absolute;
    top: 100%;
    left: 0;
    right: 0;
    z-index: 5;
    max-height: 220px;
    overflow-y: auto;
    margin: 2px 0 0;
    padding: 0;
    list-style: none;
    background: var(--panel, Canvas);
    border: 1px solid var(--line-2);
    border-radius: 6px;
  }
  .group-list[hidden] {
    display: none;
  }
  .group-list li {
    display: flex;
    flex-direction: column;
    padding: 6px 10px;
    cursor: pointer;
  }
  .group-list li:hover,
  .group-list li.active {
    background: var(--line-2);
  }
</style>
