<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { t } from "./i18n.svelte.js";
  import ChannelPicker from "./ChannelPicker.svelte";

  let { refreshToken = 0 } = $props();

  let channels = $state([]);
  let selected = $state([]);
  let loading = $state(true);
  let loadError = $state("");
  let saving = $state(false);
  let saveError = $state("");
  let saveNotice = $state("");
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function load() {
    loading = true;
    loadError = "";
    try {
      const [list, health] = await Promise.all([
        apiJSON("/api/notification-channels"),
        apiJSON("/api/settings/health"),
      ]);
      channels = list || [];
      selected = Array.isArray(health?.channel_ids) ? health.channel_ids : [];
    } catch (err) {
      loadError = t("healthSettings.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(load);

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      load();
    }
  });

  async function save(event) {
    event.preventDefault();
    saveError = "";
    saveNotice = "";
    saving = true;
    try {
      const res = await apiJSON("/api/settings/health", { method: "PUT", body: { channel_ids: selected } });
      selected = Array.isArray(res?.channel_ids) ? res.channel_ids : selected;
      saveNotice = t("healthSettings.saved");
    } catch (err) {
      saveError = t("healthSettings.saveFailed") + ": " + errMsg(err);
    } finally {
      saving = false;
    }
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("healthSettings.title")}</h2>
</div>
<section class="panel hs-panel" aria-busy={loading}>
  <p class="form-hint">{t("healthSettings.intro")}</p>
  {#if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {:else if loading}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else}
    <form onsubmit={save} novalidate>
      <ChannelPicker
        {channels}
        {selected}
        idPrefix="health-picker"
        legend={t("healthSettings.channels")}
        onChange={(ids) => (selected = ids)}
      />
      <div class="form-actions">
        <button type="submit" class="copy-btn primary" disabled={saving}>
          {saving ? t("server.saving") : t("healthSettings.save")}
        </button>
      </div>
    </form>
    {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
    {#if saveNotice}<p class="form-ok" role="status">{saveNotice}</p>{/if}
  {/if}
</section>

<style>
  .hs-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
</style>
