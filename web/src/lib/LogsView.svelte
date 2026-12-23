<script>
  import { untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { fmtDateTime, fmtExact, fmtNumber } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import {
    applyLogPage,
    buildLogsQuery,
    DEFAULT_LOG_LIMIT,
    highlightParts,
    lastLogCursor,
    LOG_LEVELS,
    LOG_PAGE_SIZES,
    MAX_LOG_SEARCH,
    searchIgnored,
  } from "./logs.js";

  let { instances = [], refreshToken = 0 } = $props();

  const LEVELS = new Set(LOG_LEVELS);

  let instance = $state("");
  let level = $state("");
  let limit = $state(String(DEFAULT_LOG_LIMIT));
  // What is typed, and the debounced search the list is showing.
  let searchText = $state("");
  let search = $state("");
  let searchTimer;
  let items = $state([]);
  let total = $state(0);
  let hasMore = $state(false);
  let loading = $state(false);
  let loadingMore = $state(false);
  let refreshing = $state(false);
  let error = $state("");

  let loadSeq = 0;
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  function instanceLabel(id) {
    if (!id) return "—";
    const row = (instances || []).find((inst) => inst.id === id);
    return row && row.name && row.name !== id ? row.name : id;
  }

  function levelKey(value) {
    return LEVELS.has(value) ? value : "unknown";
  }

  function levelText(value) {
    return LEVELS.has(value) ? t("logs.level." + value) : value || t("logs.level.unknown");
  }

  async function load(mode = "reset") {
    const seq = ++loadSeq;
    if (mode === "reset") {
      items = [];
      total = 0;
      hasMore = false;
      loading = true;
    } else if (mode === "more") {
      loadingMore = true;
    } else if (items.length === 0) {
      loading = true;
    } else {
      refreshing = true;
    }
    error = "";
    try {
      const before = mode === "more" ? lastLogCursor(items) : "";
      const data = await apiJSON(
        buildLogsQuery({ instanceId: instance, level, search, limit, before }),
      );
      if (seq !== loadSeq) return;
      if (searchIgnored(data, search)) {
        items = [];
        total = 0;
        hasMore = false;
        error = t("logs.searchUnsupported");
        return;
      }
      const next = applyLogPage({ items }, data, limit);
      items = next.items;
      total = next.total;
      hasMore = next.hasMore;
    } catch (err) {
      if (seq !== loadSeq) return;
      error = t("logs.unable") + ": " + errMsg(err);
    } finally {
      if (seq === loadSeq) {
        loading = false;
        loadingMore = false;
        refreshing = false;
      }
    }
  }

  // Filter changes restart from the newest page.
  $effect(() => {
    void instance;
    void level;
    void limit;
    void search;
    untrack(() => load("reset"));
  });

  $effect(() => () => clearTimeout(searchTimer));

  function applySearch() {
    clearTimeout(searchTimer);
    search = searchText.trim();
  }

  function onSearchInput() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(applySearch, 280);
  }

  function onSearchKeydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      searchText = "";
      applySearch();
    } else if (event.key === "Enter") {
      applySearch();
    }
  }

  // The app-level refresh (manual or every 15 s) reloads the newest page and
  // merges it into what is already shown, so the cursor paging stays valid.
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => load("refresh"));
    }
  });

  function retry() {
    load(items.length === 0 ? "reset" : "refresh");
  }
</script>

{#snippet marked(text)}
  {#each highlightParts(text, search) as part, i (i)}{#if part.match}<mark>{part.text}</mark
      >{:else}{part.text}{/if}{/each}
{/snippet}

<div class="logs-view">
  <div class="logs-toolbar">
    <label class="f">
      <span class="f-label" aria-hidden="true">/</span>
      <span class="sr-only">{t("logs.searchAria")}</span>
      <input
        type="search"
        bind:value={searchText}
        maxlength={MAX_LOG_SEARCH}
        placeholder={t("logs.searchPlaceholder")}
        autocomplete="off"
        spellcheck="false"
        oninput={onSearchInput}
        onkeydown={onSearchKeydown}
      />
    </label>
    <label class="f">
      <span class="f-label">{t("logs.instance")}</span>
      <select bind:value={instance} aria-label={t("logs.instanceAria")}>
        <option value="">{t("logs.allInstances")}</option>
        {#each instances as inst (inst.id)}
          <option value={inst.id}>
            {inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id}
          </option>
        {/each}
      </select>
    </label>
    <label class="f">
      <span class="f-label">{t("logs.level")}</span>
      <select bind:value={level} aria-label={t("logs.levelAria")}>
        <option value="">{t("logs.allLevels")}</option>
        {#each LOG_LEVELS as lv (lv)}
          <option value={lv}>{t("logs.level." + lv)}</option>
        {/each}
      </select>
    </label>
    <label class="f">
      <span class="f-label">{t("logs.pageSize")}</span>
      <select bind:value={limit} aria-label={t("logs.pageSizeAria")}>
        {#each LOG_PAGE_SIZES as size (size)}
          <option value={String(size)}>{size}</option>
        {/each}
      </select>
    </label>
    <button
      type="button"
      class="copy-btn"
      onclick={() => load("refresh")}
      disabled={loading || refreshing}
      title={t("logs.refreshTitle")}
    >
      ↻ {t("common.refresh")}
    </button>
    <span class="logs-count" role="status">
      {t("logs.showing", { shown: fmtNumber(items.length), total: fmtNumber(total) })}
    </span>
  </div>

  {#if error}
    <div class="error-banner" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={retry}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if items.length > 0}
    <ol class="log-list" aria-busy={loading || loadingMore || refreshing}>
      {#each items as item, index (item.id || "row-" + index)}
        <li class="log-entry">
          <div class="log-head">
            <time
              class="log-time"
              datetime={item.timestamp || undefined}
              title={fmtExact(item.timestamp)}
            >
              {fmtDateTime(item.timestamp)}
            </time>
            <span class="log-level lv-{levelKey(item.level)}">{levelText(item.level)}</span>
            <span class="log-instance" title={item.instance_id || undefined}>
              {instanceLabel(item.instance_id)}
            </span>
            {#if item.target}
              <span class="log-target" title={item.target}>{@render marked(item.target)}</span>
            {/if}
          </div>
          <p class="log-message">
            {#if item.message}{@render marked(item.message)}{:else}{t("logs.emptyMessage")}{/if}
          </p>
        </li>
      {/each}
    </ol>
    <div class="logs-foot">
      {#if hasMore}
        <button
          type="button"
          class="copy-btn"
          onclick={() => load("more")}
          disabled={loadingMore || loading}
        >
          {loadingMore ? t("logs.loadingMore") : t("logs.loadMore")}
        </button>
      {:else}
        <span class="form-hint">{t("logs.end")}</span>
      {/if}
    </div>
  {:else if loading}
    <p class="note" role="status">{t("logs.loading")}</p>
  {:else if !error && search}
    <div class="logs-empty">
      <p>{t("logs.noMatches", { q: search })}</p>
      <p class="form-hint">{t("logs.noMatchesHint")}</p>
    </div>
  {:else if !error}
    <div class="logs-empty">
      <p>{t("logs.empty")}</p>
      <p class="form-hint">{t("logs.emptyHint")}</p>
      <p class="form-hint">{t("logs.connectionHint")}</p>
    </div>
  {/if}
</div>
