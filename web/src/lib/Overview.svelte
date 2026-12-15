<script>
  import { CATEGORIES } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";

  let { overview, now, loading } = $props();
</script>

<section class="overview-strip" aria-label="Scoped overview" aria-busy={loading}>
  <div class="stat">
    <span class="stat-label">Total events</span>
    <span class="stat-value mono">{overview ? fmtNumber(overview.event_count || 0) : "—"}</span>
  </div>
  <div class="stat-categories">
    {#each CATEGORIES as category (category.value)}
      <div class="stat stat-cat">
        <span class={"cat-dot cat-" + category.value} aria-hidden="true"></span>
        <span class="stat-label">{category.label}</span>
        <span class="stat-value mono">
          {overview ? fmtNumber(overview.events_by_category?.[category.value] || 0) : "—"}
        </span>
      </div>
    {/each}
  </div>
  <div class="stat">
    <span class="stat-label">Agents online</span>
    <span class="stat-value mono">{overview ? fmtNumber(overview.agents_online || 0) : "—"}</span>
  </div>
  <div class="stat">
    <span class="stat-label">Last event</span>
    <span class="stat-value" title={overview?.last_event_at ? fmtExact(overview.last_event_at) : ""}>
      {#if overview?.last_event_at}
        <time datetime={overview.last_event_at}>{fmtRelative(overview.last_event_at, now)}</time>
      {:else}
        <span class="muted">—</span>
      {/if}
    </span>
  </div>
</section>
