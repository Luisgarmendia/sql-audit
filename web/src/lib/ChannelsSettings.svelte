<script>
  import { onMount, untrack } from "svelte";
  import { ApiError, apiJSON } from "./api.js";
  import { fmtExact, fmtRelative } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import ChannelForm from "./ChannelForm.svelte";
  import { channelSummary, lastDeliveryByChannel, usedByText } from "./notificationChannels.js";

  let { refreshToken = 0 } = $props();

  let channels = $state(null);
  let deliveries = $state([]);
  let loadError = $state("");
  let loading = $state(true);
  let form = $state(null); // { channel } | null
  let busyId = $state("");
  let confirmDeleteId = $state("");
  let rowError = $state("");
  let testResults = $state({});
  let nowTick = $state(Date.now());
  let lastToken = untrack(() => refreshToken);

  let lastByChannel = $derived(lastDeliveryByChannel(deliveries));

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function load() {
    loading = true;
    loadError = "";
    try {
      channels = (await apiJSON("/api/notification-channels")) || [];
      try {
        const page = await apiJSON("/api/notification-deliveries?limit=200");
        deliveries = Array.isArray(page?.items) ? page.items : [];
      } catch {
        deliveries = []; // the last-delivery column is best effort
      }
    } catch (err) {
      loadError = t("channels.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    load();
    const id = setInterval(() => (nowTick = Date.now()), 15000);
    return () => clearInterval(id);
  });

  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(load);
    }
  });

  function saved() {
    form = null;
    load();
  }

  async function toggle(channel) {
    busyId = channel.id;
    rowError = "";
    try {
      const next = await apiJSON("/api/notification-channels/" + encodeURIComponent(channel.id), {
        method: "PATCH",
        body: { enabled: !channel.enabled },
      });
      channels = channels.map((item) => (item.id === channel.id ? { ...item, ...next } : item));
    } catch (err) {
      rowError = t("channels.toggleFailed") + ": " + errMsg(err);
    } finally {
      busyId = "";
    }
  }

  async function runTest(channel) {
    busyId = channel.id;
    rowError = "";
    try {
      const res = await apiJSON("/api/notification-channels/" + encodeURIComponent(channel.id) + "/test", {
        method: "POST",
      });
      testResults = { ...testResults, [channel.id]: res };
      load();
    } catch (err) {
      testResults = { ...testResults, [channel.id]: null };
      rowError = t("channels.testFailed") + ": " + errMsg(err);
    } finally {
      busyId = "";
    }
  }

  async function remove(channel) {
    busyId = channel.id;
    rowError = "";
    try {
      await apiJSON("/api/notification-channels/" + encodeURIComponent(channel.id), { method: "DELETE" });
      confirmDeleteId = "";
      load();
    } catch (err) {
      confirmDeleteId = "";
      if (err instanceof ApiError && err.status === 409) {
        const users = usedByText(err.used_by, t);
        rowError = users
          ? t("channels.inUse", { name: channel.name, users })
          : t("channels.deleteFailed") + ": " + err.message;
      } else {
        rowError = t("channels.deleteFailed") + ": " + errMsg(err);
      }
    } finally {
      busyId = "";
    }
  }

  function statusLabel(status) {
    return ["sent", "failed", "suppressed"].includes(status) ? t("channels.status." + status) : status;
  }
</script>

<div class="section-head">
  <h2 class="section-title">{t("channels.title")}</h2>
  {#if !form}
    <button type="button" class="copy-btn primary" onclick={() => (form = { channel: null })}>{t("channels.new")}</button>
  {/if}
</div>
<section class="panel ch-panel" aria-busy={loading}>
  <p class="form-hint">{t("channels.intro")}</p>
  {#if loadError}
    <div class="error-banner" role="alert">
      <span>{loadError}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {/if}
  {#if form}
    {#key form.channel?.id ?? "new"}
      <ChannelForm channel={form.channel} onClose={() => (form = null)} onSaved={saved} />
    {/key}
  {/if}
  {#if rowError}<p class="form-error" role="alert">{rowError}</p>{/if}
  {#if channels === null && loading}
    <p class="c-faint" role="status">{t("common.loading")}</p>
  {:else if channels}
    {#if channels.length === 0}
      <p class="c-faint">{t("channels.none")}</p>
    {:else}
      <div class="table-wrap">
        <table class="deck">
          <caption class="sr-only">{t("channels.caption")}</caption>
          <thead>
            <tr>
              <th>{t("channels.thName")}</th>
              <th>{t("channels.thType")}</th>
              <th>{t("channels.thDestination")}</th>
              <th>{t("channels.thEnabled")}</th>
              <th>{t("channels.thLast")}</th>
              <th class="col-actions">{t("channels.thActions")}</th>
            </tr>
          </thead>
          <tbody>
            {#each channels as channel (channel.id)}
              {@const summary = channelSummary(channel)}
              {@const last = lastByChannel[channel.id]}
              {@const result = testResults[channel.id]}
              <tr class:c-faint={!channel.enabled}>
                <td class="c-action">{channel.name}</td>
                <td>{t("channels.type." + channel.type)}</td>
                <td class="c-dim">
                  {#if summary.kind === "recipients"}{summary.text}
                  {:else if summary.kind === "url"}{summary.host
                      ? t("channels.urlConfigured", { host: summary.host })
                      : t("channels.urlConfiguredNoHost")}
                  {:else}{t("channels.noDestination")}{/if}
                </td>
                <td>
                  <button
                    type="button"
                    class={"toggle " + (channel.enabled ? "on" : "off")}
                    role="switch"
                    aria-checked={channel.enabled}
                    aria-label={t("channels.toggleAria", { name: channel.name })}
                    disabled={busyId === channel.id}
                    onclick={() => toggle(channel)}
                  >{channel.enabled ? t("common.on") : t("common.off")}</button>
                </td>
                <td>
                  {#if last}
                    <span class={"dlv " + last.status}>{statusLabel(last.status)}</span>
                    <time class="c-faint" datetime={last.created_at} title={fmtExact(last.created_at)}>{fmtRelative(last.created_at, nowTick)}</time>
                  {:else}
                    <span class="c-faint">{t("channels.lastNone")}</span>
                  {/if}
                </td>
                <td class="col-actions">
                  <span class="row-actions">
                    <button type="button" class="copy-btn" disabled={busyId === channel.id} onclick={() => runTest(channel)}>
                      {busyId === channel.id ? t("channels.testing") : t("channels.test")}
                    </button>
                    <button type="button" class="copy-btn" onclick={() => (form = { channel })}>{t("channels.edit")}</button>
                    {#if confirmDeleteId === channel.id}
                      <span role="group" aria-label={t("channels.deleteConfirm", { name: channel.name })}>
                        <button type="button" class="copy-btn danger" disabled={busyId === channel.id} onclick={() => remove(channel)}>{t("common.confirm")}</button>
                        <button type="button" class="copy-btn" onclick={() => (confirmDeleteId = "")}>{t("common.cancel")}</button>
                      </span>
                    {:else}
                      <button type="button" class="copy-btn danger" onclick={() => (confirmDeleteId = channel.id)}>{t("channels.delete")}</button>
                    {/if}
                  </span>
                </td>
              </tr>
              {#if result}
                <tr>
                  <td colspan="6" role="status" class={result.status === "sent" ? "form-ok" : "form-error"}>
                    {t("channels.testResult", {
                      name: channel.name,
                      status: statusLabel(result.status),
                      category: result.category,
                      message: result.message || "",
                    })}
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>

<style>
  .ch-panel {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .dlv {
    font-weight: 600;
    margin-right: 6px;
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
