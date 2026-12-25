<script>
  import { apiJSON } from "./api.js";
  import { coverageLines, groupTemplates, unknownInputs } from "./alarmTemplates.js";
  import { getLocale, t } from "./i18n.svelte.js";
  import ActivateTemplate from "./ActivateTemplate.svelte";

  // `rules` only signals that the catalog's active state may have changed.
  let { rules = null, instances = [], ro = false, now = Date.now(), onShowRule, onEditRule, onActivated } = $props();

  let templates = $state(null);
  let supported = $state(true);
  let error = $state("");
  let filter = $state("all");
  let openKey = $state("");
  let seq = 0;

  let groups = $derived(groupTemplates(templates, filter));
  let activeCount = $derived((templates || []).filter((item) => item.active).length);

  async function load() {
    const mine = ++seq;
    try {
      const data = await apiJSON("/api/alarm-templates");
      if (mine !== seq) return;
      supported = Array.isArray(data);
      templates = supported ? data : null;
      error = "";
    } catch (err) {
      if (mine !== seq) return;
      // An older server has no catalog.
      if (err?.status === 404) supported = false;
      else error = t("rec.loadFailed") + ": " + (err instanceof Error ? err.message : String(err));
    }
  }

  $effect(() => {
    void rules;
    load();
  });

  const localized = (value) => value?.[getLocale()] || value?.es || "";

  function label(key, fallback) {
    const text = t(key);
    return text === key ? fallback : text;
  }

  function gapTexts(template) {
    return coverageLines(template, instances).flatMap(({ instance, categories, data, message }) => {
      const out = [];
      if (categories.length) {
        const names = categories.map((name) => label("rec.category." + name, name)).join(", ");
        out.push(t("rec.gap.categories", { instance, categories: names }));
      }
      if (message) out.push(t("rec.gap.message", { instance, message }));
      for (const item of data) {
        if (message && item === "baseline") continue;
        out.push(t(item === "row_counts" ? "rec.gap.rowCounts" : "rec.gap.data", { instance, data: item }));
      }
      return out;
    });
  }

  function close(key) {
    openKey = "";
    requestAnimationFrame(() => document.getElementById("rec-activate-" + key)?.focus());
  }

  function activated(rule, name) {
    openKey = "";
    onActivated?.(rule, name);
  }

  function editActive(item) {
    if (!item?.rule_id) return;
    onEditRule?.(item.rule_id);
  }
</script>

{#if supported}
  <div class="section-head" id="alarms-recommended">
    <h2 class="section-title">{t("rec.title", { active: templates ? activeCount : "…", total: templates ? templates.length : "…" })}</h2>
    <span class="section-tools">
      <label class="f">
        <span class="f-label">{t("rec.show")}</span>
        <select bind:value={filter}>
          {#each ["all", "inactive", "active"] as value (value)}<option {value}>{t("rec.filter." + value)}</option>{/each}
        </select>
      </label>
    </span>
  </div>
  <p class="c-faint rec-intro">{t("rec.intro")}</p>

  {#if error}
    <div class="error-banner" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if templates === null}
    {#if !error}<p class="c-faint" role="status">{t("common.loading")}</p>{/if}
  {:else if groups.length === 0}
    <p class="c-faint">{t("rec.none")}</p>
  {:else}
    {#each groups as group (group.id)}
      <h3 class="rec-group">{t("rec.group." + group.id)}</h3>
      <ul class="rec-list">
        {#each group.items as item (item.key)}
          {@const unknown = unknownInputs(item).length > 0}
          <li>
            <div class="rec-row">
              <div class="rec-text">
                <p class="rec-name">
                  <b>{localized(item.name)}</b>
                  <span class={"rec-sev sev-" + item.severity}>{label("rec.severity." + item.severity, item.severity)}</span>
                  {#if item.active}
                    <span class={item.rule_enabled === false ? "rec-off" : "rec-on"}>
                      {t(item.rule_enabled === false ? "rec.state.disabled" : "rec.state.active")}
                    </span>
                  {/if}
                </p>
                <p class="c-faint">{localized(item.explanation)}</p>
                {#each gapTexts(item) as text, i (i)}
                  <p class="rec-gap">▲ {text}</p>
                {/each}
                {#if unknown && !item.active}
                  <p class="rec-gap">{t("rec.newerConsole")}</p>
                {/if}
              </div>
              <span class="row-actions">
                {#if item.active}
                  <button
                    type="button"
                    class="copy-btn"
                    disabled={ro}
                    title={ro ? t("auth.needsAdmin") : undefined}
                    onclick={() => editActive(item)}
                  >{t("common.edit")}</button>
                  <button type="button" class="copy-btn" onclick={() => onShowRule?.(item.rule_id)}>{t("rec.viewRule")}</button>
                {:else if !unknown}
                  <button
                    type="button"
                    class="copy-btn"
                    id={"rec-activate-" + item.key}
                    disabled={ro}
                    title={ro ? t("auth.needsAdmin") : undefined}
                    aria-expanded={openKey === item.key}
                    onclick={() => (openKey = openKey === item.key ? "" : item.key)}
                  >{t("rec.activate")}</button>
                {/if}
              </span>
            </div>
            {#if openKey === item.key && !ro && !unknown}
              <ActivateTemplate template={item} {now} onClose={() => close(item.key)} onActivated={activated} onConflict={load} />
            {/if}
          </li>
        {/each}
      </ul>
    {/each}
  {/if}
{/if}

<style>
  .rec-intro {
    margin: 0 0 4px;
  }
  .rec-group {
    margin: 10px 0 2px;
    font-size: 10.5px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .rec-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .rec-list li {
    border-bottom: 1px solid var(--line);
    padding: 6px 0;
  }
  .rec-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 6px 12px;
  }
  .rec-text {
    flex: 1 1 260px;
    min-width: 0;
    font-size: 11.5px;
  }
  .rec-text p {
    margin: 1px 0;
  }
  .rec-name {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
  }
  .rec-sev {
    font-size: 10px;
    font-weight: 600;
    color: var(--muted);
  }
  .sev-critical {
    color: var(--fail);
  }
  .sev-high,
  .rec-off,
  .rec-gap {
    color: var(--warn);
  }
  .rec-on {
    color: var(--ok);
  }
</style>
