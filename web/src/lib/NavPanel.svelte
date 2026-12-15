<script>
  import { NAV_ITEMS } from "./constants.js";

  let {
    view,
    onNavigate,
    connectionLabel,
    connectionTone,
    autoRefresh,
    freshnessText,
  } = $props();
</script>

<div class="brand">
  <span class="brand-mark" aria-hidden="true">SQL</span>
  <div class="brand-copy">
    <span class="brand-title">SQL Audit</span>
    <span class="brand-subtitle">CONTROL PLANE</span>
  </div>
</div>

<nav class="nav" aria-label="Primary navigation">
  {#each NAV_ITEMS as item (item.id)}
    <button
      type="button"
      class="nav-item"
      class:active={view === item.id}
      aria-current={view === item.id ? "page" : undefined}
      onclick={() => onNavigate(item.id)}
    >
      {item.label}
    </button>
  {/each}
</nav>

<div class="sidebar-footer">
  <div class="connection">
    <span class={"status-dot tone-" + connectionTone} aria-hidden="true"></span>
    <span class="connection-label">{connectionLabel}</span>
  </div>
  <p class="footer-note">{freshnessText}</p>
  <p class="footer-note">{autoRefresh ? "Auto-refresh · 15s" : "Auto-refresh paused"}</p>
</div>
