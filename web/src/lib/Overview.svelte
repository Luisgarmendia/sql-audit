<script>
  import { fmtNumber, fmtExact, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";

  let { instances, databases, agents, overview, filters, now } = $props();

  let instanceCount = $derived(instances ? instances.length : null);

  let scopedAgents = $derived.by(() => {
    let base = agents || [];
    if (filters.instance) base = base.filter((agent) => agent.instance_id === filters.instance);
    if (filters.database) {
      const allowed = new Set(
        (databases || [])
          .filter(
            (db) =>
              db.database_name === filters.database &&
              (!filters.instance || db.instance_id === filters.instance)
          )
          .map((db) => db.instance_id)
      );
      base = base.filter((agent) => allowed.has(agent.instance_id));
    }
    return base;
  });

  let online = $derived(
    overview ? overview.agents_online || 0 : scopedAgents.filter((agent) => agent.online).length
  );
  let offline = $derived(Math.max(0, scopedAgents.length - online));
  let offlineTitle = $derived.by(() => {
    const names = scopedAgents
      .filter((agent) => !agent.online)
      .map((agent) => agent.instance_id || agent.id);
    return names.length
      ? t("overview.offlineList", { names: names.join(", ") })
      : t("overview.noneOffline");
  });
  let lastEventText = $derived(
    overview && overview.last_event_at ? fmtRelative(overview.last_event_at, now) : "—"
  );
</script>

<div class="fleet-status" aria-label={t("overview.fleetAria")}>
  {t("overview.instances")} <b>{instanceCount ?? "…"}</b> ·
  {t("overview.agents")} <span class="st-ok">{t("overview.onlineCount", { n: online })}</span> ·
  <span class={offline > 0 ? "st-warn" : ""} title={offlineTitle}
    >{t("overview.offlineCount", { n: offline })}</span
  >
  {#if overview}
    · <span
      class="fleet-scope"
      title={t("overview.scopeTitle", {
        last: overview.last_event_at ? lastEventText : "—",
      }) + (overview.last_event_at ? " · " + fmtExact(overview.last_event_at) : "")}
    >
      {t("overview.eventsInScope", {
        n: fmtNumber(overview.event_count || 0),
        last: lastEventText,
      })}
    </span>
  {/if}
</div>
