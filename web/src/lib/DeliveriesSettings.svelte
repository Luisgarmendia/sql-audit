<script>
  import { onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { DELIVERY_SOURCES, DELIVERY_STATUSES, deliveriesQuery } from "./notificationChannels.js";

  let { refreshToken = 0 } = $props();

  const PAGE_SIZE = 25;
  let status = $state("");
  let channelId = $state("");
  let source = $state("");
  let page = $state(0);
  let items = $state(null);
  let total = $state(0);
  let channels = $state([]);
  let loading = $state(true);
  let loadError = $state("");
  let nowTick = $state(Date.now());
  let seq = 0;
  let lastToken = untrack(() => refreshToken);

  let pages = $derived(Math.max(1, Math.ceil(total / PAGE_SIZE)));

  async function load() {
    const mine = ++seq;
    loading = true;
    loadError = "";
    try {
      const data = await apiJSON(
        "/api/notification-deliveries" + deliveriesQuery({ status, channelId, source, page, pageSize: PAGE_SIZE })
      );
      if (mine !== seq) return;
      items = Array.isArray(data?.items) ? data.items : [];
      total = Number.isFinite(data?.total) ? data.total : items.length;
    } catch (err) {
      if (mine !== seq) return;
      loadError = t("deliveries.loadFailed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (mine === seq) loading = false;
    }
  }

  async function loadChannels() {
    try {
      channels = (await apiJSON("/api/notification-channels")) || [];
    } catch {
      channels = [];
    }
  }

  function setFilter(patch) {
    if ("status" in patch) status = patch.status;
    if ("channelId" in patch) channelId = patch.channelId;
    if ("source" in patch) source = patch.source;
    page = 0;
    load();
  }

  function go(next) {
    page = Math.min(Math.max(0, next), pages - 1);
    load();
  }

  onMount(() => {
    load();
    loadChannels();
    const id = setInterval(() => (nowTick = Date.now()), 15000);
    return () => clearInterval(id);
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(() => {
        load();
        loadChannels();
      });
    }
  });
</script>

<div class="section-head">
  <h2 class="section-title">{t("deliveries.title")}</h2>
</div>
<section class="panel dl-panel" aria-busy={loading}>
  <p class="form-hint">{t("deliveries.intro")}</p>
  <div class="dl-filters">
    <label class="fld">
      <span>{t("deliveries.filterStatus")}</span>
      <select value={status} onchange={(e) => setFilter({ status: e.currentTarget.value })}>
        <option value="">{t("deliveries.all")}</option>
        {#each DELIVERY_STATUSES as item (item)}<option value={item}>{t("channels.status." + item)}</option>{/each}
      </select>
    </label>
    <label class="fld">
      <span>{t("deliveries.filterChannel")}</span>
      <select value={channelId} onchange={(e) => setFilter({ channelId: e.currentTarget.value })}>
        <option value="">{t("deliveries.all")}</option>
        {#each channels as channel (channel.id)}<option value={channel.id}>{channel.name}</option>{/each}
      </select>
    </label>
    <label class="fld">
      <span>{t("deliveries.filterSource")}</span>
      <select value={source} onchange={(e) => setFilter({ source: e.currentTarget.value })}>
        <option value="">{t("deliveries.all")}</option>
        {#each DELIVERY_SOURCES as item (item)}<option value={item}>{t("channels.source." + item)}</option>{/each}
      </select>
    </label>
    <button type="button" class="copy-btn" onclick={load}>{t("common.refresh")}</button>
  </div>
  {#if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {/if}
  {#if items === null && loading}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else if items}
    {#if items.length === 0}
      <p class="c-faint">{t("deliveries.none")}</p>
    {:else}
      <div class="table-wrap">
        <table class="deck">
          <caption class="sr-only">{t("deliveries.caption")}</caption>
          <thead>
            <tr>
              <th>{t("deliveries.thWhen")}</th>
              <th>{t("deliveries.thChannel")}</th>
              <th>{t("deliveries.thSource")}</th>
              <th>{t("deliveries.thStatus")}</th>
              <th>{t("deliveries.thCategory")}</th>
              <th>{t("deliveries.thMessage")}</th>
              <th>{t("deliveries.thAttempts")}</th>
            </tr>
          </thead>
          <tbody>
            {#each items as item (item.id)}
              <tr>
                <td><time datetime={item.created_at} title={fmtExact(item.created_at)}>{fmtRelative(item.created_at, nowTick)}</time></td>
                <td>{item.channel_name || t("deliveries.deletedChannel")}</td>
                <td class="c-dim">{DELIVERY_SOURCES.includes(item.source) ? t("channels.source." + item.source) : item.source}</td>
                <td><span class={"dlv " + item.status}>{DELIVERY_STATUSES.includes(item.status) ? t("channels.status." + item.status) : item.status}</span></td>
                <td class="c-dim">{item.category || "—"}</td>
                <td class="c-dim">{item.message || "—"}</td>
                <td class="c-dim">{item.attempts ?? "—"}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <div class="pager">
        <span class="pager-info">
          {t("pager.info", {
            start: fmtNumber(page * PAGE_SIZE + 1),
            end: fmtNumber(page * PAGE_SIZE + items.length),
            total: fmtNumber(total),
            page: page + 1,
            pages,
            limit: PAGE_SIZE,
          })}
        </span>
        <div class="pager-buttons">
          <button type="button" class="copy-btn" disabled={page <= 0} onclick={() => go(page - 1)}>{t("pager.prev")}</button>
          <button type="button" class="copy-btn" disabled={page >= pages - 1} onclick={() => go(page + 1)}>{t("pager.next")}</button>
        </div>
      </div>
    {/if}
  {/if}
</section>

<style>
  .dl-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .dl-filters {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 8px 14px;
  }
  .dlv {
    font-weight: 600;
  }
  .dlv.sent {
    color: var(--ok);
  }
  .dlv.failed {
    color: var(--fail);
  }
  .dlv.suppressed {
    color: var(--warn);
  }
</style>
