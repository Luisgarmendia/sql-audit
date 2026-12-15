<script>
  import { CATEGORIES } from "./constants.js";
  import { fmtNumber } from "./format.js";

  let { overview } = $props();
</script>

<section id="overview" class="overview" aria-label="Overview">
  <div class="metric">
    <span class="metric-label">Total events</span>
    <span class="metric-value">{overview ? fmtNumber(overview.event_count || 0) : "—"}</span>
  </div>
  {#each CATEGORIES as category (category.value)}
    <div class="metric">
      <span class="metric-label">{category.label}</span>
      <span class="metric-value">
        {overview ? fmtNumber(overview.events_by_category?.[category.value] || 0) : "—"}
      </span>
    </div>
  {/each}
  <div class="metric">
    <span class="metric-label">Agents online</span>
    <span class="metric-value">{overview ? fmtNumber(overview.active_agents || 0) : "—"}</span>
  </div>
</section>
