<script>
  import { CATEGORIES } from "./constants.js";

  let {
    filters,
    instanceOptions,
    databaseOptions,
    onInstanceChange,
    onDatabaseChange,
    onCategoryChange,
    onClear,
  } = $props();
</script>

<section id="filters" class="filters" aria-label="Filters">
  <label class="field">
    <span>Instance</span>
    <select value={filters.instance} onchange={(ev) => onInstanceChange(ev.currentTarget.value)}>
      <option value="">All instances</option>
      {#each instanceOptions as option (option.value)}
        <option value={option.value}>{option.label}</option>
      {/each}
    </select>
  </label>
  <label class="field">
    <span>Database</span>
    <select value={filters.database} onchange={(ev) => onDatabaseChange(ev.currentTarget.value)}>
      <option value="">All databases</option>
      {#each databaseOptions as name (name)}
        <option value={name}>{name}</option>
      {/each}
    </select>
  </label>
  <label class="field">
    <span>Category</span>
    <select value={filters.category} onchange={(ev) => onCategoryChange(ev.currentTarget.value)}>
      <option value="">All categories</option>
      {#each CATEGORIES as category (category.value)}
        <option value={category.value}>{category.value}</option>
      {/each}
    </select>
  </label>
  <button type="button" class="ghost-btn" onclick={onClear}>Clear filters</button>
</section>
