<script>
  import { dashboardHealth } from "./agentHealth.js";
  import { fmtBytes, fmtExact, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import HealthChip from "./HealthChip.svelte";

  // Dashboard card "Salud de la auditoría": one row per instance; compact when all is well.
  let { agents = null, instance = "", now, onOpenAgents } = $props();

  let model = $derived(dashboardHealth(agents, instance));

  function reasonText(reason) {
    if (!reason) return "";
    if (reason.key === null) return reason.text;
    const title = t(reason.key, { ...reason.vars, size: reason.bytes === null ? "" : fmtBytes(reason.bytes) });
    return reason.detail ? title + ": " + reason.detail : title;
  }
</script>

<div class="dash-panel health-card">
  <h2 class="dash-title">{t("dashboard.health.title")} <span>{t("dashboard.health.sub")}</span></h2>
  {#if agents === null}
    <p class="dash-none">{t("common.loading")}</p>
  {:else if model.rows.length === 0}
    <p class="dash-none">{t("dashboard.health.none")}</p>
  {:else if model.allOk}
    <p class="health-allok" role="status"><HealthChip status="ok" /> {t("dashboard.health.allOk")}</p>
  {:else}
    <ul class="health-rows">
      {#each model.rows as row (row.instanceId)}
        <li>
          <button
            type="button"
            class="health-row"
            title={t("dashboard.health.open", { id: row.instanceId })}
            aria-label={t("dashboard.health.open", { id: row.instanceId })}
            onclick={() => onOpenAgents?.(row.instanceId)}
          >
            <HealthChip status={row.status} />
            <span class="health-inst">{row.instanceId}</span>
            <span class="health-reason">{reasonText(row.reason)}</span>
            <span class="health-when c-faint" title={row.reportedAt ? fmtExact(row.reportedAt) : ""}>
              {row.reportedAt ? t("dashboard.health.reported", { rel: fmtRelative(row.reportedAt, now) }) : t("health.neverReported")}
            </span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .health-rows {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .health-row {
    display: grid;
    grid-template-columns: max-content minmax(80px, 1fr) minmax(100px, 2fr) max-content;
    align-items: center;
    gap: 4px 12px;
    width: 100%;
    padding: 4px 6px;
    text-align: left;
    font: inherit;
    color: inherit;
    background: transparent;
    border: 1px solid var(--line);
    cursor: pointer;
  }
  .health-row:hover,
  .health-row:focus-visible {
    background: var(--bg-3);
  }
  .health-inst {
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .health-reason {
    overflow-wrap: anywhere;
  }
  .health-when {
    font-size: 10.5px;
    white-space: nowrap;
  }
  .health-allok {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
  }
  @media (max-width: 600px) {
    .health-row {
      grid-template-columns: 1fr;
    }
  }
</style>
