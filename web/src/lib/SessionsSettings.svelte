<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtDateTime, fmtExact } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    mapSessions,
    sessionLabel,
    sessionPath,
    sessionRoleKey,
    sessionsPath,
  } from "./security.js";

  // Settings → Security → Active sessions: list directory (LDAP) sessions and
  // revoke one, including the current session after an explicit confirmation.
  let { refreshToken = 0 } = $props();

  let loaded = $state(false);
  let loadError = $state("");
  let forbidden = $state(false);
  let sessions = $state(null);
  let loading = $state(false);
  let busy = $state("");
  let actionError = $state("");
  let notice = $state("");
  let confirmKey = $state("");

  let viewer = $derived(isViewer());
  let rows = $derived(mapSessions(sessions));
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadSessions() {
    if (viewer) return;
    loading = true;
    loadError = "";
    try {
      sessions = await apiJSON(sessionsPath());
      loaded = true;
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      loadError = t("security.sessions.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    if (!viewer) loadSessions();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (!viewer) loadSessions();
      });
    }
  });

  async function revokeSession(id) {
    if (viewer || busy) return;
    actionError = "";
    notice = "";
    const target = mapSessions(sessions).find((row) => row.id === id);
    const label = target ? sessionLabel(target) : id;
    busy = "revoke:" + id;
    try {
      await apiJSON(sessionPath(id), { method: "DELETE" });
      notice = t("security.sessions.revoked", { name: label });
      confirmKey = "";
      await loadSessions();
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      const msg = err?.status === 404 ? t("security.sessions.notFound") : errMsg(err);
      actionError = t("security.sessions.revokeFailed") + ": " + msg;
    } finally {
      busy = "";
    }
  }

  function askConfirm(id) {
    confirmKey = "revoke:" + id;
  }

  function cancelConfirm() {
    confirmKey = "";
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("security.sessions.title")}</h2>
</div>
<section
  class="panel setting-panel security-panel"
  aria-busy={!loaded && !loadError && !viewer && !forbidden}
>
  <p class="form-hint">{t("security.sessions.intro")}</p>
  {#if viewer || forbidden}
    <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
  {:else}
    <div class="section-head">
      <button type="button" class="copy-btn" onclick={loadSessions} disabled={loading}>
        ↻ {t("security.refresh")}
      </button>
    </div>
    {#if actionError}<p class="form-error" role="alert">{actionError}</p>{/if}
    {#if notice}<p class="form-ok" role="status">{notice}</p>{/if}
    {#if loadError}
      <div class="error-banner" role="alert">
        <span>{loadError}</span>
        <button type="button" class="copy-btn" onclick={loadSessions}>{t("common.retry")}</button>
      </div>
    {:else if !loaded}
      <p class="c-faint" role="status">{t("common.loading")}</p>
    {:else if rows.length === 0}
      <p class="c-faint">{t("security.sessions.empty")}</p>
    {:else}
      <div class="table-wrap">
        <table class="deck security-deck" aria-busy={loading}>
          <caption class="sr-only">{t("security.sessions.caption")}</caption>
          <thead>
            <tr>
              <th scope="col">{t("security.sessions.thUser")}</th>
              <th scope="col">{t("security.sessions.thRole")}</th>
              <th scope="col">{t("security.sessions.thCreated")}</th>
              <th scope="col">{t("security.sessions.thExpires")}</th>
              <th scope="col">{t("security.sessions.thLastSeen")}</th>
              <th scope="col">{t("security.sessions.thActions")}</th>
            </tr>
          </thead>
          <tbody>
            {#each rows as row (row.id)}
              <tr>
                <td>
                  <span class="security-user">{sessionLabel(row)}</span>
                  {#if row.display_name && row.display_name !== row.username}
                    <span class="c-faint mono">· {row.username}</span>
                  {/if}
                  {#if row.current}
                    <span class="security-badge state-active">{t("security.sessions.current")}</span>
                  {/if}
                </td>
                <td>
                  <span class="security-badge">{t(sessionRoleKey(row.role))}</span>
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
                  {#if row.last_seen_at}
                    <time datetime={row.last_seen_at} title={fmtExact(row.last_seen_at)}
                      >{fmtDateTime(row.last_seen_at)}</time
                    >
                  {:else}
                    <span class="c-faint">{t("security.sessions.never")}</span>
                  {/if}
                </td>
                <td class="security-actions">
                  {#if confirmKey === "revoke:" + row.id}
                    <span class="security-confirm">
                      {t("security.sessions.confirmRevoke", { name: sessionLabel(row) })}
                    </span>
                    {#if row.current}
                      <span class="security-confirm">
                        {t("security.sessions.confirmCurrent", { name: sessionLabel(row) })}
                      </span>
                    {/if}
                    <button
                      type="button"
                      class="copy-btn danger"
                      disabled={busy === "revoke:" + row.id}
                      onclick={() => revokeSession(row.id)}
                    >{t("common.confirm")}</button>
                    <button type="button" class="copy-btn" onclick={cancelConfirm}>
                      {t("common.cancel")}
                    </button>
                  {:else}
                    <button
                      type="button"
                      class="copy-btn danger"
                      disabled={busy === "revoke:" + row.id}
                      onclick={() => askConfirm(row.id)}
                    >{t("security.sessions.revoke")}</button>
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
