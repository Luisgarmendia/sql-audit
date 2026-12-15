<script>
  import { onDestroy, onMount } from "svelte";
  import { categoryLabel } from "./constants.js";
  import { trapTabKey } from "./focus.js";
  import { fmtExact, fmtRelative, prettyJSON } from "./format.js";

  let {
    event,
    loading,
    errorMessage,
    now,
    onRetry,
    onClose,
  } = $props();

  let closeBtn = $state();
  let drawerEl = $state();
  let copied = $state("");
  let copyTimer = null;

  onMount(() => {
    closeBtn?.focus();
  });

  onDestroy(() => {
    if (copyTimer) clearTimeout(copyTimer);
  });

  let prettyRaw = $derived.by(() => prettyJSON(event?.raw));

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
    }, 2000);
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

  function handleKeydown(event) {
    trapTabKey(event, drawerEl);
  }
</script>

<div class="drawer-layer">
  <button
    type="button"
    class="scrim"
    aria-label="Close event details"
    tabindex="-1"
    onclick={onClose}
  ></button>
  <div
    class="drawer"
    role="dialog"
    aria-modal="true"
    aria-labelledby="event-drawer-title"
    tabindex="-1"
    bind:this={drawerEl}
    onkeydown={handleKeydown}
  >
    <header class="drawer-header">
      <div>
        <p class="eyebrow">Audit event</p>
        <h2 id="event-drawer-title">Event details</h2>
      </div>
      <button
        type="button"
        class="icon-btn"
        bind:this={closeBtn}
        aria-label="Close event details"
        onclick={onClose}
      >
        <span aria-hidden="true">×</span>
      </button>
    </header>

    <div class="drawer-body">
      {#if errorMessage}
        <div class="error-banner drawer-error" role="alert">
          <span>{errorMessage}</span>
          <button type="button" class="btn btn-small" onclick={onRetry}>Retry</button>
        </div>
      {/if}

      {#if loading && !event}
        <div class="drawer-skeleton" aria-hidden="true">
          {#each Array.from({ length: 8 }) as _, index (index)}
            <span class="skeleton-bar"></span>
          {/each}
        </div>
      {:else if event}
        <div class="detail-meta">
          <span class={"category-chip cat-" + event.category}>{categoryLabel(event.category)}</span>
          {#if event.success}
            <span class="outcome ok"><span class="dot" aria-hidden="true"></span>Success</span>
          {:else}
            <span class="outcome bad"><span class="dot" aria-hidden="true"></span>Failed</span>
          {/if}
          {#if loading}
            <span class="muted small">Refreshing…</span>
          {/if}
        </div>

        <dl class="detail-grid">
          <div class="detail-row">
            <dt>Event ID</dt>
            <dd class="mono">{event.id}</dd>
          </div>
          <div class="detail-row">
            <dt>Occurred at</dt>
            <dd>
              <span class="mono" title={fmtExact(event.occurred_at)}>{fmtExact(event.occurred_at)}</span>
              <span class="detail-sub muted">{fmtRelative(event.occurred_at, now)}</span>
            </dd>
          </div>
          <div class="detail-row">
            <dt>Received at</dt>
            <dd class="mono">{fmtExact(event.received_at)}</dd>
          </div>
          <div class="detail-row">
            <dt>Instance</dt>
            <dd class="mono">{event.instance_id || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Database</dt>
            <dd class="mono">{event.database_name || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Engine</dt>
            <dd class="mono">{event.engine || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Category</dt>
            <dd>
              <span class={"category-chip cat-" + event.category}>{categoryLabel(event.category)}</span>
            </dd>
          </div>
          <div class="detail-row">
            <dt>Action</dt>
            <dd class="mono">{event.action || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Principal</dt>
            <dd class="mono">{event.principal || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Object</dt>
            <dd class="mono">{event.object_name || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Client host</dt>
            <dd class="mono">{event.client_host || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Outcome</dt>
            <dd>
              {#if event.success}
                <span class="outcome ok"><span class="dot" aria-hidden="true"></span>Success</span>
              {:else}
                <span class="outcome bad"><span class="dot" aria-hidden="true"></span>Failed</span>
              {/if}
            </dd>
          </div>
          <div class="detail-row">
            <dt>Severity</dt>
            <dd class="mono">{event.severity || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Session ID</dt>
            <dd class="mono">{event.session_id || "—"}</dd>
          </div>
          <div class="detail-row">
            <dt>Sequence no.</dt>
            <dd class="mono">{event.sequence_no ?? "—"}</dd>
          </div>
        </dl>

        <section class="raw-section" aria-label="Raw event payload">
          <div class="raw-head">
            <h3>Raw JSON</h3>
            <button type="button" class="btn btn-small" onclick={copyJSON} disabled={!prettyRaw}>
              {copied === "copied" ? "Copied" : copied === "failed" ? "Copy failed" : "Copy JSON"}
            </button>
          </div>
          {#if prettyRaw}
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <pre class="raw-json" tabindex="0">{prettyRaw}</pre>
          {:else}
            <p class="muted">No raw payload recorded.</p>
          {/if}
          <span class="sr-only" aria-live="polite">
            {copied === "copied" ? "Copied JSON to clipboard" : copied === "failed" ? "Could not copy JSON" : ""}
          </span>
        </section>
      {:else if !loading}
        <div class="empty-state">
          <h3>Event unavailable</h3>
          <p>Close this panel and try again.</p>
        </div>
      {/if}
    </div>
  </div>
</div>
