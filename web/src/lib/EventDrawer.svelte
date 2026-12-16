<script>
  import { onDestroy } from "svelte";
  import { fmtRelative, fmtUtc, prettyJSON } from "./format.js";

  let { event, loading, error, now, onRetry } = $props();

  let copied = $state("");
  let copyTimer = null;

  let prettyRaw = $derived.by(() => prettyJSON(event?.raw));
  let outcomeOk = $derived(Boolean(event?.success));

  onDestroy(() => {
    if (copyTimer) clearTimeout(copyTimer);
  });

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
      <dl class="facts">
        <div>
          <dt>id</dt>
          <dd>{event.id}</dd>
        </div>
        <div>
          <dt>occurred_at</dt>
          <dd>{fmtUtc(event.occurred_at)} · {fmtRelative(event.occurred_at, now)}</dd>
        </div>
        <div>
          <dt>received_at</dt>
          <dd>{fmtUtc(event.received_at)}</dd>
        </div>
        <div>
          <dt>instance_id</dt>
          <dd>{event.instance_id || "—"}</dd>
        </div>
        <div>
          <dt>database_name</dt>
          <dd>{event.database_name ? event.database_name : "server level"}</dd>
        </div>
        <div>
          <dt>engine</dt>
          <dd>{event.engine || "—"}</dd>
        </div>
        <div>
          <dt>category</dt>
          <dd>{event.category || "—"}</dd>
        </div>
        <div>
          <dt>action</dt>
          <dd>{event.action || "—"}</dd>
        </div>
        <div>
          <dt>principal</dt>
          <dd>{event.principal || "—"}</dd>
        </div>
        <div>
          <dt>client_host</dt>
          <dd>{event.client_host || "—"}</dd>
        </div>
        <div>
          <dt>application_name</dt>
          <dd>{event.application_name || "—"}</dd>
        </div>
        <div>
          <dt>object_name</dt>
          <dd>{event.object_name || "—"}</dd>
        </div>
        <div>
          <dt>outcome</dt>
          <dd class={outcomeOk ? "ok" : "fail"}>{outcomeOk ? "success" : "failed"}</dd>
        </div>
        <div>
          <dt>severity</dt>
          <dd>{event.severity || "—"}</dd>
        </div>
        <div>
          <dt>session_id</dt>
          <dd>{event.session_id || "—"}</dd>
        </div>
        <div>
          <dt>sequence_no</dt>
          <dd>{event.sequence_no ?? "—"}</dd>
        </div>
      </dl>

      <div class="raw-block">
        <div class="raw-head">
          <h3>raw payload</h3>
          <div class="raw-actions">
            {#if loading}
              <span class="detail-sync" aria-live="polite">syncing…</span>
            {/if}
            <button
              type="button"
              class="copy-btn"
              onclick={copyJSON}
              disabled={!prettyRaw}
            >
              {copied === "copied" ? "copied" : copied === "failed" ? "copy failed" : "copy json"}
            </button>
          </div>
        </div>
        {#if error}
          <div class="detail-error" role="alert">
            <span>{error}</span>
            <button type="button" class="copy-btn" onclick={onRetry}>retry</button>
          </div>
        {/if}
        {#if prettyRaw}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <pre class="raw" tabindex="0" aria-label={"Raw JSON for " + (event.action || "event")}
            >{prettyRaw}</pre
          >
        {:else}
          <p class="c-faint">No raw payload recorded.</p>
        {/if}
        <span class="sr-only" aria-live="polite">
          {copied === "copied"
            ? "Copied JSON to clipboard"
            : copied === "failed"
              ? "Could not copy JSON"
              : ""}
        </span>
      </div>
    </div>
  </td>
</tr>
