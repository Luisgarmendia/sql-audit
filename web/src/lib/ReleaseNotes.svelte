<script>
  import { onDestroy, onMount } from "svelte";
  import { trapTabKey } from "./focus.js";
  import { t } from "./i18n.svelte.js";
  import { parseMarks, splitWarnings, WARNING_TITLE } from "./releaseNotes.js";

  let { title, releases, onClose } = $props();

  let notes = $derived(splitWarnings(releases));
  let dialogEl = $state();
  let bodyEl = $state();
  let returnFocus = null;

  // Keys stay in the dialog, so the app shortcuts do not act on the view behind it.
  function keydown(event) {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    trapTabKey(event, dialogEl);
  }

  onMount(() => {
    returnFocus = document.activeElement;
    bodyEl?.focus();
  });

  onDestroy(() => {
    const el = returnFocus;
    if (el && document.contains(el) && typeof el.focus === "function") el.focus();
  });
</script>

{#snippet list(items)}
  <ul>
    {#each items as item}
      <li>
        {#each parseMarks(item) as part}
          {#if part.type === "strong"}<strong>{part.text}</strong>{:else if part.type === "code"}<code>{part.text}</code
            >{:else}{part.text}{/if}
        {/each}
      </li>
    {/each}
  </ul>
{/snippet}

<div class="palette-layer">
  <button type="button" class="palette-scrim" aria-label={t("common.close")} tabindex="-1" onclick={onClose}></button>
  <div
    class="palette"
    role="dialog"
    aria-modal="true"
    aria-labelledby="release-notes-title"
    tabindex="-1"
    bind:this={dialogEl}
    onkeydown={keydown}
  >
    <header class="panel-head notes-head">
      <h2 id="release-notes-title">{title}</h2>
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
    </header>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="notes-body" lang="es" tabindex="0" bind:this={bodyEl}>
      {#if notes.warnings.length}
        <section class="notes-warning">
          <h3>{WARNING_TITLE}</h3>
          {#each notes.warnings as warning}
            <h4>v{warning.version}</h4>
            {@render list(warning.items)}
          {/each}
        </section>
      {/if}
      {#each notes.releases as release}
        <section>
          <h3>v{release.version} <span class="c-faint">{release.date}</span></h3>
          {#each release.groups as group}
            <h4>{group.title}</h4>
            {@render list(group.items)}
          {/each}
        </section>
      {/each}
    </div>
  </div>
</div>

<style>
  .notes-head {
    margin: 0;
    padding: 9px 12px;
    border-bottom: 1px solid var(--line);
  }
  .notes-body {
    max-height: calc(86vh - 70px);
    overflow: auto;
    padding: 4px 12px 12px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--text);
    overflow-wrap: anywhere;
  }
  .notes-body:focus-visible {
    outline-offset: -2px;
  }
  h3 {
    margin: 10px 0 4px;
    font-size: 12px;
  }
  h3 span {
    margin-left: 6px;
    font-weight: 400;
  }
  h4 {
    margin: 6px 0 2px;
    font-size: 11px;
    color: var(--muted);
  }
  ul {
    margin: 0;
    padding-left: 18px;
  }
  code {
    font-family: var(--mono);
  }
  .notes-warning {
    margin-top: 8px;
    padding: 0 10px 8px;
    border: 1px solid var(--warn);
    border-radius: 4px;
    background: var(--warn-soft);
  }
  .notes-warning h3 {
    color: var(--warn);
  }
</style>
