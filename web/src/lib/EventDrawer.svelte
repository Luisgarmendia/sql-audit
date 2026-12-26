<script>
  import { onDestroy } from "svelte";
  import { auth } from "./auth.svelte.js";
  import ExclusionBuilder from "./ExclusionBuilder.svelte";
  import { categoryLabel } from "./constants.js";
  import { displayZone, fmtDateTime, fmtExact, fmtIso, fmtNumber, fmtRelative, prettyJSON } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { rawFacts } from "./rawFacts.js";
  import { queryResultRowsView, queryResultView } from "./rowCounts.js";
  import { fullSqlInfo, normalizeSqlText, partTextVisible, partsInfo, sameSqlText } from "./statement.js";
  import { missingPartsNotice } from "./statementParts.js";
  import { groupDetailInfo } from "./auditGroups.js";

  let { event, loading, error, now, onRetry, onOpenTimeline } = $props();

  let copied = $state("");
  let sqlCopied = $state("");
  let groupCopied = $state("");
  let copyTimer = null;
  let sqlCopyTimer = null;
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
  let fullSql = $derived(fullSqlInfo(event));
  let parts = $derived(partsInfo(event));
  let splitParts = $derived(
    parts && (parts.items.length > 1 || (event?.split_part === true && parts.items.length > 0)) ? parts : null
  );
  let splitPartItems = $derived.by(() => {
    if (!splitParts) return [];
    const seen = new Set();
    return splitParts.items.map((part) => {
      const key = normalizeSqlText(part.text);
      const duplicate = key !== "" && seen.has(key);
      if (key !== "") seen.add(key);
      return { ...part, showText: partTextVisible(part.text, fullSql) && !duplicate };
    });
  });
  let missing = $derived(missingPartsNotice(event));
  let group = $derived(groupDetailInfo(event));
  let showGroupSql = $derived(
    Boolean(
      group &&
        group.statement &&
        group.role !== "parent" &&
        !sameSqlText(group.statement, fullSql?.text)
    )
  );
  let groupMissing = $derived(
    group
      ? missingPartsNotice({
          statement_incomplete: group.incomplete,
          missing_parts: group.missingParts,
          missing_end: group.missingEnd,
        })
      : null
  );

  onDestroy(() => {
    if (copyTimer) clearTimeout(copyTimer);
    if (sqlCopyTimer) clearTimeout(sqlCopyTimer);
  });

  function openTimeline() {
    if (!onOpenTimeline) return;
    onOpenTimeline({ principal: event?.principal || "", client_host: event?.client_host || "" });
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

  async function copyTextToClipboard(text) {
    const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : null;
    const canUseClipboard =
      Boolean(clipboard?.writeText) && (typeof window === "undefined" || window.isSecureContext !== false);
    if (canUseClipboard) {
      try {
        await clipboard.writeText(text);
        return true;
      } catch {
        /* fall back below */
      }
    }
    try {
      fallbackCopy(text);
      return true;
    } catch {
      return false;
    }
  }

  async function copyJSON() {
    const text = prettyRaw;
    if (!text) return;
    const ok = await copyTextToClipboard(text);
    copied = ok ? "copied" : "failed";
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copied = "";
    }, 1400);
  }

  async function copySQL() {
    const text = fullSql?.text;
    if (!text) return;
    const ok = await copyTextToClipboard(text);
    sqlCopied = ok ? "copied" : "failed";
    if (sqlCopyTimer) clearTimeout(sqlCopyTimer);
    sqlCopyTimer = setTimeout(() => {
      sqlCopied = "";
      groupCopied = "";
    }, 1400);
  }

  async function copyGroupSQL() {
    const text = group?.statement;
    if (!text) return;
    const ok = await copyTextToClipboard(text);
    groupCopied = ok ? "copied" : "failed";
    if (sqlCopyTimer) clearTimeout(sqlCopyTimer);
    sqlCopyTimer = setTimeout(() => {
      sqlCopied = "";
      groupCopied = "";
    }, 1400);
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

      {#if fullSql}
        <section class="statement-block" aria-labelledby={"statement-title-" + event.id}>
          <div class="raw-head">
            <h3 id={"statement-title-" + event.id}>
              {fullSql.fromJoined ? t("event.fullSql") : t("event.statement")}
            </h3>
            <div class="raw-actions">
              {#if fullSql.incomplete}
                <span class="statement-badge warn">{t("event.statementIncompleteBadge")}</span>
              {/if}
              {#if fullSql.truncated}
                <span class="statement-badge">{t("event.statementTruncated")}</span>
              {/if}
              <button type="button" class="copy-btn" onclick={copySQL} disabled={!fullSql.text}>
                {sqlCopied === "copied"
                  ? t("event.sqlCopied")
                  : sqlCopied === "failed"
                    ? t("event.sqlCopyFailed")
                    : t("event.copySql")}
              </button>
            </div>
          </div>
          {#if fullSql.fromJoined && parts && parts.count > 1}
            <p class="c-faint parts-note">{t("event.partsReconstructed", { n: parts.count })}</p>
          {/if}
          {#if missing}
            <p class="detail-error" role="note">
              {t(missing.key, { parts: missing.parts })}{#if missing.parts && missing.end}
                {t("event.partsMissingAlsoEnd")}{/if}
            </p>
          {/if}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <pre
            class="statement"
            tabindex="0"
            aria-label={t("event.statementAria", { action: event.action || t("event.eventFallback") })}>{fullSql.text}</pre
          >
          <span class="sr-only" aria-live="polite">
            {sqlCopied === "copied"
              ? t("event.sqlCopiedAria")
              : sqlCopied === "failed"
                ? t("event.sqlCopyFailedAria")
                : ""}
          </span>
        </section>
      {:else if missing}
        <p class="detail-error" role="note">
          {t(missing.key, { parts: missing.parts })}{#if missing.parts && missing.end}
            {t("event.partsMissingAlsoEnd")}{/if}
        </p>
      {/if}

      {#if splitParts}
        <section class="statement-block" aria-labelledby={"parts-title-" + event.id}>
          <div class="raw-head">
            <h3 id={"parts-title-" + event.id}>{t("event.splitPartsTitle", { n: splitParts.count })}</h3>
          </div>
          <ol class="parts-list">
            {#each splitPartItems as part (part.number)}
              <li class="part-item" class:this-part={part.isThis}>
                <div
                  class="part-head"
                  role={part.showText ? undefined : "group"}
                  aria-label={part.showText ? undefined : t("event.partStatementAria", { n: part.number, total: part.total })}
                >
                  <h4>{t("event.partLabel", { n: part.number, total: part.total })}</h4>
                  {#if part.offset !== null}
                    <span class="part-span">
                      {part.end !== null
                        ? t("event.partSpan", { offset: part.offset, end: part.end })
                        : t("event.partSpanOpen", { offset: part.offset })}
                    </span>
                  {:else}
                    <span class="c-faint">{t("event.partNoSpan")}</span>
                  {/if}
                  {#if part.isThis}<span class="statement-badge">{t("event.partThis")}</span>{/if}
                  {#if part.empty}<span class="statement-badge warn">{t("event.partEmpty")}</span>{/if}
                </div>
                {#if part.showText}
                  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                  <pre
                    class="statement part-statement"
                    tabindex="0"
                    aria-label={t("event.partStatementAria", { n: part.number, total: part.total })}>{part.text}</pre
                  >
                {/if}
              </li>
            {/each}
          </ol>
        </section>
      {/if}

      {#if group}
        <section class="statement-block group-block" aria-labelledby={"group-title-" + event.id}>
          <div class="raw-head">
            <h3 id={"group-title-" + event.id}>
              {group.role === "parent"
                ? t("event.group.parentTitle")
                : group.role === "child"
                  ? t("event.group.childTitle")
                  : t("event.group.title")}
            </h3>
            <div class="raw-actions">
              {#if group.total > 0}
                <span class="group-count">
                  {group.total === 1
                    ? t("event.group.countOne")
                    : t("event.group.count", { count: group.total })}
                </span>
              {/if}
              {#if group.linkWarning}
                <span class="statement-badge warn" role="note" title={t("events.groupLinkTitle." + group.linkWarning)}>
                  {t("events.groupLink." + group.linkWarning)}
                </span>
              {/if}
            </div>
          </div>
          {#if groupMissing}
            <p class="detail-error" role="note">
              {t(groupMissing.key, { parts: groupMissing.parts })}{#if groupMissing.parts && groupMissing.end}
                {t("event.partsMissingAlsoEnd")}{/if}
            </p>
          {/if}
          {#if showGroupSql}
            <div class="group-parent-sql">
              <div class="raw-head">
                <h4>{t("event.group.parentSql")}</h4>
                <div class="raw-actions">
                  <button type="button" class="copy-btn" onclick={copyGroupSQL} disabled={!group.statement}>
                    {groupCopied === "copied"
                      ? t("event.sqlCopied")
                      : groupCopied === "failed"
                        ? t("event.sqlCopyFailed")
                        : t("event.copySql")}
                  </button>
                </div>
              </div>
              <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
              <pre
                class="statement group-statement"
                tabindex="0"
                aria-label={t("event.group.sqlAria")}>{group.statement}</pre
              >
            </div>
          {/if}
          {#if group.children.length}
            <h4 class="group-children-title">{t("event.group.childrenTitle")}</h4>
            <ol class="group-children">
              {#each group.children as child (child.number)}
                <li class="group-child" class:is-this={child.event?.id === event.id}>
                  <div class="group-child-head">
                    <span class="group-child-number">{child.number}.</span>
                    {#if child.event?.occurred_at}
                      <time datetime={child.event.occurred_at} title={fmtExact(child.event.occurred_at)}>
                        {fmtDateTime(child.event.occurred_at)}
                      </time>
                    {/if}
                    <span class={"cat-tag cat-" + (child.event?.category || "")}>
                      {categoryLabel(child.event?.category)}
                    </span>
                    <b>{child.event?.action || "—"}</b>
                    <span>{child.event?.principal || "—"}</span>
                    {#if child.event?.object_name}<span class="c-dim">{child.event.object_name}</span>{/if}
                    <span class={"result " + (child.event?.success ? "ok" : "fail")}>
                      <span class="glyph" aria-hidden="true">{child.event?.success ? "✓" : "✕"}</span>
                      {child.event?.success ? t("outcome.success") : t("outcome.failed")}
                    </span>
                    {#if child.split}
                      <span class="split-part" role="img" title={t("events.splitPartTitle")} aria-label={t("events.splitPart")}>⋯</span>
                    {/if}
                    {#if child.event?.id === event.id}
                      <span class="statement-badge">{t("event.group.thisEvent")}</span>
                    {/if}
                  </div>
                  {#if child.event?.id !== event.id && child.preview}
                    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                    <p class="statement group-child-stmt" tabindex="0" title={child.event?.statement || undefined}>{child.preview}</p>
                  {/if}
                </li>
              {/each}
            </ol>
          {/if}
          {#if group.truncated || group.children.length < group.total}
            <p class="c-faint group-truncated" role="note">
              {t("event.group.childrenTruncated", {
                shown: group.children.length,
                total: group.total,
              })}
            </p>
          {/if}
        </section>
      {/if}
    </div>
  </td>
</tr>
