<script>
  import { tick } from "svelte";
  import { NAV_ITEMS } from "./constants.js";
  import { trapTabKey } from "./focus.js";
  import { t } from "./i18n.svelte.js";
  import Icon from "./icons/Icon.svelte";
  import { updateState } from "./updateState.svelte.js";

  // Left sidebar. Wide: expanded or an icon rail. Narrow (drawer): off-canvas, opened from the top bar.
  let { view, collapsed, drawer, open, badges = {}, onNavigate, onToggle, onClose } = $props();

  let root = $state();
  let rail = $derived(collapsed && !drawer);
  let hidden = $derived(drawer && !open);
  let hasUpdate = $derived(updateState.info?.update_available === true);
  let latest = $derived(updateState.info?.latest_version || "");
  let updateLabel = $derived(
    latest ? t("update.available", { version: latest }) : t("update.availableGeneric")
  );

  $effect(() => {
    if (drawer && open) {
      tick().then(() => {
        root?.querySelector('[aria-current="page"]')?.focus();
      });
    }
  });

  function onKeydown(event) {
    if (!drawer || !open) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    trapTabKey(event, root);
  }
</script>

{#if drawer && open}
  <div class="sidebar-overlay" role="presentation" onclick={onClose}></div>
{/if}

<!-- Key events come from the focusable items inside; the handler only traps focus and handles Esc for the drawer. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<aside
  id="app-sidebar"
  class="sidebar"
  class:rail
  class:drawer
  class:open
  bind:this={root}
  inert={hidden}
  onkeydown={onKeydown}
  aria-label={t("nav.primary")}
>
  <div class="sidebar-head">
    <img class="brand-mark" src="/favicon.svg" alt="" aria-hidden="true" width="20" height="20" />
    {#if !rail}<span class="brand-name">sqlaudit</span>{/if}
    {#if !drawer}
      <button
        type="button"
        class="sidebar-toggle"
        aria-expanded={!collapsed}
        aria-controls="app-sidebar"
        aria-keyshortcuts="Control+B Meta+B"
        aria-label={collapsed ? t("nav.expand") : t("nav.collapse")}
        title={(collapsed ? t("nav.expand") : t("nav.collapse")) + " (Ctrl+B)"}
        onclick={onToggle}
      >
        <Icon name={collapsed ? "panel-left-open" : "panel-left-close"} />
      </button>
    {/if}
  </div>

  <nav class="side-nav">
    <ul>
      {#each NAV_ITEMS as item, index (item.id)}
        {@const label = t("nav." + item.id)}
        {@const shortcut = index < 9 ? String(index + 1) : ""}
        <li>
          <button
            type="button"
            class="side-item"
            aria-current={view === item.id ? "page" : undefined}
            aria-label={label}
            aria-keyshortcuts={shortcut || undefined}
            title={rail ? label + (shortcut ? " (" + shortcut + ")" : "") : shortcut ? t("nav.shortcut", { n: shortcut }) : label}
            onclick={() => onNavigate(item.id)}
          >
            <Icon name={item.id} />
            {#if !rail}
              <span class="side-label">{label}</span>
              {#if shortcut}<kbd class="side-n" aria-hidden="true">{shortcut}</kbd>{/if}
            {/if}
            {#if badges[item.id] > 0}
              <span class="side-badge" class:rail aria-label={t(item.id === "agents" ? "health.badgeAria" : "nav.openBadge", { count: badges[item.id] })}>{badges[item.id] > 99 ? "99+" : badges[item.id]}</span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>
  </nav>

  {#if hasUpdate}
    <button
      type="button"
      class="side-item side-update"
      aria-label={updateLabel}
      title={rail ? updateLabel : t("update.openSettings")}
      onclick={() => onNavigate("settings")}
    >
      <Icon name="update-available" />
      {#if !rail}<span class="side-label">{updateLabel}</span>{/if}
    </button>
  {/if}
</aside>
