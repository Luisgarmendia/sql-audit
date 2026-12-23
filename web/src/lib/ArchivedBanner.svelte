<script>
  import { t } from "./i18n.svelte.js";
  import { fmtNumber } from "./format.js";

  // Banner of the archived audit log: clearly labels the data as archived
  // (read-only snapshot of a consult session) and closes the session on exit.
  let { session = null, notice = "", exiting = false, onExit, onDismiss } = $props();
</script>

{#if session}
  <div class="archived-banner" role="status">
    <strong>{t("archived.banner", { from: session.fromDay, to: session.toDay, rows: fmtNumber(session.rows) })}</strong>
    <button type="button" class="copy-btn" onclick={() => onExit?.()} disabled={exiting}>
      {exiting ? t("archived.exiting") : t("archived.exit")}
    </button>
  </div>
{:else if notice}
  <div class="error-banner notice" role="status">
    <span>{notice}</span>
    <button type="button" class="copy-btn" onclick={() => onDismiss?.()}>{t("common.dismiss")}</button>
  </div>
{/if}

<style>
  .archived-banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin: 0 0 8px;
    padding: 6px 10px;
    border: 1px solid var(--warn);
    border-left-width: 4px;
    background: var(--bg-3);
  }
</style>
