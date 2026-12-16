<script>
  import { NAV_ITEMS } from "./constants.js";

  let { view, onNavigate } = $props();
</script>

<nav class="tabs view-nav" aria-label="Primary navigation">
  {#each NAV_ITEMS as item, index (item.id)}
    <button
      type="button"
      class="tab"
      aria-current={view === item.id ? "page" : undefined}
      aria-keyshortcuts={String(index + 1)}
      title={"Shortcut: " + (index + 1)}
      onclick={() => onNavigate(item.id)}
    >
      <span class="br" aria-hidden="true">[</span>{item.label}<span class="br" aria-hidden="true">]</span>
    </button>
  {/each}
</nav>
