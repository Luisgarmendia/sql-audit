<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtDateTime, fmtExact, inputToISO } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    TOKEN_NAME_MAX,
    TOKEN_SCOPES,
    mapTokenRows,
    scopeLabelKey,
    tokenPath,
    tokenRotatePath,
    tokensPath,
    validateTokenForm,
  } from "./security.js";

  // Settings → Security → API tokens: list, create (showing the secret once),
  // rotate and revoke. Only administrators see or manage tokens.
  let { refreshToken = 0 } = $props();

  let loaded = $state(false);
  let loadError = $state("");
  let forbidden = $state(false);
  let tokens = $state(null);
  let loading = $state(false);
  let name = $state("");
  let scope = $state("read");
  let expiryMode = $state("never");
  let expiresDays = $state("");
  let expiresAt = $state("");
  let errors = $state({});
  let busy = $state("");
  let actionError = $state("");
  let notice = $state("");
  let secret = $state("");
  let copied = $state("");
  let confirmKey = $state("");

  let viewer = $derived(isViewer());
  let rows = $derived(mapTokenRows(tokens));
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadTokens() {
    if (viewer) return;
    loading = true;
    loadError = "";
    try {
      tokens = await apiJSON(tokensPath());
      loaded = true;
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      loadError = t("security.tokens.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    if (!viewer) loadTokens();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (!viewer) loadTokens();
      });
    }
  });

  async function createToken(event) {
    event?.preventDefault?.();
    if (viewer || busy) return;
    actionError = "";
    notice = "";
    const expiryDate = expiryMode === "date" && expiresAt ? inputToISO(expiresAt) : "";
    const check = validateTokenForm(
      {
        name,
        scope,
        expiry_mode: expiryMode,
        expires_days: expiresDays,
        expires_at: expiryDate,
      },
      Date.now(),
    );
    errors = check.errors;
    if (!check.ok) return;
    busy = "create";
    try {
      const res = await apiJSON(tokensPath(), { method: "POST", body: check.payload });
      secret = res?.secret || "";
      copied = "";
      notice = t("security.tokens.created", { name: check.payload.name });
      name = "";
      expiryMode = "never";
      expiresDays = "";
      expiresAt = "";
      await loadTokens();
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      actionError = t("security.tokens.createFailed") + ": " + errMsg(err);
    } finally {
      busy = "";
    }
  }

  function rowName(id) {
    const row = mapTokenRows(tokens).find((item) => item.id === id);
    return row ? row.name || id : id;
  }

  async function rotateToken(id) {
    if (viewer || busy) return;
    actionError = "";
    notice = "";
    const label = rowName(id);
    busy = "rotate:" + id;
    try {
      const res = await apiJSON(tokenRotatePath(id), { method: "POST" });
      secret = res?.secret || "";
      copied = "";
      notice = t("security.tokens.rotated", { name: label });
      confirmKey = "";
      await loadTokens();
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      const msg = err?.status === 409 ? t("security.tokens.rotateConflict") : errMsg(err);
      actionError = t("security.tokens.rotateFailed") + ": " + msg;
    } finally {
      busy = "";
    }
  }

  async function revokeToken(id) {
    if (viewer || busy) return;
    actionError = "";
    notice = "";
    const label = rowName(id);
    busy = "revoke:" + id;
    try {
      await apiJSON(tokenPath(id), { method: "DELETE" });
      notice = t("security.tokens.revokedNotice", { name: label });
      confirmKey = "";
      await loadTokens();
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      actionError = t("security.tokens.revokeFailed") + ": " + errMsg(err);
    } finally {
      busy = "";
    }
  }

  async function copySecret() {
    if (!secret) return;
    try {
      await navigator.clipboard.writeText(secret);
      copied = "ok";
    } catch {
      copied = "fail";
    }
  }

  function dismissSecret() {
    secret = "";
    copied = "";
  }

  function askConfirm(key) {
    confirmKey = key;
  }

  function cancelConfirm() {
    confirmKey = "";
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("security.tokens.title")}</h2>
</div>
<section
  class="panel setting-panel security-panel"
  aria-busy={!loaded && !loadError && !viewer && !forbidden}
>
  <p class="form-hint">{t("security.tokens.intro")}</p>
  {#if viewer || forbidden}
    <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
  {:else}
    {#if secret}
      <div class="security-secret" role="alert">
        <p class="security-secret-title">{t("security.secret.title")}</p>
        <code class="security-secret-value">{secret}</code>
        <p class="form-hint">{t("security.secret.warning")}</p>
        <div class="form-actions">
          <button type="button" class="copy-btn primary" onclick={copySecret}>
            {copied === "ok"
              ? t("common.copied")
              : copied === "fail"
                ? t("common.copyFailed")
                : t("security.secret.copy")}
          </button>
          <button type="button" class="copy-btn" onclick={dismissSecret}>
            {t("security.secret.dismiss")}
          </button>
        </div>
      </div>
    {/if}

    <form class="form-grid" onsubmit={createToken} novalidate>
      <label class="fld">
        <span>{t("security.tokens.fName")}</span>
        <input
          type="text"
          bind:value={name}
          autocomplete="off"
          spellcheck="false"
          placeholder={t("security.tokens.namePlaceholder")}
          aria-invalid={errors.name ? "true" : undefined}
          aria-describedby={"token-name-help" + (errors.name ? " token-name-err" : "")}
        />
        <small id="token-name-help">{t("security.tokens.fNameHelp")}</small>
        {#if errors.name}
          <em id="token-name-err" class="fld-err" role="alert">
            {t(errors.name, { max: TOKEN_NAME_MAX })}
          </em>
        {/if}
      </label>
      <label class="fld">
        <span>{t("security.tokens.fScope")}</span>
        <select bind:value={scope} aria-invalid={errors.scope ? "true" : undefined}>
          {#each TOKEN_SCOPES as item (item)}
            <option value={item}>{t(scopeLabelKey(item))}</option>
          {/each}
        </select>
        {#if errors.scope}<em class="fld-err" role="alert">{t(errors.scope)}</em>{/if}
      </label>
      <label class="fld">
        <span>{t("security.tokens.fExpiry")}</span>
        <select bind:value={expiryMode}>
          <option value="never">{t("security.tokens.expiry.never")}</option>
          <option value="days">{t("security.tokens.expiry.days")}</option>
          <option value="date">{t("security.tokens.expiry.date")}</option>
        </select>
      </label>
      {#if expiryMode === "days"}
        <label class="fld">
          <span>{t("security.tokens.fExpiryDays")}</span>
          <input
            type="number"
            min="1"
            max="3650"
            step="1"
            inputmode="numeric"
            bind:value={expiresDays}
            aria-invalid={errors.expires_days ? "true" : undefined}
          />
          {#if errors.expires_days}
            <em class="fld-err" role="alert">{t(errors.expires_days)}</em>
          {/if}
        </label>
      {:else if expiryMode === "date"}
        <label class="fld">
          <span>{t("security.tokens.fExpiryDate")}</span>
          <input
            type="datetime-local"
            bind:value={expiresAt}
            aria-invalid={errors.expires_at ? "true" : undefined}
          />
          {#if errors.expires_at}
            <em class="fld-err" role="alert">{t(errors.expires_at)}</em>
          {/if}
        </label>
      {/if}
      <div class="form-actions">
        <button type="submit" class="copy-btn primary" disabled={busy === "create"}>
          {busy === "create" ? t("security.tokens.creating") : t("security.tokens.create")}
        </button>
      </div>
    </form>
    {#if actionError}<p class="form-error" role="alert">{actionError}</p>{/if}
    {#if notice}<p class="form-ok" role="status">{notice}</p>{/if}

    {#if loadError}
      <div class="error-banner" role="alert">
        <span>{loadError}</span>
        <button type="button" class="copy-btn" onclick={loadTokens}>{t("common.retry")}</button>
      </div>
    {:else if !loaded}
      <p class="c-faint" role="status">{t("common.loading")}</p>
    {:else}
      <div class="section-head">
        <h3 class="section-title">{t("security.tokens.listTitle")}</h3>
        <button type="button" class="copy-btn" onclick={loadTokens} disabled={loading}>
          ↻ {t("security.refresh")}
        </button>
      </div>
      {#if rows.length === 0}
        <p class="c-faint">{t("security.tokens.empty")}</p>
      {:else}
        <div class="table-wrap">
          <table class="deck security-deck" aria-busy={loading}>
            <caption class="sr-only">{t("security.tokens.caption")}</caption>
            <thead>
              <tr>
                <th scope="col">{t("security.tokens.thName")}</th>
                <th scope="col">{t("security.tokens.thScope")}</th>
                <th scope="col">{t("security.tokens.thCreated")}</th>
                <th scope="col">{t("security.tokens.thExpires")}</th>
                <th scope="col">{t("security.tokens.thLastUsed")}</th>
                <th scope="col">{t("security.tokens.thState")}</th>
                <th scope="col">{t("security.tokens.thActions")}</th>
              </tr>
            </thead>
            <tbody>
              {#each rows as row (row.id || row.name)}
                <tr>
                  <td class="mono">{row.name || "—"}</td>
                  <td>
                    <span class={"security-badge scope-" + row.scope}>{t(row.scope_key)}</span>
                  </td>
                  <td>
                    {#if row.created_at}
                      <time datetime={row.created_at} title={fmtExact(row.created_at)}
                        >{fmtDateTime(row.created_at)}</time
                      >
                    {:else}—{/if}
                  </td>
                  <td>
                    {#if row.expires_at}
                      <time datetime={row.expires_at} title={fmtExact(row.expires_at)}
                        >{fmtDateTime(row.expires_at)}</time
                      >
                    {:else}—{/if}
                  </td>
                  <td>
                    {#if row.last_used_at}
                      <time datetime={row.last_used_at} title={fmtExact(row.last_used_at)}
                        >{fmtDateTime(row.last_used_at)}</time
                      >
                    {:else}
                      <span class="c-faint">{t("security.tokens.neverUsed")}</span>
                    {/if}
                  </td>
                  <td>
                    <span class={"security-badge state-" + row.state}>{t(row.state_key)}</span>
                  </td>
                  <td class="security-actions">
                    {#if row.state === "revoked"}
                      <span class="c-faint">—</span>
                    {:else if confirmKey === "rotate:" + row.id}
                      <span class="security-confirm">
                        {t("security.tokens.confirmRotate", { name: row.name })}
                      </span>
                      <button
                        type="button"
                        class="copy-btn primary"
                        disabled={busy === "rotate:" + row.id}
                        onclick={() => rotateToken(row.id)}
                      >{busy === "rotate:" + row.id ? t("security.tokens.creating") : t("common.confirm")}</button>
                      <button type="button" class="copy-btn" onclick={cancelConfirm}>
                        {t("common.cancel")}
                      </button>
                    {:else if confirmKey === "revoke:" + row.id}
                      <span class="security-confirm">
                        {t("security.tokens.confirmRevoke", { name: row.name })}
                      </span>
                      <button
                        type="button"
                        class="copy-btn danger"
                        disabled={busy === "revoke:" + row.id}
                        onclick={() => revokeToken(row.id)}
                      >{t("common.confirm")}</button>
                      <button type="button" class="copy-btn" onclick={cancelConfirm}>
                        {t("common.cancel")}
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="copy-btn"
                        disabled={busy === "rotate:" + row.id || busy === "revoke:" + row.id}
                        onclick={() => askConfirm("rotate:" + row.id)}
                      >{t("security.tokens.rotate")}</button>
                      <button
                        type="button"
                        class="copy-btn danger"
                        disabled={busy === "rotate:" + row.id || busy === "revoke:" + row.id}
                        onclick={() => askConfirm("revoke:" + row.id)}
                      >{t("security.tokens.revoke")}</button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    {/if}
  {/if}
</section>
