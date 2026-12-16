<script>
  import { onMount } from "svelte";
  import { trapTabKey } from "./focus.js";
  import { t } from "./i18n.svelte.js";

  let { commands, onClose, onRun } = $props();

  let query = $state("");
  let inputEl = $state();
  let listEl = $state();
  let dialogEl = $state();

  let filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter((cmd) =>
      (cmd.label + " " + cmd.desc + " " + (cmd.shortcut || "")).toLowerCase().includes(q)
    );
  });

  function items() {
    return Array.from(listEl?.querySelectorAll(".palette-item") || []);
  }

  function handleKeydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key === "Tab") {
      trapTabKey(event, dialogEl);
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      const buttons = items();
      if (buttons.length === 0) return;
      if (event.target === inputEl) {
        buttons[0].focus();
      } else {
        const index = buttons.indexOf(event.target);
        buttons[(index + 1) % buttons.length]?.focus();
      }
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      const buttons = items();
      if (buttons.length === 0) return;
      if (event.target === inputEl) {
        buttons[buttons.length - 1].focus();
      } else {
        const index = buttons.indexOf(event.target);
        if (index <= 0) inputEl?.focus();
        else buttons[index - 1]?.focus();
      }
      return;
    }
    if (event.key === "Enter" && event.target === inputEl) {
      event.preventDefault();
      if (filtered.length > 0) onRun(filtered[0]);
    }
  }

  onMount(() => {
    inputEl?.focus();
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="palette-layer" id="paletteLayer">
  <button
    type="button"
    class="palette-scrim"
    aria-label={t("palette.closeAria")}
    tabindex="-1"
    onclick={onClose}
  ></button>
  <div
    class="palette"
    role="dialog"
    aria-modal="true"
    aria-labelledby="paletteTitle"
    tabindex="-1"
    bind:this={dialogEl}
  >
    <h2 class="sr-only" id="paletteTitle">{t("palette.title")}</h2>
    <div class="palette-row">
      <span class="palette-prompt" aria-hidden="true">&gt;</span>
      <input
        bind:this={inputEl}
        type="text"
        value={query}
        oninput={(event) => (query = event.currentTarget.value)}
        placeholder={t("palette.placeholder")}
        autocomplete="off"
        spellcheck="false"
        aria-label={t("palette.filterAria")}
        aria-controls="paletteList"
      />
      <kbd>esc</kbd>
    </div>
    <ul class="palette-list" id="paletteList" bind:this={listEl}>
      {#each filtered as cmd (cmd.id)}
        <li>
          <button type="button" class="palette-item" onclick={() => onRun(cmd)}>
            <span>
              <span class="cmd">{cmd.label}</span>
              <span class="cmd-desc">{cmd.desc}</span>
            </span>
            {#if cmd.shortcut}<kbd>{cmd.shortcut}</kbd>{/if}
          </button>
        </li>
      {/each}
      {#if filtered.length === 0}
        <li class="palette-none">{t("palette.none")}</li>
      {/if}
    </ul>
    <p class="palette-foot">{t("palette.foot")}</p>
  </div>
</div>
