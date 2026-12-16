<script>
  import { onDestroy, tick, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { DASHBOARD_RANGES } from "./constants.js";
  import { fmtNumber } from "./format.js";

  let { instances = [], instance = "", range = "24h", refreshToken = 0, onChange } = $props();

  // Suggestion groups: [api key, label].
  const FIELDS = [
    ["principal", "principal"],
    ["action", "action"],
    ["application", "application"],
    ["database", "database"],
    ["client_host", "client host"],
    ["object", "object"],
  ];
  const FIELD_LABEL = Object.fromEntries(FIELDS);

  let suggestions = $state(null);
  let sugLoading = $state(true);
  let sugError = $state("");
  let rules = $state(null);
  let rulesLoading = $state(true);
  let rulesError = $state("");
  let actionError = $state("");
  let notice = $state("");

  let pending = $state(null); // { field, value, count, loading, matched, total, error }
  let creating = $state(false);
  let confirmBtn = $state();

  let editId = $state(null);
  let editPattern = $state("");
  let editNote = $state("");
  let editError = $state("");
  let confirmDeleteId = $state(null);
  let busyId = $state(null);

  let formOpen = $state(false);
  let formField = $state("principal");
  let formPattern = $state("");
  let formScope = $state("");
  let formNote = $state("");
  let formError = $state("");
  let formSaving = $state(false);
  let preview = $state(null);
  let previewLoading = $state(false);
  let previewError = $state("");
  let newBtn = $state();
  let patternEl = $state();

  let sugSeq = 0;
  let rulesSeq = 0;
  let previewSeq = 0;
  let pendingSeq = 0;
  let previewTimer = null;
  let lastToken = untrack(() => refreshToken);

  function instanceLabel(inst) {
    return inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id;
  }

  let scopeOptions = $derived.by(() => {
    const options = instances.map((inst) => ({ value: inst.id, label: instanceLabel(inst) }));
    if (instance && !options.some((o) => o.value === instance)) {
      options.push({ value: instance, label: instance });
    }
    return options;
  });

  let totalEvents = $derived(suggestions?.total || 0);

  function errMsg(err) {
    return err instanceof Error ? err.message : String(err);
  }

  async function loadSuggestions() {
    const seq = ++sugSeq;
    sugLoading = true;
    try {
      const params = new URLSearchParams({ range });
      if (instance) params.set("instance", instance);
      const data = await apiJSON("/api/exclusions/suggestions?" + params.toString());
      if (seq !== sugSeq) return;
      suggestions = data && {
        ...data,
        fields: Object.fromEntries(
          Object.entries(data.fields ?? {}).map(([key, rows]) => [key, rows ?? []])
        ),
      };
      sugError = "";
    } catch (err) {
      if (seq !== sugSeq) return;
      sugError = "Failed to load suggestions: " + errMsg(err);
    } finally {
      if (seq === sugSeq) sugLoading = false;
    }
  }

  async function loadRules() {
    const seq = ++rulesSeq;
    rulesLoading = true;
    try {
      const qs = instance ? "?instance=" + encodeURIComponent(instance) : "";
      const data = await apiJSON("/api/exclusions" + qs);
      if (seq !== rulesSeq) return;
      rules = data || [];
      rulesError = "";
    } catch (err) {
      if (seq !== rulesSeq) return;
      rulesError = "Failed to load rules: " + errMsg(err);
    } finally {
      if (seq === rulesSeq) rulesLoading = false;
    }
  }

  function reloadAll() {
    loadSuggestions();
    loadRules();
  }

  $effect(() => {
    void range;
    void instance;
    pending = null;
    untrack(() => {
      loadSuggestions();
      if (!formOpen) formScope = instance;
      schedulePreview(0);
    });
  });
  $effect(() => {
    void instance;
    untrack(loadRules);
  });
  $effect(() => {
    if (refreshToken !== lastToken) {
      lastToken = refreshToken;
      untrack(reloadAll);
    }
  });

  onDestroy(() => {
    if (previewTimer) clearTimeout(previewTimer);
  });

  function pct(count) {
    if (!totalEvents) return 0;
    return (count / totalEvents) * 100;
  }

  function fmtPct(count) {
    const p = pct(count);
    if (p === 0) return "0%";
    return p < 0.1 ? "<0.1%" : p.toFixed(p < 10 ? 1 : 0) + "%";
  }

  // ---- one-click exclude ----
  async function startExclude(field, item) {
    const seq = ++pendingSeq;
    pending = { field, value: item.value, count: item.count, loading: true, matched: null, total: null, error: "" };
    try {
      const body = { field, pattern: item.value, range };
      if (instance) body.instance_id = instance;
      const res = await apiJSON("/api/exclusions/preview", { method: "POST", body });
      if (seq !== pendingSeq || !pending) return;
      pending = { ...pending, loading: false, matched: res.matched, total: res.total };
    } catch (err) {
      if (seq !== pendingSeq || !pending) return;
      pending = { ...pending, loading: false, error: "Preview failed: " + errMsg(err) };
    }
    await tick();
    confirmBtn?.focus();
  }

  function cancelExclude() {
    pendingSeq++;
    pending = null;
  }

  async function confirmExclude() {
    if (!pending || pending.loading || creating) return;
    creating = true;
    actionError = "";
    const body = { scope: instance ? "instance" : "global", field: pending.field, pattern: pending.value };
    if (instance) body.instance_id = instance;
    try {
      await apiJSON("/api/exclusions", { method: "POST", body });
      notice = "Excluded " + FIELD_LABEL[pending.field] + " “" + pending.value + "”.";
      pending = null;
      reloadAll();
    } catch (err) {
      actionError = "Exclude failed: " + errMsg(err);
    } finally {
      creating = false;
    }
  }

  // ---- rules table ----
  async function act(path, options, label) {
    actionError = "";
    notice = "";
    try {
      await apiJSON(path, options);
      return true;
    } catch (err) {
      actionError = label + " failed: " + errMsg(err);
      return false;
    }
  }

  async function toggleRule(rule) {
    if (busyId) return;
    busyId = rule.id;
    await act("/api/exclusions/" + encodeURIComponent(rule.id), { method: "PATCH", body: { enabled: !rule.enabled } }, "update rule");
    busyId = null;
    reloadAll();
  }

  async function deleteRule(rule) {
    confirmDeleteId = null;
    busyId = rule.id;
    await act("/api/exclusions/" + encodeURIComponent(rule.id), { method: "DELETE" }, "delete rule");
    busyId = null;
    reloadAll();
  }

  function startEdit(rule) {
    editId = rule.id;
    editPattern = rule.pattern;
    editNote = rule.note || "";
    editError = "";
  }

  async function saveEdit(rule) {
    if (!editPattern.trim()) {
      editError = "pattern is required";
      return;
    }
    busyId = rule.id;
    editError = "";
    try {
      await apiJSON("/api/exclusions/" + encodeURIComponent(rule.id), {
        method: "PATCH",
        body: { pattern: editPattern.trim(), note: editNote.trim() },
      });
      editId = null;
      reloadAll();
    } catch (err) {
      editError = errMsg(err);
    } finally {
      busyId = null;
    }
  }

  function editKeydown(event, rule) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      editId = null;
    } else if (event.key === "Enter") {
      event.preventDefault();
      saveEdit(rule);
    }
  }

  // ---- new rule form with live preview ----
  function schedulePreview(delay = 350) {
    if (previewTimer) clearTimeout(previewTimer);
    previewTimer = null;
    if (!formOpen || !formPattern.trim()) {
      previewSeq++;
      preview = null;
      previewError = "";
      previewLoading = false;
      return;
    }
    previewLoading = true;
    previewTimer = setTimeout(runPreview, delay);
  }

  async function runPreview() {
    previewTimer = null;
    const seq = ++previewSeq;
    try {
      const body = { field: formField, pattern: formPattern.trim(), range };
      if (formScope) body.instance_id = formScope;
      const res = await apiJSON("/api/exclusions/preview", { method: "POST", body });
      if (seq !== previewSeq) return;
      preview = res && { ...res, samples: res.samples ?? [] };
      previewError = "";
    } catch (err) {
      if (seq !== previewSeq) return;
      preview = null;
      previewError = errMsg(err);
    } finally {
      if (seq === previewSeq) previewLoading = false;
    }
  }

  async function openForm() {
    formOpen = true;
    formScope = instance;
    formError = "";
    await tick();
    patternEl?.focus();
  }

  function closeForm() {
    formOpen = false;
    formPattern = "";
    formNote = "";
    formError = "";
    schedulePreview(0);
    tick().then(() => newBtn?.focus());
  }

  async function submitForm(event) {
    event.preventDefault();
    formError = "";
    if (!formPattern.trim()) {
      formError = "pattern is required";
      return;
    }
    const body = {
      scope: formScope ? "instance" : "global",
      field: formField,
      pattern: formPattern.trim(),
      note: formNote.trim(),
    };
    if (formScope) body.instance_id = formScope;
    formSaving = true;
    try {
      await apiJSON("/api/exclusions", { method: "POST", body });
      notice = "Rule created: " + FIELD_LABEL[formField] + " “" + body.pattern + "”.";
      closeForm();
      reloadAll();
    } catch (err) {
      formError = errMsg(err);
    } finally {
      formSaving = false;
    }
  }

  function focusOnMount(node) {
    node.focus();
    node.select?.();
  }

  function scopeText(rule) {
    return rule.scope === "instance" ? rule.instance_id || "instance" : "all instances";
  }

  function rangeText(r) {
    return r === "24h" ? "24 hours" : r === "7d" ? "7 days" : r === "30d" ? "30 days" : r;
  }
</script>

<section class="content noise" aria-busy={sugLoading || rulesLoading}>
  <div class="section-head">
    <h2 class="section-title">noise / exclusions</h2>
    <span class="section-tools">
      <label class="f">
        <span class="f-label">scope</span>
        <select value={instance} onchange={(e) => onChange({ instance: e.currentTarget.value })}>
          <option value="">All instances</option>
          {#each scopeOptions as o (o.value)}<option value={o.value}>{o.label}</option>{/each}
        </select>
      </label>
      <label class="f">
        <span class="f-label">range</span>
        <select value={range} onchange={(e) => onChange({ range: e.currentTarget.value })}>
          {#each DASHBOARD_RANGES as r (r.value)}<option value={r.value}>{r.label}</option>{/each}
        </select>
      </label>
    </span>
  </div>

  <p class="noise-help">
    Rules are applied by the agents inside SQL Server within ~60 s; excluded events are not collected (not retroactive).
  </p>

  {#if notice}
    <p class="form-ok" role="status">{notice}</p>
  {/if}
  {#if actionError}
    <div class="error-banner" role="alert">
      <span>{actionError}</span>
      <button type="button" class="copy-btn" onclick={() => (actionError = "")}>dismiss</button>
    </div>
  {/if}

  <div class="section-head">
    <h2 class="section-title">
      suggestions · last {range}{suggestions ? " · " + fmtNumber(totalEvents) + " events" : ""}
    </h2>
  </div>

  {#if sugError}
    <div class="error-banner" role="alert">
      <span>{sugError}</span>
      <button type="button" class="copy-btn" onclick={loadSuggestions}>retry</button>
    </div>
  {/if}

  {#if pending}
    <div class="panel noise-confirm" role="group" aria-label="Confirm exclusion">
      <span>
        Exclude {FIELD_LABEL[pending.field]} <b class="mono">{pending.value}</b>
        {instance ? "on " + instance : "on all instances"}?
        {#if pending.loading}
          <span class="c-faint">checking impact…</span>
        {:else if pending.error}
          <span class="fld-err">{pending.error}</span>
        {:else}
          Matches <b>{fmtNumber(pending.matched)}</b> of <b>{fmtNumber(pending.total)}</b> events in the last {range}.
        {/if}
        {#if /[*?]/.test(pending.value)}
          <span class="c-faint">The value contains wildcard characters (* ?), so the rule may match more.</span>
        {/if}
      </span>
      <span class="row-actions">
        <button type="button" class="copy-btn primary" bind:this={confirmBtn} disabled={pending.loading || creating} onclick={confirmExclude}>
          {creating ? "excluding…" : "confirm exclude"}
        </button>
        <button type="button" class="copy-btn" onclick={cancelExclude}>cancel</button>
      </span>
    </div>
  {/if}

  {#if suggestions === null && sugLoading}
    <p class="c-faint" role="status">Loading suggestions…</p>
  {:else if suggestions === null}
    <p class="c-faint">Unable to load suggestions.</p>
  {:else if FIELDS.every(([key]) => (suggestions.fields?.[key] ?? []).length === 0)}
    <p class="c-faint">No events in the last {range} for this scope — nothing to suggest yet.</p>
  {:else}
    <div class="noise-grid">
      {#each FIELDS as [key, label] (key)}
        {@const items = suggestions.fields?.[key] ?? []}
        <section class="panel noise-card" aria-labelledby={"sug-" + key}>
          <h3 id={"sug-" + key} class="section-title">{label}</h3>
          {#if items.length === 0}
            <p class="c-faint">no values</p>
          {:else}
            <ul class="noise-list">
              {#each items as item (item.value)}
                <li class="noise-item" class:is-excluded={item.excluded}>
                  <span class="noise-bar" style={"width:" + Math.min(100, pct(item.count)).toFixed(1) + "%"} aria-hidden="true"></span>
                  <span class="noise-val mono" title={item.value}>{item.value === "" ? "(empty)" : item.value}</span>
                  <span class="noise-count">{fmtNumber(item.count)} · {fmtPct(item.count)}</span>
                  {#if item.excluded}
                    <span class="noise-badge">excluded</span>
                  {:else}
                    <button
                      type="button"
                      class="copy-btn"
                      disabled={item.value === ""}
                      aria-label={"Exclude " + label + " " + item.value}
                      onclick={() => startExclude(key, item)}
                    >exclude</button>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/each}
    </div>
  {/if}

  <div class="section-head">
    <h2 class="section-title">rules · {rules ? fmtNumber(rules.length) : "…"}</h2>
    <span class="section-tools">
      <button type="button" class="copy-btn primary" bind:this={newBtn} aria-expanded={formOpen} onclick={openForm}>
        + new rule
      </button>
    </span>
  </div>

  {#if formOpen}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <section
      class="panel"
      aria-labelledby="noise-form-title"
      onkeydown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          closeForm();
        }
      }}
    >
      <header class="panel-head">
        <h2 id="noise-form-title">new exclusion rule</h2>
        <button type="button" class="copy-btn" onclick={closeForm}>close <kbd>esc</kbd></button>
      </header>
      <form class="form-grid" onsubmit={submitForm} novalidate autocomplete="off">
        <label class="fld">
          <span>field</span>
          <select bind:value={formField} onchange={() => schedulePreview()}>
            {#each FIELDS as [key, label] (key)}<option value={key}>{label}</option>{/each}
          </select>
        </label>
        <label class="fld">
          <span>pattern *</span>
          <input
            bind:this={patternEl}
            bind:value={formPattern}
            oninput={() => schedulePreview()}
            required
            aria-describedby="noise-pattern-help"
            aria-invalid={formError && !formPattern.trim() ? "true" : undefined}
          />
          <small id="noise-pattern-help"><code>*</code> any characters, <code>?</code> one character, case-insensitive</small>
        </label>
        <label class="fld">
          <span>scope</span>
          <select bind:value={formScope} onchange={() => schedulePreview()}>
            <option value="">All instances</option>
            {#each scopeOptions as o (o.value)}<option value={o.value}>{o.label}</option>{/each}
          </select>
        </label>
        <label class="fld">
          <span>note</span>
          <input bind:value={formNote} placeholder="why this is noise" />
        </label>
        <div class="wide noise-preview" role="status" aria-live="polite">
          {#if !formPattern.trim()}
            <span class="c-faint">Type a pattern to preview its impact.</span>
          {:else if previewError}
            <span class="fld-err">Preview failed: {previewError}</span>
          {:else if preview && !previewLoading}
            Matches <b>{fmtNumber(preview.matched)}</b> of <b>{fmtNumber(preview.total)}</b> events in the last {rangeText(preview.range || range)}.
            {#if (preview.samples ?? []).length > 0}
              <ul class="noise-samples">
                {#each preview.samples ?? [] as s (s.value)}
                  <li><span class="mono">{s.value || "(empty)"}</span> <span class="c-faint">×{fmtNumber(s.count)}</span></li>
                {/each}
              </ul>
            {/if}
          {:else}
            <span class="c-faint">Checking…</span>
          {/if}
        </div>
        {#if formError}<p class="form-error wide" role="alert">{formError}</p>{/if}
        <div class="form-actions wide">
          <button type="submit" class="copy-btn primary" disabled={formSaving}>{formSaving ? "saving…" : "create rule"}</button>
          <button type="button" class="copy-btn" onclick={closeForm}>cancel</button>
        </div>
      </form>
    </section>
  {/if}

  {#if rulesError}
    <div class="error-banner" role="alert">
      <span>{rulesError}</span>
      <button type="button" class="copy-btn" onclick={loadRules}>retry</button>
    </div>
  {/if}

  <div class="table-wrap">
    <table class="deck alarms-deck" aria-busy={rulesLoading}>
      <caption class="sr-only">Exclusion rules</caption>
      <thead>
        <tr>
          <th>scope</th><th>field</th><th>pattern</th><th>note</th><th>enabled</th><th>actions</th>
        </tr>
      </thead>
      <tbody>
        {#if rules === null && rulesLoading}
          {#each Array.from({ length: 3 }) as _, i (i)}
            <tr class="skeleton-row" aria-hidden="true">
              {#each Array.from({ length: 6 }) as _, c (c)}<td><span class="skeleton-bar short"></span></td>{/each}
            </tr>
          {/each}
        {:else if rules === null}
          <tr class="empty-row"><td colspan="6"><p>Unable to load rules</p></td></tr>
        {:else if rules.length === 0}
          <tr class="empty-row">
            <td colspan="6">
              <p>No exclusion rules defined</p>
              <p>Use “exclude” on a suggestion above or “+ new rule”.</p>
            </td>
          </tr>
        {:else}
          {#each rules as rule (rule.id)}
            <tr class:c-faint={!rule.enabled}>
              <td class="c-dim">{scopeText(rule)}</td>
              <td>{FIELD_LABEL[rule.field] || rule.field}</td>
              {#if editId === rule.id}
                <td>
                  <input
                    class="noise-inline"
                    aria-label={"Pattern for rule " + rule.id}
                    bind:value={editPattern}
                    onkeydown={(e) => editKeydown(e, rule)}
                    use:focusOnMount
                  />
                  {#if editError}<em class="fld-err" role="alert">{editError}</em>{/if}
                </td>
                <td>
                  <input
                    class="noise-inline"
                    aria-label={"Note for rule " + rule.id}
                    bind:value={editNote}
                    onkeydown={(e) => editKeydown(e, rule)}
                  />
                </td>
              {:else}
                <td class="c-action mono">{rule.pattern}</td>
                <td class="c-dim">{rule.note || "—"}</td>
              {/if}
              <td>
                <button
                  type="button"
                  class={"toggle " + (rule.enabled ? "on" : "off")}
                  role="switch"
                  aria-checked={rule.enabled}
                  aria-label={"Enable rule " + rule.field + " " + rule.pattern}
                  disabled={busyId === rule.id}
                  onclick={() => toggleRule(rule)}
                >{rule.enabled ? "on" : "off"}</button>
              </td>
              <td class="row-actions">
                {#if editId === rule.id}
                  <button type="button" class="copy-btn primary" disabled={busyId === rule.id} onclick={() => saveEdit(rule)}>save</button>
                  <button type="button" class="copy-btn" onclick={() => (editId = null)}>cancel</button>
                {:else if confirmDeleteId === rule.id}
                  <span role="alert">delete “{rule.pattern}”?</span>
                  <button type="button" class="copy-btn danger" onclick={() => deleteRule(rule)}>confirm</button>
                  <button type="button" class="copy-btn" onclick={() => (confirmDeleteId = null)}>cancel</button>
                {:else}
                  <button type="button" class="copy-btn" onclick={() => startEdit(rule)}>edit</button>
                  <button type="button" class="copy-btn" onclick={() => (confirmDeleteId = rule.id)}>delete</button>
                {/if}
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</section>
