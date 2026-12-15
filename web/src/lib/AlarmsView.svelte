<script>
  import { onMount, tick, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { ALARM_STATUSES } from "./constants.js";
  import { fmtExact, fmtNumber, fmtRelative } from "./format.js";
  import RuleForm from "./RuleForm.svelte";

  let {
    status,
    onStatusChange,
    now,
    refreshToken = 0,
    instances = [],
    ruleFormOpen = $bindable(false),
    summary = $bindable({ open: null, ack: null, rules: null }),
  } = $props();

  let incidents = $state(null);
  let rules = $state(null);
  let incLoading = $state(true);
  let ruleLoading = $state(true);
  let incError = $state("");
  let ruleError = $state("");
  let actionError = $state("");
  let selectedId = $state(null);
  let confirmId = $state(null);
  let busyId = $state(null);

  let incSeq = 0;
  let ruleSeq = 0;
  let lastToken = untrack(() => refreshToken);
  let newRuleBtn = $state();

  let activeStatuses = $derived(
    status === "all" ? ["open", "ack", "resolved"] : status === "active" ? ["open", "ack"] : [status]
  );

  async function loadIncidents() {
    const seq = ++incSeq;
    incLoading = true;
    try {
      const lists = await Promise.all(
        activeStatuses.map((s) => apiJSON("/api/incidents?status=" + encodeURIComponent(s)))
      );
      if (seq !== incSeq) return;
      const rows = lists.flat().filter(Boolean);
      rows.sort((a, b) => String(b.last_event_at || b.opened_at).localeCompare(String(a.last_event_at || a.opened_at)));
      incidents = rows;
      incError = "";
      if (!rows.some((r) => r.id === selectedId)) selectedId = rows[0]?.id ?? null;
      refreshSummary();
    } catch (err) {
      if (seq !== incSeq) return;
      incError = "Failed to load incidents: " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === incSeq) incLoading = false;
    }
  }

  async function loadRules() {
    const seq = ++ruleSeq;
    ruleLoading = true;
    try {
      const rows = await apiJSON("/api/alarm-rules");
      if (seq !== ruleSeq) return;
      rules = rows || [];
      ruleError = "";
      refreshSummary();
    } catch (err) {
      if (seq !== ruleSeq) return;
      ruleError = "Failed to load rules: " + (err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === ruleSeq) ruleLoading = false;
    }
  }

  function refreshSummary() {
    const count = (s) => (incidents ? incidents.filter((i) => i.status === s).length : null);
    summary = { open: count("open"), ack: count("ack"), rules: rules ? rules.length : null };
  }

  function reload() {
    loadIncidents();
    loadRules();
  }

  // Reload when the status filter changes or the app-level refresh fires.
  $effect(() => {
    void status;
    loadIncidents();
  });
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      reload();
    }
  });
  onMount(loadRules);

  async function act(path, options, label) {
    actionError = "";
    try {
      await apiJSON(path, options);
    } catch (err) {
      actionError = label + " failed: " + (err instanceof Error ? err.message : String(err));
    }
  }

  async function incidentAction(inc, verb) {
    if (!inc || busyId) return;
    if (verb === "ack" && inc.status !== "open") return;
    if (verb === "resolve" && inc.status === "resolved") return;
    busyId = inc.id;
    await act("/api/incidents/" + encodeURIComponent(inc.id) + "/" + verb, { method: "POST" }, verb + " incident");
    busyId = null;
    loadIncidents();
  }

  async function toggleRule(rule) {
    await act(
      "/api/alarm-rules/" + encodeURIComponent(rule.id),
      { method: "PATCH", body: { enabled: !rule.enabled } },
      "update rule"
    );
    loadRules();
  }

  async function deleteRule(rule) {
    confirmId = null;
    await act("/api/alarm-rules/" + encodeURIComponent(rule.id), { method: "DELETE" }, "delete rule");
    loadRules();
  }

  function fmtWindow(seconds) {
    if (!seconds) return "—";
    if (seconds % 3600 === 0) return seconds / 3600 + "h";
    if (seconds % 60 === 0) return seconds / 60 + "m";
    return seconds + "s";
  }

  function filterSummary(filter) {
    const parts = [];
    for (const key of ["category", "action", "instance", "database"]) {
      if (filter && filter[key]) parts.push(key + "=" + filter[key]);
    }
    if (filter && typeof filter.success === "boolean") parts.push(filter.success ? "outcome=success" : "outcome=failed");
    return parts.length ? parts.join(" ") : "all events";
  }

  async function moveSelection(delta) {
    if (!incidents || incidents.length === 0) return;
    const index = incidents.findIndex((i) => i.id === selectedId);
    const next = incidents[Math.max(0, Math.min(incidents.length - 1, index === -1 ? 0 : index + delta))];
    selectedId = next.id;
    await tick();
    document.querySelector('tr.inc-row[data-id="' + CSS.escape(next.id) + '"]')?.focus();
  }

  function handleKeydown(event) {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    if (document.getElementById("paletteLayer")) return;
    const tag = event.target?.tagName || "";
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || event.target?.isContentEditable) return;
    const selected = incidents?.find((i) => i.id === selectedId);
    if (event.key === "j" || event.key === "ArrowDown") {
      event.preventDefault();
      moveSelection(1);
    } else if (event.key === "k" || event.key === "ArrowUp") {
      event.preventDefault();
      moveSelection(-1);
    } else if (event.key === "a") {
      event.preventDefault();
      incidentAction(selected, "ack");
    } else if (event.key === "x") {
      event.preventDefault();
      incidentAction(selected, "resolve");
    } else if (event.key === "n" && !ruleFormOpen) {
      event.preventDefault();
      ruleFormOpen = true;
    }
  }

  function closeRuleForm() {
    ruleFormOpen = false;
    tick().then(() => newRuleBtn?.focus());
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<section class="content alarms" aria-busy={incLoading || ruleLoading}>
  {#if actionError}
    <div class="error-banner" role="alert">
      <span>{actionError}</span>
      <button type="button" class="copy-btn" onclick={() => (actionError = "")}>dismiss</button>
    </div>
  {/if}

  <div class="section-head">
    <h2 class="section-title">incidents · {incidents ? fmtNumber(incidents.length) : "…"}</h2>
    <span class="section-tools">
      <label class="f">
        <span class="f-label">status</span>
        <select value={status} onchange={(e) => onStatusChange(e.currentTarget.value)}>
          {#each ALARM_STATUSES as s (s.value)}<option value={s.value}>{s.label}</option>{/each}
        </select>
      </label>
      <span class="list-hint"><kbd>j</kbd>/<kbd>k</kbd> move · <kbd>a</kbd> ack · <kbd>x</kbd> resolve</span>
    </span>
  </div>

  {#if incError}
    <div class="error-banner" role="alert">
      <span>{incError}</span>
      <button type="button" class="copy-btn" onclick={loadIncidents}>retry</button>
    </div>
  {/if}

  <div class="table-wrap">
    <table class="deck alarms-deck" aria-busy={incLoading}>
      <caption class="sr-only">Alarm incidents. Select a row, then press a to acknowledge or x to resolve.</caption>
      <thead>
        <tr>
          <th>rule</th><th>group key</th><th class="num">events</th><th>opened</th>
          <th>last event</th><th>status</th><th>actions</th>
        </tr>
      </thead>
      <tbody>
        {#if incidents === null && incLoading}
          {#each Array.from({ length: 3 }) as _, i (i)}
            <tr class="skeleton-row" aria-hidden="true">
              {#each Array.from({ length: 7 }) as _, c (c)}<td><span class="skeleton-bar short"></span></td>{/each}
            </tr>
          {/each}
        {:else if incidents === null}
          <tr class="empty-row"><td colspan="7"><p>Unable to load incidents</p></td></tr>
        {:else if incidents.length === 0}
          <tr class="empty-row">
            <td colspan="7">
              <p>No {status === "active" ? "open or acknowledged" : status === "all" ? "" : status} incidents</p>
              <p>Incidents appear here when a rule's threshold is crossed.</p>
            </td>
          </tr>
        {:else}
          {#each incidents as inc (inc.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <tr
              class="inc-row"
              class:is-selected={inc.id === selectedId}
              data-id={inc.id}
              tabindex="0"
              aria-selected={inc.id === selectedId}
              onclick={() => (selectedId = inc.id)}
              onfocus={() => (selectedId = inc.id)}
            >
              <td class="c-action">{inc.rule_name || inc.rule_id}</td>
              <td class="c-dim">{inc.group_key || "—"}</td>
              <td class="num">{fmtNumber(inc.event_count || 0)}</td>
              <td><time datetime={inc.opened_at} title={fmtExact(inc.opened_at)}>{fmtRelative(inc.opened_at, now)}</time></td>
              <td><time datetime={inc.last_event_at} title={fmtExact(inc.last_event_at)}>{fmtRelative(inc.last_event_at, now)}</time></td>
              <td><span class={"inc-status st-" + inc.status}>{inc.status}</span></td>
              <td class="row-actions">
                <button type="button" class="copy-btn" disabled={inc.status !== "open" || busyId === inc.id} onclick={() => incidentAction(inc, "ack")}>ack</button>
                <button type="button" class="copy-btn" disabled={inc.status === "resolved" || busyId === inc.id} onclick={() => incidentAction(inc, "resolve")}>resolve</button>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  <div class="section-head">
    <h2 class="section-title">rules · {rules ? fmtNumber(rules.length) : "…"}</h2>
    <span class="section-tools">
      <button type="button" class="copy-btn primary" bind:this={newRuleBtn} onclick={() => (ruleFormOpen = true)} aria-expanded={ruleFormOpen}>
        + new rule <kbd>n</kbd>
      </button>
    </span>
  </div>

  {#if ruleFormOpen}
    <RuleForm {instances} onClose={closeRuleForm} onCreated={() => { closeRuleForm(); loadRules(); }} />
  {/if}

  {#if ruleError}
    <div class="error-banner" role="alert">
      <span>{ruleError}</span>
      <button type="button" class="copy-btn" onclick={loadRules}>retry</button>
    </div>
  {/if}

  <div class="table-wrap">
    <table class="deck alarms-deck" aria-busy={ruleLoading}>
      <caption class="sr-only">Alarm rules</caption>
      <thead>
        <tr>
          <th>name</th><th>filter</th><th>group by</th><th>threshold</th>
          <th>channel</th><th>enabled</th><th>actions</th>
        </tr>
      </thead>
      <tbody>
        {#if rules === null && ruleLoading}
          {#each Array.from({ length: 3 }) as _, i (i)}
            <tr class="skeleton-row" aria-hidden="true">
              {#each Array.from({ length: 7 }) as _, c (c)}<td><span class="skeleton-bar short"></span></td>{/each}
            </tr>
          {/each}
        {:else if rules === null}
          <tr class="empty-row"><td colspan="7"><p>Unable to load rules</p></td></tr>
        {:else if rules.length === 0}
          <tr class="empty-row">
            <td colspan="7">
              <p>No alarm rules defined</p>
              <p>Press <kbd>n</kbd> or use “+ new rule” — the brute-force template is a good start.</p>
            </td>
          </tr>
        {:else}
          {#each rules as rule (rule.id)}
            <tr>
              <td class="c-action">{rule.name}</td>
              <td class="c-dim">{filterSummary(rule.filter)}</td>
              <td class="c-dim">{rule.group_by && rule.group_by.length ? rule.group_by.join(", ") : "—"}</td>
              <td>≥{rule.threshold} in {fmtWindow(rule.window_seconds)}</td>
              <td class="c-dim" title={rule.notify_target || ""}>{rule.notify_channel}{rule.notify_target ? " → " + rule.notify_target : ""}</td>
              <td>
                <button
                  type="button"
                  class={"toggle " + (rule.enabled ? "on" : "off")}
                  role="switch"
                  aria-checked={rule.enabled}
                  aria-label={"Enable rule " + rule.name}
                  onclick={() => toggleRule(rule)}
                >{rule.enabled ? "on" : "off"}</button>
              </td>
              <td class="row-actions">
                {#if confirmId === rule.id}
                  <span role="alert">delete “{rule.name}”?</span>
                  <button type="button" class="copy-btn danger" onclick={() => deleteRule(rule)}>confirm</button>
                  <button type="button" class="copy-btn" onclick={() => (confirmId = null)}>cancel</button>
                {:else}
                  <button type="button" class="copy-btn" onclick={() => (confirmId = rule.id)}>delete</button>
                {/if}
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</section>
