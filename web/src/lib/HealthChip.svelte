<script>
  import { t } from "./i18n.svelte.js";

  // Status chip: text + glyph so the state never relies on colour alone.
  let { status = "unknown" } = $props();
  const GLYPH = { ok: "●", warn: "▲", critical: "■", unknown: "○" };
</script>

<span class={"hchip " + status}><span aria-hidden="true">{GLYPH[status] || GLYPH.unknown}</span> {t("health.status." + status)}</span>

<style>
  .hchip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 8px;
    border: 1px solid currentColor;
    border-radius: 10px;
    font-size: 10.5px;
    font-weight: 600;
    white-space: nowrap;
  }
  .hchip.ok {
    color: var(--ok);
  }
  .hchip.warn {
    color: var(--warn);
  }
  .hchip.critical {
    color: var(--fail);
  }
  .hchip.unknown {
    color: var(--muted);
  }
</style>
