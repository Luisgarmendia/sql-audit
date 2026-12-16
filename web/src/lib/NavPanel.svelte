<script>
  import { NAV_ITEMS } from "./constants.js";
  import { t } from "./i18n.svelte.js";

  let { view, onNavigate } = $props();
</script>

<nav class="tabs view-nav" aria-label={t("nav.primary")}>
  {#each NAV_ITEMS as item, index (item.id)}
    <button
      type="button"
      class="tab"
      aria-current={view === item.id ? "page" : undefined}
      aria-keyshortcuts={String(index + 1)}
      title={t("nav.shortcut", { n: index + 1 })}
      onclick={() => onNavigate(item.id)}
    >
      <span class="br" aria-hidden="true">[</span>{t("nav." + item.id)}<span class="br" aria-hidden="true">]</span>
    </button>
  {/each}
</nav>
