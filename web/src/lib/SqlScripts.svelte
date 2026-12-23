<script>
  import { onDestroy, onMount, tick } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");

  let { instance, onClose, initial = "" } = $props();

  let scripts = $state(null);
  let loading = $state(true);
  let loadError = $state("");
  let selected = $state(null); // script name
  let values = $state({});
  let output = $state("");
  let generated = $state(false);
  let genError = $state("");
  let generating = $state(false);
  let copied = $state("");
  let savedName = $state("");
  let panelEl = $state();
  let returnFocus = null;
  let copyTimer = null;
  let genSeq = 0;

  let script = $derived((scripts || []).find((s) => s.name === selected) || null);
  let lines = $derived(output ? output.replace(/\r?\n$/, "").split(/\r?\n/) : []);
  let base = $derived("/api/instances/" + encodeURIComponent(instance.id) + "/scripts");

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function load() {
    loading = true;
    loadError = "";
    try {
      const data = (await apiJSON(base)) || [];
      scripts = data.map((s) => ({ ...s, options: s.options ?? [] }));
      if (scripts.length > 0 && !selected) select((scripts.find((s) => s.name === initial) || scripts[0]).name);
    } catch (err) {
      loadError = t("scripts.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  function select(name) {
    selected = name;
    genSeq++;
    output = "";
    generated = false;
    genError = "";
    generating = false;
    savedName = "";
    const found = (scripts || []).find((s) => s.name === name);
    const next = {};
    for (const opt of found?.options ?? []) {
      next[opt.key] = opt.type === "bool" ? opt.default === "true" || opt.default === "1" : opt.default ?? "";
    }
    values = next;
  }

  function query(download) {
    const params = new URLSearchParams();
    for (const opt of script?.options ?? []) {
      const v = values[opt.key];
      if (opt.type === "bool") params.set(opt.key, v ? "true" : "false");
      else if (String(v ?? "").trim() !== "") params.set(opt.key, String(v).trim());
    }
    if (download) params.set("download", "1");
    const qs = params.toString();
    return base + "/" + encodeURIComponent(script.name) + (qs ? "?" + qs : "");
  }

  async function generate(event) {
    event?.preventDefault();
    if (!script || generating) return;
    const seq = ++genSeq;
    generating = true;
    genError = "";
    try {
      const { blob } = await apiDownload(query(false));
      const text = await blob.text();
      if (seq !== genSeq) return;
      output = text;
      generated = true;
    } catch (err) {
      if (seq !== genSeq) return;
      output = "";
      generated = false;
      genError = errMsg(err);
    } finally {
      if (seq === genSeq) generating = false;
    }
  }

  async function download() {
    if (!script) return;
    genError = "";
    try {
      const { blob, filename } = await apiDownload(query(true));
      const name = filename || "sqlaudit-" + instance.id + "-" + script.name + ".sql";
      const saved = await downloadBlob(name, blob);
      if (!saved) return;
      savedName = saved.filename || name;
    } catch (err) {
      savedName = "";
      genError = errMsg(err);
    }
  }

  function fallbackCopy(text) {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.className = "sr-only";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (!ok) throw new Error("copy failed");
  }

  async function copy() {
    if (!output) return;
    try {
      if (navigator.clipboard?.writeText && window.isSecureContext) await navigator.clipboard.writeText(output);
      else fallbackCopy(output);
      copied = "copied";
    } catch {
      try {
        fallbackCopy(output);
        copied = "copied";
      } catch {
        copied = "failed";
      }
    }
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => (copied = ""), 1400);
  }

  function keydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  }

  onMount(async () => {
    returnFocus = document.activeElement;
    load();
    await tick();
    panelEl?.querySelector("button")?.focus();
  });

  onDestroy(() => {
    if (copyTimer) clearTimeout(copyTimer);
    const el = returnFocus;
    if (el && document.contains(el) && typeof el.focus === "function") el.focus();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel scripts-panel" aria-labelledby="scripts-title" bind:this={panelEl} onkeydown={keydown}>
  <header class="panel-head">
    <h2 id="scripts-title">{t("scripts.title", { id: instance.id })}</h2>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>

  {#if loading}
    <p class="c-faint" role="status">{t("scripts.loading")}</p>
  {:else if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {:else if !scripts || scripts.length === 0}
    <p class="c-faint">{t("scripts.none")}</p>
  {:else}
    <div class="scripts-layout">
      <ul class="scripts-list" aria-label={t("scripts.listAria")}>
        {#each scripts as s (s.name)}
          <li>
            <button
              type="button"
              class="scripts-item"
              class:is-selected={s.name === selected}
              aria-pressed={s.name === selected}
              onclick={() => select(s.name)}
            >
              <b>{s.title}</b>
              <span class="c-dim">{s.description}</span>
            </button>
          </li>
        {/each}
      </ul>

      {#if script}
        <div class="scripts-main">
          <h3 class="section-title">{script.title} · <span class="mono">{script.name}</span></h3>

          {#if script.name === "rollback"}
            <p class="form-error" role="alert">
              {t("scripts.rollbackWarning")}
            </p>
          {/if}
          {#if script.name === "agent-permissions"}
            <p class="form-hint">
              {t("scripts.permNote")}
            </p>
          {/if}

          <form class="form-grid" onsubmit={generate} novalidate autocomplete="off">
            {#each script.options ?? [] as opt (opt.key)}
              {#if opt.type === "bool"}
                <label class="check wide">
                  <input type="checkbox" bind:checked={values[opt.key]} />
                  <span>{opt.label}</span>
                </label>
              {:else}
                <label class="fld" class:wide={opt.type !== "int"}>
                  <span>{opt.label}</span>
                  <input
                    bind:value={values[opt.key]}
                    inputmode={opt.type === "int" ? "numeric" : undefined}
                    placeholder={opt.type === "list" ? t("scripts.commaSeparated") : ""}
                  />
                  <small><span class="mono">{opt.key}</span> · {opt.type}{opt.default ? " · " + t("common.default") + " " + opt.default : ""}</small>
                </label>
              {/if}
            {/each}
            <div class="form-actions wide">
              <button type="submit" class="copy-btn primary" disabled={generating}>{generating ? t("scripts.generating") : t("scripts.generate")}</button>
              <button type="button" class="copy-btn" onclick={copy} disabled={!generated}>
                {copied === "copied" ? t("common.copied") : copied === "failed" ? t("common.copyFailed") : t("common.copy")}
              </button>
              <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={download}>{t("scripts.downloadSql")}</button>
            </div>
          </form>

          {#if genError}
            <p class="form-error" role="alert">{genError}</p>
          {/if}
          {#if savedName}
            <p class="form-ok" role="status">{t("scripts.saved")} <b>{savedName}</b></p>
          {/if}

          {#if generated}
            {#if lines.length === 0}
              <p class="c-faint">{t("scripts.empty")}</p>
            {:else}
              <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
              <div class="sql-block" tabindex="0" role="region" aria-label={t("scripts.generatedAria", { title: script.title })}>
                <ol class="sql-lines">
                  {#each lines as line, i (i)}
                    <li><code>{line || " "}</code></li>
                  {/each}
                </ol>
              </div>
            {/if}
          {/if}
          <span class="sr-only" role="status">{copied === "copied" ? t("scripts.copiedAria") : ""}</span>
        </div>
      {/if}
    </div>
  {/if}
</section>
