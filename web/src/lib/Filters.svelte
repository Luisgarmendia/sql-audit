<script>
  import { CATEGORIES, OUTCOMES, RANGES } from "./constants.js";

  let {
    filters,
    instanceOptions,
    databaseOptions,
    activeChips,
    activeCount,
    open,
    onToggle,
    onSearchInput,
    onSearchSubmit,
    onFilterChange,
    onRemoveFilter,
    onClearAll,
  } = $props();

  function onSearchKeydown(event) {
    if (event.key === "Enter") {
      event.preventDefault();
      onSearchSubmit();
    }
  }
</script>

<div class="filters-bar">
  <div class="filters-head">
    <button
      type="button"
      class="btn filters-toggle"
      aria-expanded={open}
      aria-controls="filters-panel"
      onclick={onToggle}
    >
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
        <path d="M2 3h12M4.5 8h7M6.5 13h3" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      Filters
      <span class="count-badge" class:has-active={activeCount > 0}>{activeCount}</span>
    </button>
  </div>

  <div id="filters-panel" class="filters-panel" class:open={open}>
    <div class="search-field">
      <span class="search-icon" aria-hidden="true">
        <svg viewBox="0 0 20 20" width="15" height="15">
          <circle cx="9" cy="9" r="5.5" fill="none" stroke="currentColor" stroke-width="1.6" />
          <path d="M13.2 13.2 17 17" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
        </svg>
      </span>
      <input
        type="search"
        class="search-input"
        placeholder="Search principal, action, host, object…"
        aria-label="Search principal, action, host, object"
        value={filters.q}
        oninput={(event) => onSearchInput(event.currentTarget.value)}
        onkeydown={onSearchKeydown}
        autocomplete="off"
        spellcheck="false"
      />
    </div>

    <label class="field">
      <span>Time range</span>
      <select value={filters.range} onchange={(event) => onFilterChange("range", event.currentTarget.value)}>
        {#each RANGES as range (range.value)}
          <option value={range.value}>{range.label}</option>
        {/each}
      </select>
    </label>

    <label class="field">
      <span>Instance</span>
      <select value={filters.instance} onchange={(event) => onFilterChange("instance", event.currentTarget.value)}>
        <option value="">All instances</option>
        {#each instanceOptions as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </label>

    <label class="field">
      <span>Database</span>
      <select value={filters.database} onchange={(event) => onFilterChange("database", event.currentTarget.value)}>
        <option value="">All databases</option>
        {#each databaseOptions as name (name)}
          <option value={name}>{name}</option>
        {/each}
      </select>
    </label>

    <label class="field">
      <span>Category</span>
      <select value={filters.category} onchange={(event) => onFilterChange("category", event.currentTarget.value)}>
        <option value="">All categories</option>
        {#each CATEGORIES as category (category.value)}
          <option value={category.value}>{category.label}</option>
        {/each}
      </select>
    </label>

    <label class="field">
      <span>Outcome</span>
      <select value={filters.outcome} onchange={(event) => onFilterChange("outcome", event.currentTarget.value)}>
        {#each OUTCOMES as outcome (outcome.value)}
          <option value={outcome.value}>{outcome.label}</option>
        {/each}
      </select>
    </label>
  </div>

  {#if activeChips.length > 0}
    <div class="active-filters" aria-label="Active filters">
      {#each activeChips as chip (chip.key)}
        <button
          type="button"
          class="filter-chip"
          aria-label={"Remove filter: " + chip.label}
          onclick={() => onRemoveFilter(chip.key)}
        >
          <span class="chip-text">{chip.label}</span>
          <span class="chip-x" aria-hidden="true">×</span>
        </button>
      {/each}
      <button type="button" class="clear-link" onclick={onClearAll}>Clear all</button>
    </div>
  {/if}
</div>
