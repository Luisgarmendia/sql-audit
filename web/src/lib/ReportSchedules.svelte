<script>
  import { onMount, untrack } from "svelte";
  import { apiDownload, apiJSON, downloadBlob } from "./api.js";
  import { isViewer } from "./auth.svelte.js";
  import { fmtExact, fmtZoned, knownZone } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { platformZone } from "./platformZone.svelte.js";
  import { scheduleLatestPath, scheduleListPath, schedulePath } from "./reportSchedules.js";
  import ReportScheduleForm from "./ReportScheduleForm.svelte";

  let { instances = [], refreshToken = 0 } = $props();

  let zone = $derived(knownZone(platformZone.zone || "America/Tegucigalpa"));
  let viewer = $derived(isViewer());

  let schedules = $state(null);
  let loading = $state(true);
  let error = $state("");
  let channels = $state([]);
  let channelsError = $state("");
  let actionError = $state("");
  let notice = $state("");
  let formOpen = $state(false);
  let editing = $state(null);
  let confirmId = $state(null);
  let busyId = $state(null);
  let lastToken = untrack(() => refreshToken);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadSchedules() {
    loading = true;
    try {
      const rows = await apiJSON(scheduleListPath());
      schedules = Array.isArray(rows) ? rows : [];
      error = "";
    } catch (err) {
      error = t("schedules.loadFailed") + ": " + errMsg(err);
    } finally {
      loading = false;
    }
  }

  async function loadChannels() {
    if (viewer) return;
    try {
      const rows = await apiJSON("/api/notification-channels");
      channels = Array.isArray(rows) ? rows : [];
      channelsError = "";
    } catch (err) {
      if (err?.status === 403) return;
      channelsError = t("schedules.loadChannelsFailed") + ": " + errMsg(err);
    }
  }

  function reload() {
    loadSchedules();
    loadChannels();
  }

  onMount(reload);
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(reload);
    }
  });

  function kindLabel(kind) {
    const key = "schedules.kind." + kind;
    const text = t(key);
    return text === key ? kind : text;
  }

  function rangeText(range) {
    return t("range." + range);
  }

  function cadenceText(schedule) {
    const time = schedule.time_of_day || "";
    if (schedule.cadence === "weekly") {
      const day = Number(schedule.weekday);
      const dayText = Number.isInteger(day) && day >= 0 && day <= 6
        ? t("schedules.weekday." + day)
        : "";
      return [t("schedules.cadence.weekly"), dayText, time].filter(Boolean).join(" ");
    }
    return [t("schedules.cadence.daily"), time].filter(Boolean).join(" ");
  }

  function channelText(schedule) {
    const ids = Array.isArray(schedule.channel_ids) ? schedule.channel_ids : [];
    if (ids.length === 0) return t("schedules.noChannels");
    const byId = new Map((channels || []).map((channel) => [channel.id, channel.name]));
    return ids.map((id) => byId.get(id) || id).join(", ");
  }

  function openNew() {
    if (viewer) return;
    actionError = "";
    notice = "";
    editing = null;
    formOpen = true;
  }

  function openEdit(schedule) {
    if (viewer) return;
    actionError = "";
    notice = "";
    editing = schedule;
    formOpen = true;
  }

  function closeForm() {
    formOpen = false;
    editing = null;
  }

  function formSaved(saved) {
    const savedName = saved?.name || editing?.name || "";
    closeForm();
    notice = t("schedules.saved", { name: savedName });
    loadSchedules();
  }

  async function toggleSchedule(schedule) {
    if (viewer || busyId) return;
    actionError = "";
    notice = "";
    busyId = schedule.id;
    try {
      await apiJSON(schedulePath(schedule.id), {
        method: "PUT",
        body: { enabled: !schedule.enabled },
      });
      await loadSchedules();
    } catch (err) {
      actionError = t("schedules.actionFailed") + ": " + errMsg(err);
    } finally {
      busyId = null;
    }
  }

  async function deleteSchedule(target) {
    if (viewer || !target) return;
    actionError = "";
    notice = "";
    confirmId = null;
    try {
      await apiJSON(schedulePath(target.id), { method: "DELETE" });
      notice = t("schedules.deleted");
      await loadSchedules();
    } catch (err) {
      actionError = t("schedules.actionFailed") + ": " + errMsg(err);
    }
  }

  async function downloadLatest(schedule) {
    if (!schedule?.last_file) return;
    actionError = "";
    notice = "";
    try {
      const { blob, filename } = await apiDownload(scheduleLatestPath(schedule.id));
      const fallback = "report-" + schedule.id + "." + (schedule.format || "bin");
      const saved = await downloadBlob(filename || fallback, blob);
      notice = t("schedules.downloaded", { file: saved?.filename || filename || fallback });
    } catch (err) {
      actionError = t("schedules.downloadFailed") + ": " + errMsg(err);
    }
  }
</script>

<section class="schedules" aria-labelledby="schedules-title">
  <div class="section-head">
    <h2 id="schedules-title" class="section-title">{t("schedules.title")}</h2>
    <span class="section-tools">
      <span class="form-hint">{t("reports.zoneNote", { zone })}</span>
      <button
        type="button"
        class="copy-btn primary"
        disabled={viewer}
        title={viewer ? t("auth.needsAdmin") : undefined}
        onclick={openNew}
      >{t("schedules.new")}</button>
    </span>
  </div>
  <p class="form-hint">{t("schedules.intro")}</p>

  {#if actionError}
    <div class="error-banner" role="alert">
      <span>{actionError}</span>
      <button type="button" class="copy-btn" onclick={() => (actionError = "")}>{t("common.dismiss")}</button>
    </div>
  {/if}
  {#if notice}
    <div class="error-banner notice" role="status">
      <span>{notice}</span>
      <button type="button" class="copy-btn" onclick={() => (notice = "")}>{t("common.dismiss")}</button>
    </div>
  {/if}

  {#if formOpen}
    {#key editing?.id || "new"}
      <ReportScheduleForm
        schedule={editing}
        {channels}
        channelsError={channelsError}
        {instances}
        onClose={closeForm}
        onSaved={formSaved}
      />
    {/key}
  {/if}

  {#if error}
    <div class="error-banner" role="alert">
      <span>{error}</span>
      <button type="button" class="copy-btn" onclick={loadSchedules}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if loading && schedules === null}
    <p class="note" role="status">{t("schedules.loading")}</p>
  {:else if schedules && schedules.length === 0}
    <div class="empty-row schedule-empty">
      <p>{t("schedules.empty")}</p>
      <p class="form-hint">{t("schedules.emptyHint")}</p>
    </div>
  {:else if schedules}
    <ul class="schedule-list" aria-label={t("schedules.title")}>
      {#each schedules as schedule (schedule.id)}
        <li class="schedule-card">
          <div class="schedule-main">
            <b class="schedule-name">{schedule.name}</b>
            <span class="schedule-tag">{kindLabel(schedule.kind)}</span>
            <span class="schedule-tag">{rangeText(schedule.range)}</span>
            <span class="schedule-tag">{t("schedules.format." + schedule.format)}</span>
          </div>
          <dl class="schedule-facts">
            <div><dt>{t("schedules.cadence")}</dt><dd>{cadenceText(schedule)}</dd></div>
            <div><dt>{t("schedules.channels")}</dt><dd>{channelText(schedule)}</dd></div>
            <div>
              <dt>{t("schedules.lastRun")}</dt>
              <dd>
                {#if schedule.last_run_at}
                  <time datetime={schedule.last_run_at} title={fmtExact(schedule.last_run_at)}>
                    {fmtZoned(schedule.last_run_at, zone)}
                  </time>
                  {#if schedule.last_status}
                    <span class={"schedule-status " + (schedule.last_status === "ok" ? "ok" : "fail")}>
                      {schedule.last_status}
                    </span>
                  {/if}
                {:else}
                  <span class="c-faint">{t("schedules.neverRun")}</span>
                {/if}
              </dd>
            </div>
          </dl>
          <div class="row-actions">
            <button
              type="button"
              class="copy-btn"
              disabled={!schedule.last_file}
              title={schedule.last_file ? undefined : t("schedules.neverRun")}
              onclick={() => downloadLatest(schedule)}
            >{t("schedules.downloadLatest")}</button>
            <button
              type="button"
              class={"toggle " + (schedule.enabled ? "on" : "off")}
              role="switch"
              aria-checked={schedule.enabled}
              aria-label={t("schedules.toggleAria", { name: schedule.name })}
              disabled={viewer || busyId === schedule.id}
              title={viewer ? t("auth.needsAdmin") : undefined}
              onclick={() => toggleSchedule(schedule)}
            >{schedule.enabled ? t("schedules.enabledLabel") : t("schedules.disabledLabel")}</button>
            <button
              type="button"
              class="copy-btn"
              disabled={viewer}
              title={viewer ? t("auth.needsAdmin") : undefined}
              onclick={() => openEdit(schedule)}
            >{t("common.edit")}</button>
            {#if confirmId === schedule.id}
              <span role="alert">{t("schedules.deleteConfirm", { name: schedule.name })}</span>
              <button type="button" class="copy-btn danger" onclick={() => deleteSchedule(schedule)}>{t("common.confirm")}</button>
              <button type="button" class="copy-btn" onclick={() => (confirmId = null)}>{t("common.cancel")}</button>
            {:else}
              <button
                type="button"
                class="copy-btn"
                disabled={viewer}
                title={viewer ? t("auth.needsAdmin") : undefined}
                onclick={() => (confirmId = schedule.id)}
              >{t("common.delete")}</button>
            {/if}
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .schedules {
    margin-top: 14px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    min-width: 0;
  }
  .schedule-list {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .schedule-card {
    border: 1px solid var(--line);
    border-radius: 4px;
    padding: 7px 9px;
    background: var(--bg-2);
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .schedule-main {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px 8px;
    min-width: 0;
  }
  .schedule-name {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .schedule-tag {
    padding: 1px 6px;
    border: 1px solid var(--line-2);
    border-radius: 10px;
    font-size: 10px;
    color: var(--faint);
    white-space: nowrap;
  }
  .schedule-facts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 4px 14px;
    margin: 0;
    font-size: 11px;
  }
  .schedule-facts dt {
    font-size: 9.5px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--faint);
  }
  .schedule-facts dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .schedule-status.ok {
    color: var(--ok);
  }
  .schedule-status.fail {
    color: var(--fail);
  }
  .schedule-empty {
    padding: 6px 0;
  }
  @media (max-width: 700px) {
    .schedule-facts {
      grid-template-columns: 1fr;
    }
  }
</style>
