<script>
  import { onDestroy, tick, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { exactPattern } from "./exclusionPattern.js";
  import { NOISE_RANGES } from "./constants.js";
  import { fmtNumber } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");

  let { instances = [], instance = "", range = "24h", refreshToken = 0, onChange } = $props();

  // Suggestion groups: API field keys.
  const FIELDS = ["principal", "action", "application", "database", "client_host", "object"];

  function fieldLabel(key) {
    return t("noiseField." + key);
  }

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
      sugError = t("noise.loadSuggestionsFailed") + ": " + errMsg(err);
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
      rulesError = t("noise.loadRulesFailed") + ": " + errMsg(err);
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
    pending = { field, value: item.value, pattern: exactPattern(item.value), count: item.count, loading: true, matched: null, total: null, error: "" };
    try {
      const body = { field, pattern: pending.pattern, range };
      if (instance) body.instance_id = instance;
      const res = await apiJSON("/api/exclusions/preview", { method: "POST", body });
      if (seq !== pendingSeq || !pending) return;
      pending = { ...pending, loading: false, matched: res.matched, total: res.total };
    } catch (err) {
      if (seq !== pendingSeq || !pending) return;
      pending = { ...pending, loading: false, error: t("noise.previewFailed") + ": " + errMsg(err) };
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
    const body = { scope: instance ? "instance" : "global", field: pending.field, pattern: pending.pattern };
    if (instance) body.instance_id = instance;
    try {
      await apiJSON("/api/exclusions", { method: "POST", body });
      notice = t("noise.excludedNotice", {
        field: fieldLabel(pending.field),
        value: pending.value,
      });
      pending = null;
      reloadAll();
    } catch (err) {
      actionError = t("noise.excludeFailed") + ": " + errMsg(err);
    } finally {
      creating = false;
    }
  }

  // ---- rules table ----
  async function act(path, options, failKey) {
    actionError = "";
    notice = "";
    try {
      await apiJSON(path, options);
      return true;
    } catch (err) {
      actionError = t(failKey) + ": " + errMsg(err);
      return false;
    }
  }

  async function toggleRule(rule) {
    if (busyId) return;
    busyId = rule.id;
    await act("/api/exclusions/" + encodeURIComponent(rule.id), { method: "PATCH", body: { enabled: !rule.enabled } }, "noise.updateRuleFailed");
    busyId = null;
    reloadAll();
  }

  async function deleteRule(rule) {
    confirmDeleteId = null;
    busyId = rule.id;
    await act("/api/exclusions/" + encodeURIComponent(rule.id), { method: "DELETE" }, "noise.deleteRuleFailed");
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
      editError = t("noise.patternRequired");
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
      formError = t("noise.patternRequired");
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
      notice = t("noise.ruleCreatedNotice", {
        field: fieldLabel(formField),
        pattern: body.pattern,
      });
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
    return rule.scope === "instance"
      ? rule.instance_id || t("noise.instanceFallback")
      : t("noise.allInstances");
  }

  function rangeText(r) {
    if (r === "24h") return t("noise.range24h");
    if (r === "7d") return t("noise.range7d");
    if (r === "30d") return t("noise.range30d");
    return r;
  }
</script>

<section class="content noise" aria-busy={sugLoading || rulesLoading}>
  <div class="section-head">
    <h2 class="section-title">{t("noise.scopeTitle")}</h2>
    <span class="section-tools">
      <label class="f">
        <span class="f-label">{t("noise.scope")}</span>
        <select value={instance} onchange={(e) => onChange({ instance: e.currentTarget.value })}>
          <option value="">{t("noise.allInstances")}</option>
          {#each scopeOptions as o (o.value)}<option value={o.value}>{o.label}</option>{/each}
        </select>
      </label>
      <label class="f">
        <span class="f-label">{t("noise.range")}</span>
        <select value={range} onchange={(e) => onChange({ range: e.currentTarget.value })}>
          {#each NOISE_RANGES as r (r.value)}<option value={r.value}>{t("range." + r.value)}</option>{/each}
        </select>
      </label>
    </span>
  </div>

  <p class="noise-help">
    {t("noise.help")}
  </p>

  {#if notice}
    <p class="form-ok" role="status">{notice}</p>
  {/if}
  {#if actionError}
    <div class="error-banner" role="alert">
      <span>{actionError}</span>
      <button type="button" class="copy-btn" onclick={() => (actionError = "")}>{t("common.dismiss")}</button>
    </div>
  {/if}

  <div class="section-head">
    <h2 class="section-title">
      {t("noise.suggestionsTitle", { range })}{suggestions ? t("noise.suggestionsCount", { n: fmtNumber(totalEvents) }) : ""}
    </h2>
  </div>

  {#if sugError}
    <div class="error-banner" role="alert">
      <span>{sugError}</span>
      <button type="button" class="copy-btn" onclick={loadSuggestions}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if pending}
    <div class="panel noise-confirm" role="group" aria-label={t("noise.confirmAria")}>
      <span>
        {t("noise.confirmExcludePrefix")} {fieldLabel(pending.field)} <b class="mono">{pending.value}</b>
        {instance ? t("noise.onInstance", { instance }) : t("noise.onAllInstances")}?
        {#if pending.loading}
          <span class="c-faint">{t("noise.checkingImpact")}</span>
        {:else if pending.error}
          <span class="fld-err">{pending.error}</span>
        {:else}
          {t("noise.matchesPrefix")} <b>{fmtNumber(pending.matched)}</b> {t("noise.matchesMid")} <b>{fmtNumber(pending.total)}</b> {t("noise.matchesSuffix", { range })}
        {/if}
      </span>
      <span class="row-actions">
        <button type="button" class="copy-btn primary" bind:this={confirmBtn} disabled={pending.loading || creating} onclick={confirmExclude}>
          {creating ? t("noise.excluding") : t("noise.confirmExclude")}
        </button>
        <button type="button" class="copy-btn" onclick={cancelExclude}>{t("common.cancel")}</button>
      </span>
    </div>
  {/if}

  {#if suggestions === null && sugLoading}
    <p class="c-faint" role="status">{t("noise.loadingSuggestions")}</p>
  {:else if suggestions === null}
    <p class="c-faint">{t("noise.unableSuggestions")}</p>
  {:else if FIELDS.every((key) => (suggestions.fields?.[key] ?? []).length === 0)}
    <p class="c-faint">{t("noise.noneForRange", { range })}</p>
  {:else}
    <div class="noise-grid">
      {#each FIELDS as key (key)}
        {@const items = suggestions.fields?.[key] ?? []}
        <section class="panel noise-card" aria-labelledby={"sug-" + key}>
          <h3 id={"sug-" + key} class="section-title">{fieldLabel(key)}</h3>
          {#if items.length === 0}
            <p class="c-faint">{t("noise.noValues")}</p>
          {:else}
            <ul class="noise-list">
              {#each items as item (item.value)}
                <li class="noise-item" class:is-excluded={item.excluded}>
                  <span class="noise-bar" style={"width:" + Math.min(100, pct(item.count)).toFixed(1) + "%"} aria-hidden="true"></span>
                  <span class="noise-val mono" title={item.value}>{item.value === "" ? t("noise.emptyValue") : item.value}</span>
                  <span class="noise-count">{fmtNumber(item.count)} · {fmtPct(item.count)}</span>
                  {#if item.excluded}
                    <span class="noise-badge">{t("noise.excluded")}</span>
                  {:else}
                    <button
                      type="button"
                      class="copy-btn"
                      disabled={ro || item.value === ""}
                      title={ro ? t("auth.needsAdmin") : undefined}
                      aria-label={t("noise.excludeAria", { label: fieldLabel(key), value: item.value })}
                      onclick={() => startExclude(key, item)}
                    >{t("noise.excludeButton")}</button>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/each}
    </div>
  {/if}

  {#if (rules || []).some((rule) => rule.server_side)}
    <p class="noise-help" role="note">{t("noise.serverSideNote")}</p>
  {/if}

  <div class="section-head">
    <h2 class="section-title">{t("noise.rulesTitle", { count: rules ? fmtNumber(rules.length) : "…" })}</h2>
    <span class="section-tools">
      <button type="button" class="copy-btn primary" bind:this={newBtn} aria-expanded={formOpen} disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={openForm}>
        {t("noise.newRule")}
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
        <h2 id="noise-form-title">{t("noise.newRuleTitle")}</h2>
        <button type="button" class="copy-btn" onclick={closeForm}>{t("common.close")} <kbd>esc</kbd></button>
      </header>
      <form class="form-grid" onsubmit={submitForm} novalidate autocomplete="off">
        <label class="fld">
          <span>{t("noise.fieldLabel")}</span>
          <select bind:value={formField} onchange={() => schedulePreview()}>
            {#each FIELDS as key (key)}<option value={key}>{fieldLabel(key)}</option>{/each}
          </select>
        </label>
        <label class="fld">
          <span>{t("noise.patternLabel")}</span>
          <input
            bind:this={patternEl}
            bind:value={formPattern}
            oninput={() => schedulePreview()}
            required
            aria-describedby="noise-pattern-help"
            aria-invalid={formError && !formPattern.trim() ? "true" : undefined}
          />
          <small id="noise-pattern-help"><code>*</code> {t("noise.patternHelpAny")}, <code>?</code> {t("noise.patternHelpOne")}, {t("noise.patternHelpCase")}</small>
        </label>
        <label class="fld">
          <span>{t("noise.scope")}</span>
          <select bind:value={formScope} onchange={() => schedulePreview()}>
            <option value="">{t("noise.allInstances")}</option>
            {#each scopeOptions as o (o.value)}<option value={o.value}>{o.label}</option>{/each}
          </select>
        </label>
        <label class="fld">
          <span>{t("noise.note")}</span>
          <input bind:value={formNote} placeholder={t("noise.notePlaceholder")} />
        </label>
        <div class="wide noise-preview" role="status" aria-live="polite">
          {#if !formPattern.trim()}
            <span class="c-faint">{t("noise.previewPrompt")}</span>
          {:else if previewError}
            <span class="fld-err">{t("noise.previewFailed")}: {previewError}</span>
          {:else if preview && !previewLoading}
            {t("noise.matchesPrefix")} <b>{fmtNumber(preview.matched)}</b> {t("noise.matchesMid")} <b>{fmtNumber(preview.total)}</b> {t("noise.matchesSuffix", { range: rangeText(preview.range || range) })}
            {#if (preview.samples ?? []).length > 0}
              <ul class="noise-samples">
                {#each preview.samples ?? [] as s (s.value)}
                  <li><span class="mono">{s.value || t("noise.emptyValue")}</span> <span class="c-faint">×{fmtNumber(s.count)}</span></li>
                {/each}
              </ul>
            {/if}
          {:else}
            <span class="c-faint">{t("noise.checking")}</span>
          {/if}
        </div>
        {#if formError}<p class="form-error wide" role="alert">{formError}</p>{/if}
        <div class="form-actions wide">
          <button type="submit" class="copy-btn primary" disabled={formSaving}>{formSaving ? t("noise.saving") : t("noise.createRule")}</button>
          <button type="button" class="copy-btn" onclick={closeForm}>{t("common.cancel")}</button>
        </div>
      </form>
    </section>
  {/if}

  {#if rulesError}
    <div class="error-banner" role="alert">
      <span>{rulesError}</span>
      <button type="button" class="copy-btn" onclick={loadRules}>{t("common.retry")}</button>
    </div>
  {/if}

  <div class="table-wrap">
    <table class="deck alarms-deck" aria-busy={rulesLoading}>
      <caption class="sr-only">{t("noise.captionRules")}</caption>
      <thead>
        <tr>
          <th>{t("noise.thScope")}</th><th>{t("noise.thField")}</th><th>{t("noise.thPattern")}</th><th>{t("noise.thNote")}</th><th>{t("noise.thEnabled")}</th><th class="col-actions">{t("noise.thActions")}</th>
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
          <tr class="empty-row"><td colspan="6"><p>{t("noise.unableRules")}</p></td></tr>
        {:else if rules.length === 0}
          <tr class="empty-row">
            <td colspan="6">
              <p>{t("noise.noneRules")}</p>
              <p>{t("noise.noneRulesHint")}</p>
            </td>
          </tr>
        {:else}
          {#each rules as rule (rule.id)}
            <tr class:c-faint={!rule.enabled}>
              <td class="c-dim">{scopeText(rule)}</td>
              <td>{fieldLabel(rule.field)}</td>
              {#if editId === rule.id}
                <td>
                  <input
                    class="noise-inline"
                    aria-label={t("noise.patternAria", { id: rule.id })}
                    bind:value={editPattern}
                    onkeydown={(e) => editKeydown(e, rule)}
                    use:focusOnMount
                  />
                  {#if editError}<em class="fld-err" role="alert">{editError}</em>{/if}
                </td>
                <td>
                  <input
                    class="noise-inline"
                    aria-label={t("noise.noteAria", { id: rule.id })}
                    bind:value={editNote}
                    onkeydown={(e) => editKeydown(e, rule)}
                  />
                </td>
              {:else}
                <td class="c-action mono">
                  {rule.pattern}
                  {#if rule.server_side}
                    <span class="chip" title={t("noise.serverSideNote")}>{t("noise.serverSide")}</span>
                  {/if}
                </td>
                <td class="c-dim">{rule.note || "—"}</td>
              {/if}
              <td>
                <button
                  type="button"
                  class={"toggle " + (rule.enabled ? "on" : "off")}
                  role="switch"
                  aria-checked={rule.enabled}
                  aria-label={t("noise.toggleAria", { field: fieldLabel(rule.field), pattern: rule.pattern })}
                  disabled={ro || busyId === rule.id}
                  title={ro ? t("auth.needsAdmin") : undefined}
                  onclick={() => toggleRule(rule)}
                >{rule.enabled ? t("common.on") : t("common.off")}</button>
              </td>
              <td class="col-actions">
                <span class="row-actions">
                  {#if editId === rule.id}
                    <button type="button" class="copy-btn primary" disabled={busyId === rule.id} onclick={() => saveEdit(rule)}>{t("common.save")}</button>
                    <button type="button" class="copy-btn" onclick={() => (editId = null)}>{t("common.cancel")}</button>
                  {:else if confirmDeleteId === rule.id}
                    <span role="alert">{t("noise.deleteConfirm", { pattern: rule.pattern })}</span>
                    <button type="button" class="copy-btn danger" onclick={() => deleteRule(rule)}>{t("common.confirm")}</button>
                    <button type="button" class="copy-btn" onclick={() => (confirmDeleteId = null)}>{t("common.cancel")}</button>
                  {:else}
                    <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => startEdit(rule)}>{t("common.edit")}</button>
                    <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => (confirmDeleteId = rule.id)}>{t("common.delete")}</button>
                  {/if}
                </span>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</section>
