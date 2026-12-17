<script>
  import { fmtExact, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");

  let { rows, loading, now, onUpdate, onRevoke, onCerts } = $props();

  const skeletonRows = Array.from({ length: 5 });
</script>

<div class="table-wrap">
  <table class="deck agents-deck" aria-busy={loading}>
    <caption class="sr-only">{t("agents.caption")}</caption>
    <thead>
      <tr>
        <th>{t("agents.thAgent")}</th>
        <th>{t("agents.thInstance")}</th>
        <th>{t("agents.thStatus")}</th>
        <th>{t("agents.thLastSeen")}</th>
        <th>{t("agents.thVersion")}</th>
        <th>{t("agents.thState")}</th>
        <th class="col-actions">{t("agents.thActions")}</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 7 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="7">
            <p>{t("agents.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if rows.length === 0}
        <tr class="empty-row">
          <td colspan="7">
            <p>{t("agents.none")}</p>
            <p>{t("agents.noneHint")}</p>
          </td>
        </tr>
      {:else}
        {#each rows as agent (agent.id)}
          <tr>
            <td class="c-action">{agent.id}</td>
            <td class="c-dim">{agent.instance_id || "—"}</td>
            <td>
              <span class={"status " + (agent.online ? "online" : "offline")}>
                <span class="dot" aria-hidden="true"></span>
                {agent.online ? t("status.online") : t("status.offline")}
              </span>
              {#if agent.revoked}
                <span class="revoked-badge">{t("certs.revoked")}</span>
                <time class="c-faint" datetime={agent.revoked_at} title={fmtExact(agent.revoked_at)}>{fmtExact(agent.revoked_at)}</time>
              {/if}
            </td>
            <td>
              {#if agent.last_seen_at}
                <time datetime={agent.last_seen_at} title={fmtExact(agent.last_seen_at)}>
                  {fmtRelative(agent.last_seen_at, now)}
                </time>
              {:else}
                <span class="c-faint">{t("agents.never")}</span>
              {/if}
            </td>
            <td>
              <span class="agent-version">
                <span class="c-dim">{agent.version ? "v" + agent.version : "—"}</span>
                {#if agent.update_available}
                  <span class="update-badge">
                    {agent.latest_version ? t("agents.updateTo", { version: agent.latest_version }) : t("agents.updateAvailable")}
                  </span>
                {/if}
              </span>
            </td>
            <td class="c-dim">{agent.status || "—"}</td>
            <td class="col-actions">
              <span class="row-actions">
                {#if agent.update_available}
                  <button
                    type="button"
                    class="copy-btn"
                    disabled={ro}
                    title={ro ? t("auth.needsAdmin") : t("agents.updateTitle", { id: agent.instance_id || agent.id })}
                    onclick={() => onUpdate?.(agent)}
                  >
                    {t("agents.update")}
                  </button>
                {:else}
                  <span class="c-faint">—</span>
                {/if}
                {#if agent.instance_id}
                  <button
                    type="button"
                    class="copy-btn"
                    disabled={ro}
                    title={ro ? t("auth.needsAdmin") : t("certs.listTitle", { id: agent.instance_id })}
                    onclick={() => onCerts?.(agent)}
                  >
                    {t("certs.list")}
                  </button>
                  <button
                    type="button"
                    class="copy-btn danger"
                    disabled={ro}
                    title={ro ? t("auth.needsAdmin") : t("certs.revokeRowTitle", { id: agent.instance_id })}
                    onclick={() => onRevoke?.(agent)}
                  >
                    {t("certs.revoke")}
                  </button>
                {/if}
              </span>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</div>
