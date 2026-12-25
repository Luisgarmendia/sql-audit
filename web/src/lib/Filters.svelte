<script>
  import { CATEGORIES, OUTCOMES, RANGES, categoryLabel } from "./constants.js";
  import { fmtNumber, inputToISO, isoToInput } from "./format.js";
  import { t } from "./i18n.svelte.js";

  let {
    filters,
    overview,
    instanceOptions,
    databaseOptions,
    hasActiveFilters,
    onToggleCategory,
    onSearchInput,
    onSearchSubmit,
    onLabelInput,
    onLabelSubmit,
    onStatementInput,
    onStatementSubmit,
    onFilterChange,
    onClearAll,
    onEvidence = null,
    searchEl = $bindable(),
  } = $props();

  function categoryCount(category) {
    if (!overview) return "…";
    if (!category) return fmtNumber(overview.event_count || 0);
    return fmtNumber(overview.events_by_category?.[category] || 0);
  }

  function onSearchKeydown(event) {
    if (event.key === "Enter") {
      event.preventDefault();
      onSearchSubmit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (filters.q) {
        onSearchInput("");
        onSearchSubmit();
      } else {
        searchEl?.blur();
      }
    }
  }

  function onStatementKeydown(event) {
    if (event.key === "Enter") {
      event.preventDefault();
      onStatementSubmit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (filters.statement_q) {
        onStatementInput("");
        onStatementSubmit();
      } else {
        event.currentTarget.blur();
      }
    }
  }

  function onLabelKeydown(event) {
    if (event.key === "Enter") {
      event.preventDefault();
      onLabelSubmit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (filters.label) {
        onLabelInput("");
        onLabelSubmit();
      } else {
        event.currentTarget.blur();
      }
    }
  }
</script>

<div class="querybar">
  <div class="tabs" role="group" aria-label={t("category.filterBy")}>
    <button
      type="button"
      class="tab"
      aria-pressed={filters.category === ""}
      onclick={() => onToggleCategory("all")}
    >
      <span class="br" aria-hidden="true">[</span>{t("category.all")}<span class="n">{categoryCount("")}</span
      ><span class="br" aria-hidden="true">]</span>
    </button>
    {#each CATEGORIES as category (category.value)}
      <button
        type="button"
        class="tab"
        aria-pressed={filters.category === category.value}
        onclick={() => onToggleCategory(category.value)}
      >
        <span class="br" aria-hidden="true">[</span>{categoryLabel(category.value)}<span class="n"
          >{categoryCount(category.value)}</span
        ><span class="br" aria-hidden="true">]</span>
      </button>
    {/each}
  </div>

  <div class="filters">
    <label class="f">
      <span class="f-label" aria-hidden="true">/</span>
      <span class="sr-only">{t("filters.searchAria")}</span>
      <input
        type="search"
        bind:this={searchEl}
        value={filters.q}
        placeholder={t("filters.searchPlaceholder")}
        autocomplete="off"
        spellcheck="false"
        aria-describedby="event-search-help"
        oninput={(event) => onSearchInput(event.currentTarget.value)}
        onkeydown={onSearchKeydown}
      />
    </label>
    <span id="event-search-help" class="filter-note" role="note">{t("filters.searchHelp")}</span>

    <label class="f">
      <span class="f-label">{t("filters.statement")}</span>
      <input
        type="search"
        value={filters.statement_q}
        aria-label={t("filters.statementAria")}
        aria-describedby="event-statement-note"
        placeholder={t("filters.statementPlaceholder")}
        autocomplete="off"
        spellcheck="false"
        oninput={(event) => onStatementInput(event.currentTarget.value)}
        onkeydown={onStatementKeydown}
      />
    </label>
    <span id="event-statement-note" class="filter-note" role="note">{t("filters.statementNote")}</span>

    <label class="f">
      <span class="f-label">{t("filters.window")}</span>
      <select
        aria-label={t("filters.timeRangeAria")}
        value={filters.range}
        onchange={(event) => onFilterChange("range", event.currentTarget.value)}
      >
        {#each RANGES as range (range.value)}
          <option value={range.value}>{t("range." + range.value)}</option>
        {/each}
      </select>
    </label>

    {#if filters.range === "custom"}
      <label class="f">
        <span class="f-label">{t("filters.from")}</span>
        <input
          type="datetime-local"
          class="dt-input"
          aria-label={t("filters.fromAria")}
          value={isoToInput(filters.from)}
          onchange={(event) => onFilterChange("from", inputToISO(event.currentTarget.value))}
        />
      </label>
      <label class="f">
        <span class="f-label">{t("filters.to")}</span>
        <input
          type="datetime-local"
          class="dt-input"
          aria-label={t("filters.toAria")}
          value={isoToInput(filters.to)}
          onchange={(event) => onFilterChange("to", inputToISO(event.currentTarget.value))}
        />
      </label>
    {/if}

    <label class="f">
      <span class="f-label">{t("filters.instance")}</span>
      <select
        aria-label={t("filters.instanceAria")}
        value={filters.instance}
        onchange={(event) => onFilterChange("instance", event.currentTarget.value)}
      >
        <option value="">{t("common.all")}</option>
        {#each instanceOptions as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </label>

    <label class="f">
      <span class="f-label">{t("filters.database")}</span>
      <select
        aria-label={t("filters.databaseAria")}
        value={filters.database}
        onchange={(event) => onFilterChange("database", event.currentTarget.value)}
      >
        <option value="">{t("common.all")}</option>
        {#each databaseOptions as name (name)}
          <option value={name}>{name}</option>
        {/each}
      </select>
    </label>

    {#if filters.object}
      <span class="f">
        <span class="f-label">{t("filters.object")}</span>
        <span class="filter-value mono" title={filters.object}>{filters.object}</span>
        <button
          type="button"
          class="clear-btn"
          aria-label={t("filters.clearObject", { object: filters.object })}
          onclick={() => onFilterChange("object", "")}
        >×</button>
      </span>
    {/if}

    <label class="f">
      <span class="f-label">{t("filters.label")}</span>
      <input
        type="text"
        value={filters.label}
        aria-label={t("filters.labelAria")}
        aria-describedby="event-label-note"
        placeholder={t("filters.labelPlaceholder")}
        autocomplete="off"
        spellcheck="false"
        oninput={(event) => onLabelInput(event.currentTarget.value)}
        onkeydown={onLabelKeydown}
      />
    </label>
    <span id="event-label-note" class="filter-note" role="note">{t("filters.labelNote")}</span>

    <label class="f">
      <span class="f-label">{t("filters.outcome")}</span>
      <select
        aria-label={t("filters.outcomeAria")}
        value={filters.outcome}
        onchange={(event) => onFilterChange("outcome", event.currentTarget.value)}
      >
        {#each OUTCOMES as outcome (outcome.value)}
          <option value={outcome.value}>{t("outcome." + outcome.value)}</option>
        {/each}
      </select>
    </label>

    <label class="f f-check">
      <input
        type="checkbox"
        checked={Boolean(filters.include_batches)}
        aria-describedby="event-batches-note"
        onchange={(event) => onFilterChange("include_batches", event.currentTarget.checked)}
      />
      <span class="f-label">{t("filters.includeBatches")}</span>
    </label>
    <span id="event-batches-note" class="filter-note" role="note">{t("filters.includeBatchesNote")}</span>

    {#if onEvidence}
      <button type="button" class="copy-btn" onclick={onEvidence}>{t("evidence.action")}</button>
    {/if}

    {#if hasActiveFilters}
      <button
        type="button"
        class="clear-btn"
        onclick={() => onClearAll({ focusSearch: true })}
      >
        {t("filters.clear")}
      </button>
    {/if}
  </div>
</div>
