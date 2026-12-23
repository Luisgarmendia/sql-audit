<script>
  import { onMount } from "svelte";
  import { apiJSON } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtZoned, knownZone } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { filterZones, offsetLabel, platformZone, savePlatformZone } from "./platformZone.svelte.js";

  let viewer = $derived(isViewer());
  let zones = $state([]);
  let query = $state("");
  // "" follows the saved zone, so a change made elsewhere shows up.
  let picked = $state("");
  let saving = $state(false);
  let loadError = $state("");
  let saveError = $state("");
  let saveNotice = $state("");
  let now = $state(Date.now());

  let chosen = $derived(picked || platformZone.zone);
  let matches = $derived(filterZones(zones, query));
  let offset = $derived(zones.find((zone) => zone.name === chosen)?.offset_seconds);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function load() {
    loadError = "";
    try {
      zones = await apiJSON("/api/timezones");
    } catch (err) {
      loadError = t("zone.loadFailed") + ": " + errMsg(err);
    }
  }

  onMount(() => {
    load();
    const id = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(id);
  });

  function pick(value) {
    picked = value;
    saveError = "";
    saveNotice = "";
  }

  async function save(event) {
    event.preventDefault();
    saveError = "";
    saveNotice = "";
    saving = true;
    try {
      await savePlatformZone(chosen);
      picked = "";
      saveNotice = t("zone.saved");
    } catch (err) {
      saveError = t("zone.saveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }
</script>

{#if platformZone.status === "ready"}
  <div class="section-head">
    <h2 class="section-title">{t("zone.title")}</h2>
  </div>
  <section class="panel zone-panel">
    <p class="form-hint">{t("zone.help")}</p>
    {#if loadError}
      <div class="error-banner" role="alert">
        <span>{loadError}</span>
        <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
      </div>
    {/if}
    <form class="form-grid" onsubmit={save} novalidate>
      {#if !viewer}
        <label class="fld">
          <span>{t("zone.search")}</span>
          <input type="search" bind:value={query} autocomplete="off" spellcheck="false" placeholder="America/…" />
        </label>
        <label class="fld">
          <span>{t("zone.list")}</span>
          <select size="6" value={chosen} onchange={(event) => pick(event.currentTarget.value)}>
            {#each matches as zone (zone.name)}
              <option value={zone.name}>{zone.name} ({offsetLabel(zone.offset_seconds)})</option>
            {/each}
          </select>
          {#if zones.length && !matches.length}<small>{t("zone.noMatches")}</small>{/if}
        </label>
      {/if}
      <p class="wide zone-now">
        {t("zone.now", {
          zone: chosen,
          time: fmtZoned(now, knownZone(chosen)),
          offset: offset === undefined ? "—" : offsetLabel(offset),
        })}
      </p>
      {#if viewer}
        <p class="wide form-hint">{t("auth.needsAdmin")}</p>
      {:else}
        <div class="form-actions wide">
          <button type="submit" class="copy-btn primary" disabled={saving || chosen === platformZone.zone}>
            {saving ? t("server.saving") : t("common.save")}
          </button>
        </div>
      {/if}
    </form>
    {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
    {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}
  </section>
{/if}

<style>
  .zone-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .zone-now {
    margin: 0;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
</style>
