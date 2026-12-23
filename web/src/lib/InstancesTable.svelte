<script>
  import { categoryLabel } from "./constants.js";
  import { fmtDateTime, fmtExact, fmtIso, fmtNumber, fmtRelative, isOnline } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");

  let {
    rows,
    loading,
    now,
    agents = null,
    selectedId = null,
    onDrill,
    onPrepare,
    onSelect,
    onEdit,
    onScripts,
    onRevoke,
    onCerts,
  } = $props();

  const skeletonRows = Array.from({ length: 6 });

  let agentVersions = $derived.by(() => {
    const versions = new Map();
    for (const agent of agents || []) {
      if (agent?.instance_id && agent.version) versions.set(agent.instance_id, agent.version);
    }
    return versions;
  });

  function agentVersion(row) {
    return row.agent_version || agentVersions.get(row.id) || "";
  }

  function rowKeydown(event, action) {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      action();
    }
  }

  function hostLabel(row) {
    if (!row.host) return "—";
    return row.port ? row.host + ":" + row.port : row.host;
  }
</script>

<div class="table-wrap">
  <table class="deck instances-deck" aria-busy={loading}>
    <caption class="sr-only">
      {t("instances.caption")}
    </caption>
    <thead>
      <tr>
        <th>{t("instances.thInstance")}</th>
        <th>{t("instances.thName")}</th>
        <th>{t("instances.thEngine")}</th>
        <th>{t("instances.thHost")}</th>
        <th>{t("instances.thEnvironment")}</th>
        <th>{t("instances.thCategories")}</th>
        <th class="num">{t("instances.thEvents")}</th>
        <th>{t("instances.thLastEvent")}</th>
        <th>{t("instances.thAgent")}</th>
        <th class="col-actions"><span class="sr-only">{t("instances.thActions")}</span></th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 10 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="10">
            <p>{t("instances.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="10">
            <p>{t("instances.none")}</p>
            <p>{t("instances.noneHint")}</p>
          </td>
        </tr>
      {:else}
        {#each rows as row (row.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr
            class="clickable"
            class:is-selected={selectedId === row.id}
            tabindex="0"
            title={t("instances.openAuditFor", { id: row.id })}
            onfocus={() => onSelect?.(row.id)}
            onclick={() => {
              onSelect?.(row.id);
              onDrill(row.id, "");
            }}
            onkeydown={(event) =>
              rowKeydown(event, () => {
                onSelect?.(row.id);
                onDrill(row.id, "");
              })}
          >
            <td class="c-action">{row.id}</td>
            <td class="c-dim">{row.name || "—"}</td>
            <td class="c-dim">{row.engine || "—"}</td>
            <td class="c-dim">
              {hostLabel(row)}
              {#if row.sql_auth || row.audit_path}
                <div class="c-faint inst-meta" title={row.audit_path || ""}>
                  {#if row.sql_auth}{row.sql_auth === "sql" ? t("instances.sqlLogin") : t("instances.windowsAuth")}{/if}{#if row.sql_auth && row.audit_path} · {/if}{#if row.audit_path}{row.audit_path}{/if}
                </div>
              {/if}
            </td>
            <td class="c-dim">{row.environment || "—"}</td>
            <td>
              {#if row.categories && row.categories.length > 0}
                <span class="category-list">
                  {#each row.categories as category (category)}
                    <span class={"cat-tag cat-" + category}>{categoryLabel(category)}</span>
                  {/each}
                </span>
              {:else}
                <span class="c-faint">—</span>
              {/if}
            </td>
            <td class="num c-faint">{fmtNumber(row.event_count || 0)}</td>
            <td>
              {#if row.last_event_at}
                <time datetime={row.last_event_at} title={fmtExact(row.last_event_at)}>
                  {fmtRelative(row.last_event_at, now)}
                </time>
              {:else}
                <span class="c-faint">—</span>
              {/if}
            </td>
            <td>
              {#if row.agent_last_seen_at}
                <span class={"status " + (isOnline(row.agent_last_seen_at, now) ? "online" : "offline")}>
                  <span class="dot" aria-hidden="true"></span>
                  {isOnline(row.agent_last_seen_at, now) ? t("status.online") : t("status.offline")}
                </span>
                <span class="c-faint" title={fmtExact(row.agent_last_seen_at)}> · {fmtRelative(row.agent_last_seen_at, now)}</span>
                {#if agentVersion(row)}
                  <span class="c-dim"> · v{agentVersion(row)}</span>
                {/if}
              {:else}
                <span class="c-faint">{t("instances.noAgent")}</span>
                {#if agentVersion(row)}
                  <span class="c-dim"> · v{agentVersion(row)}</span>
                {/if}
              {/if}
              {#if row.revoked}
                <span class="revoked-badge">{t("certs.revoked")}</span>
                <time class="c-faint" datetime={row.revoked_at} title={fmtExact(row.revoked_at)}>{fmtDateTime(row.revoked_at, fmtIso)}</time>
              {/if}
            </td>
            <td class="col-actions">
              <span class="row-actions">
                <button
                  type="button"
                  class="copy-btn"
                  disabled={ro}
                  title={ro ? t("auth.needsAdmin") : t("instances.editTitle", { id: row.id })}
                  onclick={(event) => {
                    event.stopPropagation();
                    onSelect?.(row.id);
                    onEdit?.(row);
                  }}
                >
                  {t("instances.edit")}
                </button>
                <button
                  type="button"
                  class="copy-btn"
                  disabled={ro}
                  title={ro ? t("auth.needsAdmin") : t("instances.prepareTitle", { id: row.id })}
                  onclick={(event) => {
                    event.stopPropagation();
                    onPrepare?.(row);
                  }}
                >
                  {t("instances.prepareAgent")}
                </button>
                <button
                  type="button"
                  class="copy-btn"
                  title={t("instances.scriptsTitle", { id: row.id })}
                  onclick={(event) => {
                    event.stopPropagation();
                    onSelect?.(row.id);
                    onScripts?.(row);
                  }}
                >
                  {t("instances.scripts")}
                </button>
                <button
                  type="button"
                  class="copy-btn"
                  disabled={ro}
                  title={ro ? t("auth.needsAdmin") : t("certs.listTitle", { id: row.id })}
                  onclick={(event) => {
                    event.stopPropagation();
                    onSelect?.(row.id);
                    onCerts?.(row);
                  }}
                >
                  {t("certs.list")}
                </button>
                <button
                  type="button"
                  class="copy-btn danger"
                  disabled={ro}
                  title={ro ? t("auth.needsAdmin") : t("certs.revokeRowTitle", { id: row.id })}
                  onclick={(event) => {
                    event.stopPropagation();
                    onSelect?.(row.id);
                    onRevoke?.(row);
                  }}
                >
                  {t("certs.revoke")}
                </button>
              </span>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
