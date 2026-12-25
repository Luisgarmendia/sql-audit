<script>
  import { untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { categoryLabel } from "./constants.js";
  import { displayZone, fmtClock, fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import { localeTag, t } from "./i18n.svelte.js";
  import EventDrawer from "./EventDrawer.svelte";
  import {
    TIMELINE_LIMIT,
    TIMELINE_RANGES,
    buildTimelinePath,
    groupTimelineDays,
    timelineDayLabel,
    validateTimelineFilters,
  } from "./timeline.js";

  let { filters = {}, page = 1, now = Date.now(), instances = [], refreshToken = 0, onChange, onPage } = $props();

  let principal = $state(untrack(() => filters.principal || ""));
  let clientHost = $state(untrack(() => filters.client_host || ""));
  let result = $state(null);
  let loading = $state(false);
  let error = $state("");
  let selectedId = $state(null);
  let seq = 0;

  let validation = $derived(validateTimelineFilters(filters));
  let zone = $derived(displayZone() || "UTC");
  let days = $derived(result ? groupTimelineDays(result.items, zone) : []);
  let total = $derived(result?.total ?? 0);
  let limit = $derived(result?.limit || TIMELINE_LIMIT);
  let pages = $derived(Math.max(1, Math.ceil(total / limit)));
  let start = $derived(total > 0 ? (page - 1) * limit + 1 : 0);
  let end = $derived(result && result.items.length ? Math.min(start + result.items.length - 1, total) : start);
  let instanceOptions = $derived.by(() => {
    const options = (instances || []).map((inst) => ({ id: inst.id, name: inst.name || inst.id }));
    if (filters.instance && !options.some((option) => option.id === filters.instance)) {
      options.push({ id: filters.instance, name: filters.instance });
    }
    return options;
  });

  async function load() {
    if (validateTimelineFilters(filters)) {
      seq++;
      result = null;
      loading = false;
      error = "";
      return;
    }
    const mine = ++seq;
    loading = true;
    error = "";
    try {
      const data = await apiJSON(
        buildTimelinePath(filters, {
          limit: TIMELINE_LIMIT,
          offset: (Math.max(1, page) - 1) * TIMELINE_LIMIT,
        })
      );
      if (mine !== seq) return;
      result = data || { items: [], total: 0, limit: TIMELINE_LIMIT, offset: 0, truncated: false };
      loading = false;
      if (selectedId && !result.items.some((item) => item.id === selectedId)) selectedId = null;
    } catch (err) {
      if (mine !== seq) return;
      result = null;
      loading = false;
      error = t("timeline.unable") + ": " + (err instanceof Error ? err.message : String(err));
    }
  }

  $effect(() => {
    const nextPrincipal = filters.principal || "";
    const nextHost = filters.client_host || "";
    void filters.instance;
    void filters.range;
    void page;
    void refreshToken;
    untrack(() => {
      if (principal !== nextPrincipal) principal = nextPrincipal;
      if (clientHost !== nextHost) clientHost = nextHost;
      load();
    });
  });

  function submit(event) {
    event?.preventDefault?.();
    const nextPrincipal = principal.trim();
    const nextHost = clientHost.trim();
    onChange?.({ principal: nextPrincipal, client_host: nextHost });
  }

  function changeInstance(value) {
    onChange?.({ instance: value });
  }

  function changeRange(value) {
    onChange?.({ range: value });
  }

  function activateRow(item) {
    if (!item) return;
    selectedId = selectedId === item.id ? null : item.id;
  }

  function rowKeydown(event, item) {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    event.stopPropagation();
    activateRow(item);
  }

  function setPage(next) {
    if (!onPage || next < 1 || next > pages) return;
    onPage(next);
  }
</script>

<section class="content timeline" aria-busy={loading}>
  <form class="section-head timeline-controls" onsubmit={submit} novalidate>
    <label class="f">
      <span class="f-label">{t("timeline.principal")}</span>
      <input bind:value={principal} placeholder={t("timeline.principalPlaceholder")} aria-label={t("timeline.principal")} />
    </label>
    <label class="f">
      <span class="f-label">{t("timeline.clientHost")}</span>
      <input bind:value={clientHost} placeholder={t("timeline.clientHostPlaceholder")} aria-label={t("timeline.clientHost")} />
    </label>
    <label class="f">
      <span class="f-label">{t("timeline.instance")}</span>
      <select value={filters.instance || ""} onchange={(event) => changeInstance(event.currentTarget.value)}>
        <option value="">{t("timeline.allInstances")}</option>
        {#each instanceOptions as inst (inst.id)}
          <option value={inst.id}>{inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id}</option>
        {/each}
      </select>
    </label>
    <label class="f">
      <span class="f-label">{t("timeline.range")}</span>
      <select value={filters.range || "24h"} onchange={(event) => changeRange(event.currentTarget.value)}>
        {#each TIMELINE_RANGES as value (value)}<option {value}>{t("range." + value)}</option>{/each}
      </select>
    </label>
    <button type="submit" class="copy-btn primary">{t("timeline.search")}</button>
  </form>

  {#if validation}
    <p class="form-error" role="alert">{t(validation)}</p>
  {:else if error}
    <div class="error-banner" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
    </div>
  {:else if loading && !result}
    <p class="c-faint" role="status">{t("timeline.loading")}</p>
  {:else if result && result.items.length === 0}
    <p class="c-faint">{t("timeline.empty")}</p>
  {:else if result}
    {#if result.truncated}
      <p class="timeline-truncated" role="status">
        {t("timeline.truncated", { shown: fmtNumber(result.items.length), total: fmtNumber(total) })}
      </p>
    {/if}
    <div class="table-wrap">
      <table class="deck timeline-deck">
        <caption class="sr-only">{t("timeline.caption")}</caption>
        <thead>
          <tr>
            <th scope="col">{t("timeline.thTime")}</th>
            <th scope="col">{t("timeline.thInstance")}</th>
            <th scope="col">{t("timeline.thDatabase")}</th>
            <th scope="col">{t("timeline.thCategory")}</th>
            <th scope="col">{t("timeline.thAction")}</th>
            <th scope="col">{t("timeline.thPrincipal")}</th>
            <th scope="col">{t("timeline.thHost")}</th>
            <th scope="col">{t("timeline.thObject")}</th>
            <th scope="col">{t("timeline.thResult")}</th>
          </tr>
        </thead>
        <tbody>
          {#each days as group (group.day)}
            <tr class="timeline-day-row">
              <th colspan="9" scope="colgroup">
                <span class="timeline-day">{timelineDayLabel(group.day, localeTag())}</span>
              </th>
            </tr>
            {#each group.items as item (item.id)}
              <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
              <tr
                class="timeline-row event-row"
                class:is-selected={selectedId === item.id}
                data-row={item.id}
                tabindex="0"
                aria-expanded={selectedId === item.id ? "true" : "false"}
                aria-controls={selectedId === item.id ? "detail-" + item.id : undefined}
                onclick={() => activateRow(item)}
                onkeydown={(event) => rowKeydown(event, item)}
              >
                <td class="c-time">
                  <time
                    datetime={item.occurred_at}
                    title={fmtExact(item.occurred_at) + " · " + fmtRelative(item.occurred_at, now)}
                  >{fmtClock(item.occurred_at)}</time>
                </td>
                <td>{item.instance_id || "—"}</td>
                <td class={item.database_name ? "" : "c-server"}>{item.database_name || t("common.server")}</td>
                <td><span class={"cat-tag cat-" + item.category}>{categoryLabel(item.category)}</span></td>
                <td class="c-action">{item.action || "—"}</td>
                <td class="c-principal">{item.principal || "—"}</td>
                <td class="c-dim">{item.client_host || "—"}</td>
                <td>{item.object_name || "—"}</td>
                <td>
                  <span class={"result " + (item.success ? "ok" : "fail")}>
                    {item.success ? t("outcome.success") : t("outcome.failed")}
                  </span>
                </td>
              </tr>
              {#if selectedId === item.id}
                <EventDrawer event={item} loading={false} error="" {now} />
              {/if}
            {/each}
          {/each}
        </tbody>
      </table>
    </div>
    {#if total > 0}
      <div class="note pager">
        <span class="pager-info">
          {t("timeline.pager", {
            start: fmtNumber(start),
            end: fmtNumber(end),
            total: fmtNumber(total),
            page,
            pages,
          })}
        </span>
        <div class="pager-buttons">
          <button type="button" class="copy-btn" disabled={page <= 1} onclick={() => setPage(page - 1)}>
            {t("pager.prev")}
          </button>
          <button type="button" class="copy-btn" disabled={page >= pages} onclick={() => setPage(page + 1)}>
            {t("pager.next")}
          </button>
        </div>
      </div>
    {/if}
  {/if}
</section>
