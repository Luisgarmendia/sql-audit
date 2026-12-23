<script>
  import { GROUP_BY_FIELDS, PREVIEW_RANGES } from "./constants.js";
  import { fmtClock, fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";

  const GROUP_BY_VALUES = new Set(GROUP_BY_FIELDS.map((field) => field.value));
  const MAX_GROUPS = 10;
  const MAX_SAMPLES = 5;

  let {
    preview = null,
    loading = false,
    error = "",
    range = "24h",
    onRange,
    onRefresh,
    refreshDisabled = false,
    disabledMessage = "",
    now = Date.now(),
  } = $props();

  function groupKeyLabel(key) {
    if (key === null || key === undefined) return "—";
    if (typeof key === "string") {
      try {
        const parsed = JSON.parse(key);
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          return groupKeyLabel(parsed);
        }
      } catch {
        /* plain string key */
      }
      return key || "—";
    }
    if (typeof key !== "object") return String(key);
    const entries = Object.entries(key);
    if (entries.length === 0) return "—";
    return entries
      .map(([name, value]) => {
        const label = GROUP_BY_VALUES.has(name) ? t("groupBy." + name) : name;
        const shown = value === null || value === undefined || value === "" ? "—" : String(value);
        return label + "=" + shown;
      })
      .join(" · ");
  }

  let groups = $derived.by(() => {
    const rows = Array.isArray(preview?.groups) ? [...preview.groups] : [];
    rows.sort((a, b) => {
      const ab = a?.breaching ? 1 : 0;
      const bb = b?.breaching ? 1 : 0;
      if (ab !== bb) return bb - ab;
      const ac = Number(a?.count) || 0;
      const bc = Number(b?.count) || 0;
      if (ac !== bc) return bc - ac;
      return String(b?.last_at || "").localeCompare(String(a?.last_at || ""));
    });
    return rows;
  });
  let visibleGroups = $derived(groups.slice(0, MAX_GROUPS));
  let hiddenGroups = $derived(Math.max(0, groups.length - MAX_GROUPS));
  let samples = $derived(
    Array.isArray(preview?.sample) ? preview.sample.slice(0, MAX_SAMPLES) : []
  );
  let breachingCount = $derived.by(() => {
    const raw = preview?.breaching_groups;
    if (Array.isArray(raw)) return raw.length;
    if (raw === undefined || raw === null) {
      return groups.filter((group) => group?.breaching).length;
    }
    const n = Number(raw);
    return Number.isFinite(n) ? n : 0;
  });
</script>

<div class="alarm-preview" aria-busy={loading}>
  <div class="preview-toolbar">
    <div class="preview-ranges" role="group" aria-label={t("alarmPreview.rangeAria")}>
      {#each PREVIEW_RANGES as r (r)}
        <button
          type="button"
          class="preview-range"
          aria-pressed={range === r}
          onclick={() => onRange?.(r)}
        >{t("rangeShort." + r)}</button>
      {/each}
    </div>
    {#if onRefresh}
      <button
        type="button"
        class="copy-btn"
        disabled={loading || refreshDisabled}
        onclick={onRefresh}
      >{loading ? t("alarmPreview.loading") : t("alarmPreview.refresh")}</button>
    {/if}
  </div>

  {#if error}
    <div class="error-banner preview-state" role="alert">
      <span>{error}</span>
      {#if onRefresh}
        <button type="button" class="copy-btn" onclick={onRefresh} disabled={loading}>
          {t("common.retry")}
        </button>
      {/if}
    </div>
  {:else if disabledMessage}
    <p class="c-faint preview-state">{disabledMessage}</p>
  {:else if loading}
    <p class="c-faint preview-state" role="status">{t("alarmPreview.loading")}</p>
  {:else if preview}
    <p class="preview-headline">
      {t("alarmPreview.headline", {
        matched: fmtNumber(preview.matched || 0),
        total: fmtNumber(preview.total || 0),
        range: t("alarmPreview.inRange." + range),
      })}
    </p>
    {#if breachingCount > 0}
      <p class="preview-breaching">
        {t("alarmPreview.breaching", { count: fmtNumber(breachingCount) })}
      </p>
    {/if}

    <h3 class="preview-subtitle">{t("alarmPreview.groupsTitle")}</h3>
    {#if groups.length === 0}
      <p class="c-faint preview-state">{t("alarmPreview.noGroups")}</p>
    {:else}
      <ul class="preview-groups">
        {#each visibleGroups as group, index (index)}
          <li class="preview-group" class:is-breaching={group?.breaching}>
            <span class="preview-group-key mono" title={groupKeyLabel(group?.key)}>
              {groupKeyLabel(group?.key)}
            </span>
            <span class="preview-group-count">{fmtNumber(group?.count || 0)}</span>
            <time
              class="c-faint preview-group-time"
              datetime={group?.last_at || ""}
              title={fmtExact(group?.last_at)}
            >
              {fmtRelative(group?.last_at, now)}
            </time>
            <span class={"preview-badge " + (group?.breaching ? "breach" : "below")}>
              {group?.breaching ? t("alarmPreview.wouldFire") : t("alarmPreview.belowThreshold")}
            </span>
          </li>
        {/each}
      </ul>
      {#if hiddenGroups > 0}
        <p class="c-faint preview-more">{t("alarmPreview.more", { n: fmtNumber(hiddenGroups) })}</p>
      {/if}
    {/if}

    <h3 class="preview-subtitle">{t("alarmPreview.samples")}</h3>
    {#if samples.length === 0}
      <p class="c-faint preview-state">{t("alarmPreview.noSamples")}</p>
    {:else}
      <div class="preview-samples-wrap">
        <table class="preview-samples">
          <thead>
            <tr>
              <th>{t("alarmPreview.thTime")}</th>
              <th>{t("alarmPreview.thInstance")}</th>
              <th>{t("alarmPreview.thDatabase")}</th>
              <th>{t("alarmPreview.thAction")}</th>
              <th>{t("alarmPreview.thPrincipal")}</th>
            </tr>
          </thead>
          <tbody>
            {#each samples as ev, index (ev?.id ?? index)}
              <tr>
                <td class="c-time">
                  <time
                    datetime={ev?.occurred_at || ""}
                    title={fmtExact(ev?.occurred_at) + " · " + fmtRelative(ev?.occurred_at, now)}
                  >{fmtClock(ev?.occurred_at)}</time>
                </td>
                <td class="c-dim">{ev?.instance_id || "—"}</td>
                <td class={ev?.database_name ? "c-dim" : "c-server"}>
                  {ev?.database_name || t("common.server")}
                </td>
                <td class="c-action">{ev?.action || "—"}</td>
                <td class="c-principal">{ev?.principal || "—"}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {:else}
    <p class="c-faint preview-state">{t("alarmPreview.prompt")}</p>
  {/if}
</div>
