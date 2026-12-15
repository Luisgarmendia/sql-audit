<script>
  import { CATEGORIES, OUTCOMES, RANGES } from "./constants.js";
  import { fmtNumber, isoToLocalInput, localInputToISO } from "./format.js";

  let {
    filters,
    overview,
    instanceOptions,
    databaseOptions,
    hasActiveFilters,
    onToggleCategory,
    onSearchInput,
    onSearchSubmit,
    onFilterChange,
    onClearAll,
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
</script>

<div class="querybar">
  <div class="tabs" role="group" aria-label="Filter by category">
    <button
      type="button"
      class="tab"
      aria-pressed={filters.category === ""}
      onclick={() => onToggleCategory("all")}
    >
      <span class="br" aria-hidden="true">[</span>all<span class="n">{categoryCount("")}</span
      ><span class="br" aria-hidden="true">]</span>
    </button>
    {#each CATEGORIES as category (category.value)}
      <button
        type="button"
        class="tab"
        aria-pressed={filters.category === category.value}
        onclick={() => onToggleCategory(category.value)}
      >
        <span class="br" aria-hidden="true">[</span>{category.value}<span class="n"
          >{categoryCount(category.value)}</span
        ><span class="br" aria-hidden="true">]</span>
      </button>
    {/each}
  </div>

  <div class="filters">
    <label class="f">
      <span class="f-label" aria-hidden="true">/</span>
      <span class="sr-only">Search audit events</span>
      <input
        type="search"
        bind:this={searchEl}
        value={filters.q}
        placeholder="search action, principal, host…"
        autocomplete="off"
        spellcheck="false"
        oninput={(event) => onSearchInput(event.currentTarget.value)}
        onkeydown={onSearchKeydown}
      />
    </label>

    <label class="f">
      <span class="f-label">window</span>
      <select
        aria-label="Time range"
        value={filters.range}
        onchange={(event) => onFilterChange("range", event.currentTarget.value)}
      >
        {#each RANGES as range (range.value)}
          <option value={range.value}>{range.label}</option>
        {/each}
      </select>
    </label>

    {#if filters.range === "custom"}
      <label class="f">
        <span class="f-label">from</span>
        <input
          type="datetime-local"
          class="dt-input"
          aria-label="From time"
          value={isoToLocalInput(filters.from)}
          onchange={(event) => onFilterChange("from", localInputToISO(event.currentTarget.value))}
        />
      </label>
      <label class="f">
        <span class="f-label">to</span>
        <input
          type="datetime-local"
          class="dt-input"
          aria-label="To time"
          value={isoToLocalInput(filters.to)}
          onchange={(event) => onFilterChange("to", localInputToISO(event.currentTarget.value))}
        />
      </label>
    {/if}

    <label class="f">
      <span class="f-label">instance</span>
      <select
        aria-label="Instance"
        value={filters.instance}
        onchange={(event) => onFilterChange("instance", event.currentTarget.value)}
      >
        <option value="">all</option>
        {#each instanceOptions as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </label>

    <label class="f">
      <span class="f-label">database</span>
      <select
        aria-label="Database"
        value={filters.database}
        onchange={(event) => onFilterChange("database", event.currentTarget.value)}
      >
        <option value="">all</option>
        {#each databaseOptions as name (name)}
          <option value={name}>{name}</option>
        {/each}
      </select>
    </label>

    <label class="f">
      <span class="f-label">outcome</span>
      <select
        aria-label="Outcome"
        value={filters.outcome}
        onchange={(event) => onFilterChange("outcome", event.currentTarget.value)}
      >
        {#each OUTCOMES as outcome (outcome.value)}
          <option value={outcome.value}>{outcome.label}</option>
        {/each}
      </select>
    </label>

    {#if hasActiveFilters}
      <button
        type="button"
        class="clear-btn"
        onclick={() => onClearAll({ focusSearch: true })}
      >
        clear
      </button>
    {/if}
  </div>
</div>
