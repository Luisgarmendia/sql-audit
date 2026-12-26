<script>
  import { fmtDateTime, fmtExact, fmtIso, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";
  import { fmtBytes } from "./format.js";
  import { filterAgentsByInstance, followedCoverage, healthStatus, reasonDescriptor, reasonSeverity, readingModeLabel, readingModeSeverity } from "./agentHealth.js";
  import AgentActions from "./AgentActions.svelte";
  import { updateBlockedKey } from "./agentOrders.js";
  import HealthChip from "./HealthChip.svelte";

  let ro = $derived(auth.role === "viewer");

  let { rows, loading, now, onUpdate, onRevoke, onCerts, onIntegrity, instanceFilter = "", onClearFilter, refreshToken = 0 } = $props();

  let shown = $derived(filterAgentsByInstance(rows, instanceFilter));
  let expanded = $state({});

  function toggleExpanded(id) {
    expanded = { ...expanded, [id]: !expanded[id] };
  }

  function reasonText(reason, audits) {
    const d = reasonDescriptor(reason, audits);
    if (d.key === null) return d.text;
    const title = t(d.key, { ...d.vars, size: d.bytes === null ? "" : fmtBytes(d.bytes) });
    return d.detail ? title + ": " + d.detail : title;
  }

  // Localized reading mode label, or the raw value for an unknown one.
  function readingModeText(mode) {
    const key = readingModeLabel(mode);
    return key ? t(key) : mode || "—";
  }

  const SEV_GLYPH = { critical: "■", warn: "▲", unknown: "○", info: "ℹ" };
  const sevText = (code) => t("health.status." + reasonSeverity(code));

  // Followed-table coverage filters, per agent.
  let covFilter = $state({});
  let covQuery = $state({});
  const COV_FILTERS = ["all", "uncovered", "covered"];

  function lagText(seconds) {
    return typeof seconds === "number"
      ? t("health.audit.minutes", { minutes: Math.round(seconds / 60) })
      : t("health.audit.unmeasured");
  }

  const skeletonRows = Array.from({ length: 5 });
</script>

{#if instanceFilter}
  <p class="agents-filter" role="status">
    {t("health.filteredBy", { id: instanceFilter })}
    <button type="button" class="copy-btn" onclick={() => onClearFilter?.()}>{t("health.clearFilter")}</button>
  </p>
{/if}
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
        <th>{t("health.column")}</th>
        <th>{t("agents.thState")}</th>
        <th class="col-actions">{t("agents.thActions")}</th>
      </tr>
    </thead>
    <tbody>
      {#if rows === null && loading}
        {#each skeletonRows as _, index (index)}
          <tr class="skeleton-row" aria-hidden="true">
            {#each Array.from({ length: 8 }) as _, cell (cell)}
              <td><span class="skeleton-bar short"></span></td>
            {/each}
          </tr>
        {/each}
      {:else if rows === null}
        <tr class="empty-row">
          <td colspan="8">
            <p>{t("agents.unable")}</p>
            <p>{t("common.retryHint")}</p>
          </td>
        </tr>
      {:else if shown.length === 0}
        <tr class="empty-row">
          <td colspan="8">
            <p>{t("agents.none")}</p>
            <p>{t("agents.noneHint")}</p>
          </td>
        </tr>
      {:else}
        {#each shown as agent (agent.id)}
          {@const hs = healthStatus(agent)}
          {@const audits = Array.isArray(agent.health?.audits) ? agent.health.audits : []}
          {@const reasons = Array.isArray(agent.health?.reasons) ? agent.health.reasons : []}
          {@const showReadingMode = audits.some((audit) => typeof audit?.reading_mode === "string" && audit.reading_mode !== "")}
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
                <time class="c-faint" datetime={agent.revoked_at} title={fmtExact(agent.revoked_at)}>{fmtDateTime(agent.revoked_at, fmtIso)}</time>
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
            <td>
              <HealthChip status={hs} />
              <button
                type="button"
                class="copy-btn health-toggle"
                aria-expanded={Boolean(expanded[agent.id])}
                aria-controls={"health-" + agent.id}
                onclick={() => toggleExpanded(agent.id)}
              >{expanded[agent.id] ? t("health.hide") : t("health.details")}</button>
              {#if agent.instance_id}
                <button
                  type="button"
                  class="copy-btn health-toggle"
                  title={t("integrity.openTitle", { id: agent.instance_id })}
                  onclick={() => onIntegrity?.(agent)}
                >{t("integrity.open")}</button>
              {/if}
              {#if reasons.length > 0}
                <span class="c-faint health-main">{reasonText(reasons[0], audits)}</span>
              {/if}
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
          {#if agent.update_blocked}
            <tr class="update-blocked">
              <td colspan="8"><p>▲ {t(updateBlockedKey(agent.update_blocked), { reason: agent.update_blocked })}</p></td>
            </tr>
          {/if}
          <AgentActions {agent} {refreshToken} />
          {#if expanded[agent.id]}
            <tr class="health-detail" id={"health-" + agent.id}>
              <td colspan="8">
                <p>
                  <b>{t("health.reportedAt")}:</b>
                  {#if agent.health?.reported_at}
                    <time datetime={agent.health.reported_at} title={fmtExact(agent.health.reported_at)}>{fmtRelative(agent.health.reported_at, now)}</time>
                  {:else}
                    {t("health.neverReported")}
                  {/if}
                </p>
                {#if reasons.length > 0}
                  <p><b>{t("health.reasons")}:</b></p>
                  <ul>
                    {#each reasons as reason, index (index)}
                      <li class={"reason-" + reasonSeverity(reason.code)}>
                        <span class="sr-only">{t("health.reasonSeverity")}: {sevText(reason.code)}.</span>
                        <span aria-hidden="true">{SEV_GLYPH[reasonSeverity(reason.code)]}</span>
                        {reasonText(reason, audits)}{reason.path ? " · " + reason.path : ""}
                      </li>
                    {/each}
                  </ul>
                {/if}
                {#if followedCoverage(agent.health).available}
                  {@const cov = followedCoverage(agent.health, { filter: covFilter[agent.id] || "all", query: covQuery[agent.id] || "" })}
                  <p>
                    <b>{t("health.coverage.title")}:</b>
                    <span class="c-faint">{t("health.coverage.summary", { covered: cov.covered, total: cov.total })}</span>
                  </p>
                  <div class="cov-tools">
                    <select
                      aria-label={t("health.coverage.filterAria")}
                      value={covFilter[agent.id] || "all"}
                      onchange={(e) => (covFilter = { ...covFilter, [agent.id]: e.currentTarget.value })}
                    >
                      {#each COV_FILTERS as f (f)}
                        <option value={f}>{t("health.coverage." + f)}</option>
                      {/each}
                    </select>
                    <input
                      type="search"
                      aria-label={t("health.coverage.searchAria")}
                      placeholder={t("health.coverage.searchPlaceholder")}
                      value={covQuery[agent.id] || ""}
                      oninput={(e) => (covQuery = { ...covQuery, [agent.id]: e.currentTarget.value })}
                    />
                  </div>
                  {#if cov.rows.length === 0}
                    <p class="c-faint" role="status">{t("health.coverage.none")}</p>
                  {:else}
                    <table class="deck health-audits">
                      <caption class="sr-only">{t("health.coverage.caption")}</caption>
                      <thead>
                        <tr>
                          <th scope="col">{t("health.coverage.thTable")}</th>
                          <th scope="col">{t("health.coverage.thState")}</th>
                        </tr>
                      </thead>
                      <tbody>
                        {#each cov.rows as row (row.name)}
                          <tr>
                            <td class="mono">{row.name}</td>
                            <td class={row.covered ? "cov-yes" : "cov-no"}>
                              <span aria-hidden="true">{row.covered ? "●" : "▲"}</span>
                              {row.covered ? t("health.coverage.covered") : t("health.coverage.uncovered")}
                            </td>
                          </tr>
                        {/each}
                      </tbody>
                    </table>
                  {/if}
                {/if}
                <p><b>{t("health.audits")}:</b></p>
                {#if audits.length === 0}
                  <p class="c-faint">{t("health.noAudits")}</p>
                {:else}
                  <table class="deck health-audits">
                    <thead>
                      <tr>
                        <th>{t("health.audit.path")}</th>
                        <th>{t("health.audit.name")}</th>
                        <th>{t("health.audit.enabled")}</th>
                        <th>{t("health.audit.status")}</th>
                        <th>{t("health.audit.lag")}</th>
                        <th>{t("health.audit.disk")}</th>
                        {#if showReadingMode}
                          <th>{t("health.readingMode.label")}</th>
                        {/if}
                        <th>{t("health.audit.lastError")}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {#each audits as audit, index (index)}
                        <tr>
                          <td class="mono">{audit.path || "—"}</td>
                          <td>{audit.audit_name || "—"}</td>
                          <td>{audit.enabled === true ? t("health.audit.yes") : audit.enabled === false ? t("health.audit.no") : t("health.audit.unmeasured")}</td>
                          <td>{audit.status_desc || t("health.audit.unmeasured")}</td>
                          <td>{lagText(audit.lag_seconds)}</td>
                          <td>{typeof audit.disk_free_bytes === "number" ? fmtBytes(audit.disk_free_bytes) : t("health.audit.unmeasured")}</td>
                          {#if showReadingMode}
                            <td class={"reading-mode rm-" + readingModeSeverity(audit.reading_mode)}>
                              {readingModeText(audit.reading_mode)}
                            </td>
                          {/if}
                          <td>{audit.last_error ? (audit.last_error.code ? audit.last_error.code + ": " : "") + (audit.last_error.message || "") : t("health.audit.unmeasured")}</td>
                        </tr>
                        {#if typeof audit.notice === "string" && audit.notice.trim() !== ""}
                          <tr class="audit-notice">
                            <td colspan={showReadingMode ? 8 : 7}>
                              <b>{t("health.notice")}:</b> {audit.notice.trim()}
                            </td>
                          </tr>
                        {/if}
                      {/each}
                    </tbody>
                  </table>
                {/if}
              </td>
            </tr>
          {/if}
        {/each}
      {/if}
    </tbody>
  </table>
</div>

<style>
  .agents-filter {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 0 6px;
    font-size: 11px;
  }
  .update-blocked p {
    max-width: min(760px, 90vw);
    margin: 0;
    font-size: 11px;
    white-space: normal;
    color: var(--warn);
  }
  .health-toggle {
    margin-left: 6px;
  }
  .health-main {
    display: block;
    font-size: 10.5px;
  }
  .health-detail td {
    background: var(--bg-3);
    font-size: 11px;
  }
  .health-detail p {
    margin: 2px 0;
  }
  .reason-critical {
    color: var(--fail);
  }
  .reason-warn {
    color: var(--warn);
  }
  .rm-warn {
    color: var(--warn);
  }
  .cov-tools {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 4px 0;
  }
  .cov-yes {
    color: var(--ok);
  }
  .cov-no {
    color: var(--warn);
  }
  .health-detail ul {
    margin: 2px 0 6px;
    padding-left: 18px;
  }
</style>
