<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtDateTime, fmtExact } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    AUDIT_DEFAULT_LIMIT,
    auditCursor,
    buildAuditPath,
    mapAuditPage,
  } from "./security.js";

  // Settings → Security → Admin audit trail: administrator mutations recorded
  // by the control plane, newest first, with a before_id cursor for paging.
  let { refreshToken = 0 } = $props();

  let loaded = $state(false);
  let loadError = $state("");
  let forbidden = $state(false);
  let entries = $state([]);
  let hasMore = $state(false);
  let loading = $state(false);
  let loadingMore = $state(false);

  let viewer = $derived(isViewer());
  let rows = $derived(mapAuditPage({ entries, has_more: hasMore }).entries);
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadAudit(mode = "reset") {
    if (viewer) return;
    if (mode === "more" && (loadingMore || loading || !hasMore)) return;
    if (mode === "more") loadingMore = true;
    else loading = true;
    loadError = "";
    try {
      const before = mode === "more" ? auditCursor(mapAuditPage({ entries }).entries) : null;
      const data = await apiJSON(buildAuditPath({ limit: AUDIT_DEFAULT_LIMIT, before_id: before }));
      const page = mapAuditPage(data);
      entries = mode === "more" ? [...entries, ...page.entries] : page.entries;
      hasMore = page.has_more;
      loaded = true;
    } catch (err) {
      if (err?.status === 403) {
        forbidden = true;
        return;
      }
      loadError = t("security.audit.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
      loadingMore = false;
    }
  }

  function refresh() {
    return loadAudit("reset");
  }

  function loadMore() {
    return loadAudit("more");
  }

  onMount(() => {
    if (!viewer) loadAudit();
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        if (!viewer) loadAudit();
      });
    }
  });
</script>

<div class="section-head">
  <h2 class="section-title">{t("security.audit.title")}</h2>
</div>
<section
  class="panel setting-panel security-panel"
  aria-busy={!loaded && !loadError && !viewer && !forbidden}
>
  <p class="form-hint">{t("security.audit.intro")}</p>
  {#if viewer || forbidden}
    <p class="form-hint" role="status">{t("auth.needsAdmin")}</p>
  {:else}
    <div class="section-head">
      <button type="button" class="copy-btn" onclick={refresh} disabled={loading || loadingMore}>
        ↻ {t("security.refresh")}
      </button>
    </div>
    {#if loadError}
      <div class="error-banner" role="alert">
        <span>{loadError}</span>
        <button type="button" class="copy-btn" onclick={refresh}>{t("common.retry")}</button>
      </div>
    {/if}
    {#if !loaded && !loadError}
      <p class="c-faint" role="status">{t("common.loading")}</p>
    {:else if loaded && rows.length === 0}
      <p class="c-faint">{t("security.audit.empty")}</p>
    {:else if rows.length > 0}
      <div class="table-wrap">
        <table class="deck security-deck" aria-busy={loading || loadingMore}>
          <caption class="sr-only">{t("security.audit.caption")}</caption>
          <thead>
            <tr>
              <th scope="col">{t("security.audit.thTime")}</th>
              <th scope="col">{t("security.audit.thActor")}</th>
              <th scope="col">{t("security.audit.thMethod")}</th>
              <th scope="col">{t("security.audit.thPath")}</th>
              <th scope="col">{t("security.audit.thStatus")}</th>
            </tr>
          </thead>
          <tbody>
            {#each rows as row, index ("audit-" + row.id + "-" + index)}
              <tr>
                <td>
                  {#if row.at}
                    <time datetime={row.at} title={fmtExact(row.at)}>{fmtDateTime(row.at)}</time>
                  {:else}—{/if}
                </td>
                <td>{row.actor || "—"}</td>
                <td class="mono">{row.method || "—"}</td>
                <td class="security-path">{row.path || "—"}</td>
                <td>{row.status || "—"}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if hasMore}
        <div class="form-actions">
          <button type="button" class="copy-btn" onclick={loadMore} disabled={loadingMore || loading}>
            {loadingMore ? t("security.audit.loadingMore") : t("security.audit.loadMore")}
          </button>
        </div>
      {:else}
        <p class="form-hint">{t("security.audit.end")}</p>
      {/if}
    {/if}
  {/if}
</section>
