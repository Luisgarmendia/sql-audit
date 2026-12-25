<script>
  import { onDestroy } from "svelte";
  import { auth } from "./auth.svelte.js";
  import ExclusionBuilder from "./ExclusionBuilder.svelte";
  import { categoryLabel } from "./constants.js";
  import { displayZone, fmtDateTime, fmtExact, fmtIso, fmtNumber, fmtRelative, prettyJSON } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { rawFacts } from "./rawFacts.js";
  import { queryResultRowsView, queryResultView } from "./rowCounts.js";
  import { statementInfo } from "./statement.js";
  import { missingPartsNotice, partsSummary } from "./statementParts.js";

  let { event, loading, error, now, onRetry, onOpenTimeline } = $props();

  let copied = $state("");
  let copyTimer = null;
  let showJoined = $state(false);
  let excluding = $state(false);
  let excluded = $state("");

  let prettyRaw = $derived.by(() => prettyJSON(event?.raw));
  let outcomeOk = $derived(Boolean(event?.success));
  let queryResult = $derived(queryResultView(event?.query_result));
  let queryRows = $derived(queryResultRowsView(queryResult));
  let extraFacts = $derived.by(() => {
    const facts = rawFacts(event?.raw, event?.principal, event?.action);
    // Linked access rows take their counts from the batch result; the raw
    // zeros SQL Server writes on access events must not read as "not reported".
    if (queryResult && !/(BATCH|RPC)_COMPLETED$/.test(event?.action ?? "")) {
      return facts.filter(
        (fact) => !["affected_rows", "response_rows", "duration_ms", "rows_duration"].includes(fact.id)
      );
    }
    return facts;
  });
  let statement = $derived(statementInfo(event?.statement));
  let parts = $derived(partsSummary(event));
  let missing = $derived(missingPartsNotice(event));

  onDestroy(() => {
    if (copyTimer) clearTimeout(copyTimer);
  });

  function openTimeline() {
    if (!onOpenTimeline) return;
    onOpenTimeline({ principal: event?.principal || "", client_host: event?.client_host || "" });
  }

  async function copyJSON() {
    const text = prettyRaw;
    if (!text) return;
    try {
      if (navigator.clipboard?.writeText && window.isSecureContext) {
        await navigator.clipboard.writeText(text);
      } else {
        fallbackCopy(text);
      }
      copied = "copied";
    } catch {
      try {
        fallbackCopy(text);
        copied = "copied";
      } catch {
        copied = "failed";
      }
    }
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copied = "";
    }, 1400);
  }

  function fallbackCopy(text) {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.className = "sr-only";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (!ok) throw new Error("copy failed");
  }
</script>

<tr class="detail-row" id={"detail-" + event.id}>
  <td colspan="10">
    <div class="expander">
      {#if queryResult}
        <section class="query-result-block" aria-labelledby={"query-result-title-" + event.id}>
          <div class="query-result-head">
            <h3 id={"query-result-title-" + event.id}>{t("event.queryResult.title")}</h3>
            {#if queryResult.linked && queryResult.durationMs !== null}
              <span class="query-result-duration">{t("event.queryResult.duration", { ms: fmtNumber(queryResult.durationMs) })}</span>
            {/if}
          </div>
          {#if !queryResult.linked}
            <p class="query-result-unlinked" role="status">{t("event.queryResult.unlinked")}</p>
          {:else}
            <div class="query-result-rows">
              {#if queryRows.returned !== null}
                <span class="query-result-row"><b>{fmtNumber(queryRows.returned)}</b> {t("event.queryResult.rowsReturned")}</span>
              {/if}
              {#if queryRows.affected !== null}
                <span class="query-result-row"><b>{fmtNumber(queryRows.affected)}</b> {t("event.queryResult.rowsAffected")}</span>
              {/if}
            </div>
            {#if queryResult.tables.length}
              <div class="query-result-tables">
                <span class="f-label">{t("event.queryResult.tables")}</span>
                {#each queryResult.tables as table, index (table + "\u0000" + index)}
                  <span class="query-chip">{table}</span>
                {/each}
              </div>
            {/if}
            {#if queryResult.linkedEvents.length}
              <div class="query-result-events">
                <span class="f-label">{t("event.queryResult.linkedEvents")}</span>
                <ul>
                  {#each queryResult.linkedEvents as linked, index (linked?.id || index)}
                    <li>
                      {#if linked?.occurred_at}
                        <time datetime={linked.occurred_at} title={fmtExact(linked.occurred_at)}>{fmtDateTime(linked.occurred_at)}</time>
                      {/if}
                      <b>{linked?.action || "—"}</b>
                      {#if linked?.object_name}<span> · {linked.object_name}</span>{/if}
                      {#if linked?.principal}<span> · {linked.principal}</span>{/if}
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
          {/if}
        </section>
      {/if}

      <dl class="facts">
        <div>
          <dt>{t("event.facts.id")}</dt>
          <dd>{event.id}</dd>
        </div>
        <div>
          <dt>{t("event.facts.occurred_at")}</dt>
          <dd>{fmtDateTime(event.occurred_at)} · {fmtRelative(event.occurred_at, now)}{#if displayZone()} · UTC {fmtIso(event.occurred_at)}{/if}</dd>
        </div>
        <div>
          <dt>{t("event.facts.received_at")}</dt>
          <dd>{fmtDateTime(event.received_at)}{#if displayZone()} · UTC {fmtIso(event.received_at)}{/if}</dd>
        </div>
        <div>
          <dt>{t("event.facts.instance_id")}</dt>
          <dd>{event.instance_id || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.database_name")}</dt>
          <dd>{event.database_name ? event.database_name : t("event.serverLevel")}</dd>
        </div>
        <div>
          <dt>{t("event.facts.engine")}</dt>
          <dd>{event.engine || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.category")}</dt>
          <dd>{event.category ? categoryLabel(event.category) : "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.action")}</dt>
          <dd>{event.action || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.principal")}</dt>
          <dd>{event.principal || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.client_host")}</dt>
          <dd>{event.client_host || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.application_name")}</dt>
          <dd>{event.application_name || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.object_name")}</dt>
          <dd>{event.object_name || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.outcome")}</dt>
          <dd class={outcomeOk ? "ok" : "fail"}>{outcomeOk ? t("outcome.success") : t("outcome.failed")}</dd>
        </div>
        <div>
          <dt>{t("event.facts.severity")}</dt>
          <dd>{event.severity || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.session_id")}</dt>
          <dd>{event.session_id || "—"}</dd>
        </div>
        <div>
          <dt>{t("event.facts.sequence_no")}</dt>
          <dd>{event.sequence_no ?? "—"}</dd>
        </div>
        {#each extraFacts as fact (fact.id)}
          <div>
            <dt>{t("event.facts." + fact.id)}</dt>
            <dd>{fact.key ? t(fact.key) : fact.value}</dd>
          </div>
        {/each}
      </dl>

      <div class="excl-event">
        {#if onOpenTimeline && (event?.principal || event?.client_host)}
          <button type="button" class="copy-btn" onclick={openTimeline}>{t("timeline.open")}</button>
        {/if}
        {#if excluding}
          <ExclusionBuilder {event} range="7d" onSaved={(rule) => { excluded = rule; excluding = false; }} onCancel={() => (excluding = false)} />
        {:else}
          <button
            type="button"
            class="copy-btn"
            disabled={auth.role === "viewer" || loading}
            title={auth.role === "viewer" ? t("auth.needsAdmin") : undefined}
            onclick={() => { excluded = ""; excluding = true; }}
          >{t("excl.open")}</button>
          {#if excluded}<span class="form-ok" role="status">{t("excl.saved", { rule: excluded })}</span>{/if}
        {/if}
      </div>

      <div class="raw-block">
        <div class="raw-head">
          <h3>{t("event.rawPayload")}</h3>
          <div class="raw-actions">
            {#if loading}
              <span class="detail-sync" aria-live="polite">{t("event.syncing")}</span>
            {/if}
            <button
              type="button"
              class="copy-btn"
              onclick={copyJSON}
              disabled={!prettyRaw}
            >
              {copied === "copied" ? t("common.copied") : copied === "failed" ? t("common.copyFailed") : t("common.copyJson")}
            </button>
          </div>
        </div>
        {#if error}
          <div class="detail-error" role="alert">
            <span>{error}</span>
            <button type="button" class="copy-btn" onclick={onRetry}>{t("common.retry")}</button>
          </div>
        {/if}
        {#if prettyRaw}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <pre class="raw" tabindex="0" aria-label={t("event.rawAria", { action: event.action || t("event.eventFallback") })}
            >{prettyRaw}</pre
          >
        {:else}
          <p class="c-faint">{t("event.noRaw")}</p>
        {/if}
        <span class="sr-only" aria-live="polite">
          {copied === "copied"
            ? t("event.copiedAria")
            : copied === "failed"
              ? t("event.copyFailedAria")
              : ""}
        </span>
      </div>

      {#if missing}
        <p class="detail-error" role="note">
          {t(missing.key, { parts: missing.parts })}{#if missing.parts && missing.end}
            {t("event.partsMissingAlsoEnd")}{/if}
        </p>
      {/if}

      {#if parts}
        <section class="statement-block" aria-labelledby={"parts-title-" + event.id}>
          <div class="raw-head">
            <h3 id={"parts-title-" + event.id}>{t(missing ? "event.partsIncompleteSummary" : "event.partsSummary", { n: parts.count })}</h3>
            {#if parts.canShowJoined}
              <button
                type="button"
                class="copy-btn"
                aria-expanded={showJoined}
                aria-controls={"joined-" + event.id}
                onclick={() => (showJoined = !showJoined)}
              >
                {t("event.showJoined")}
              </button>
            {/if}
          </div>
          {#if showJoined && parts.canShowJoined}
            <p class="c-faint parts-note">{t("event.partsReconstructed", { n: parts.count })}</p>
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <pre
              id={"joined-" + event.id}
              class="statement"
              tabindex="0"
              aria-label={t("event.partsReconstructed", { n: parts.count })}>{parts.joined}</pre
            >
          {/if}
        </section>
      {/if}

      {#if statement}
        <section class="statement-block" aria-labelledby={"statement-title-" + event.id}>
          <div class="raw-head">
            <h3 id={"statement-title-" + event.id}>{t("event.statement")}</h3>
            {#if statement.truncated}
              <span class="statement-badge">{t("event.statementTruncated")}</span>
            {/if}
          </div>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <pre
            class="statement"
            tabindex="0"
            aria-label={t("event.statementAria", { action: event.action || t("event.eventFallback") })}>{statement.text}</pre
          >
        </section>
      {/if}
    </div>
  </td>
</tr>
