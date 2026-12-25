<script>
  import { fmtNumber } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { queryChip } from "./rowCounts.js";

  let { item } = $props();

  let chip = $derived(queryChip(item));
  let title = $derived(
    chip && chip.ms !== null
      ? t("events.queryChipTitle", { ms: fmtNumber(chip.ms) })
      : undefined
  );
</script>

{#if chip}
  <span class="query-chip" title={title}>{t("events.rowsChip", { rows: fmtNumber(chip.rows) })}</span>
{/if}
