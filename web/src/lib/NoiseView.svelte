<script>
  import { onDestroy, tick, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import ExclusionBuilder from "./ExclusionBuilder.svelte";
  import { exactPattern } from "./exclusionPattern.js";
  import { conditionText, limitText, readBack, warningText } from "./exclusionRule.js";
  import { NOISE_RANGES } from "./constants.js";
  import { fmtDateTime, fmtExact, fmtNumber } from "./format.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");

  let { instances = [], instance = "", range = "24h", refreshToken = 0, onChange } = $props();

  // Suggestion groups: API field keys.
  const FIELDS = ["principal", "action", "application", "database", "host_name", "client_host", "object"];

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
  let panelEl = $state();

  let confirmDeleteId = $state(null);
  let busyId = $state(null);

  let form = $state(null); // { key, rule, initial } while the rule editor is open
  let formKey = 0;
  let newBtn = $state();

  let sugSeq = 0;
  let rulesSeq = 0;
  let pendingSeq = 0;
  let previewAbort = null;
  onDestroy(() => previewAbort?.abort());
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
    untrack(() => {
      cancelExclude();
      loadSuggestions();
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

  function pct(count) {
    if (!totalEvents) return 0;
    return (count / totalEvents) * 100;
  }

  function fmtPct(count) {
    const p = pct(count);
    if (p === 0) return "0%";
    return p < 0.1 ? "<0.1%" : p.toFixed(p < 10 ? 1 : 0) + "%";
  }

  // ---- confirm panel: one-click exclude and re-enabling a rule ----
  // Nothing is written until the preview has answered; if it failed, the user
  // has to acknowledge that the effect is unknown.
  function newRequest() {
    previewAbort?.abort();
    previewAbort = null;
    return ++pendingSeq;
  }

  async function ask(request, body) {
    const seq = newRequest();
    previewAbort = new AbortController();
    pending = { ...request, loading: true, understood: false, matched: null, total: null, error: "" };
    try {
      const res = await apiJSON("/api/exclusions/preview", { method: "POST", body, signal: previewAbort.signal });
      if (seq !== pendingSeq || !pending) return;
      pending = { ...pending, loading: false, matched: res.matched, total: res.total, warnings: res.warnings, alarm_rules: res.alarm_rules, partial: res.partial, covered_from: res.covered_from };
    } catch (err) {
      if (seq !== pendingSeq || !pending) return;
      pending = { ...pending, loading: false, error: t("noise.previewFailed") + ": " + errMsg(err) };
    }
    await tick();
    // Focus the panel, not its button: a held Enter must not confirm.
    panelEl?.focus();
  }

  const unacknowledged = (p) => Boolean((p.error || p.partial) && !p.understood);

  function startExclude(field, item) {
    const pattern = exactPattern(item.value);
    const body = { field, pattern, range };
    if (instance) body.instance_id = instance;
    return ask({ field, value: item.value, pattern, count: item.count }, body);
  }

  async function storedRule(id) {
    return ((await apiJSON("/api/exclusions")) ?? []).find((r) => r.id === id);
  }

  const version = (r) => JSON.stringify([r.updated_at, r.instance_id, r.enabled, r.conditions]);

  // Previews the rule as stored now, which somebody else may have changed.
  async function startEnable(rule, changed = false) {
    const seq = newRequest();
    pending = { rule, changed, loading: true, understood: false, error: "" };
    let stored;
    try {
      stored = await storedRule(rule.id);
    } catch (err) {
      if (seq !== pendingSeq) return;
      pending = null;
      actionError = t("noise.updateRuleFailed") + ": " + errMsg(err);
      return;
    }
    if (seq !== pendingSeq) return;
    if (!stored || stored.enabled) {
      pending = null;
      if (!stored) actionError = t("noise.updateRuleFailed") + ": " + t("excl.gone");
      reloadAll();
      return;
    }
    const body = { conditions: stored.conditions, range };
    if (stored.instance_id) body.instance_id = stored.instance_id;
    return ask({ rule: stored, changed }, body);
  }

  function cancelExclude() {
    newRequest();
    pending = null;
  }

  async function confirmExclude() {
    if (!pending || creating || pending.loading || unacknowledged(pending)) return;
    const { rule, field, value, pattern } = pending;
    const seq = pendingSeq;
    creating = true;
    actionError = "";
    try {
      if (rule) {
        const stored = await storedRule(rule.id);
        if (seq !== pendingSeq) return;
        if (!stored || version(stored) !== version(rule)) {
          await startEnable(rule, true);
          return;
        }
        await apiJSON("/api/exclusions/" + encodeURIComponent(rule.id), { method: "PATCH", body: { enabled: true } });
        notice = t("excl.enabled", { rule: readBack(rule.conditions) });
      } else {
        const body = { scope: instance ? "instance" : "global", field, pattern };
        if (instance) body.instance_id = instance;
        await apiJSON("/api/exclusions", { method: "POST", body });
        notice = t("noise.excludedNotice", { field: fieldLabel(field), value });
      }
      pending = null;
      reloadAll();
    } catch (err) {
      actionError = t(rule ? "noise.updateRuleFailed" : "noise.excludeFailed") + ": " + limitText(errMsg(err));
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
      actionError = t(failKey) + ": " + limitText(errMsg(err));
      return false;
    }
  }

  async function toggleRule(rule) {
    if (busyId) return;
    if (!rule.enabled) return startEnable(rule);
    cancelExclude();
    busyId = rule.id;
    await act("/api/exclusions/" + encodeURIComponent(rule.id), { method: "PATCH", body: { enabled: false } }, "noise.updateRuleFailed");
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

  // ---- rule editor ----
  function openForm(rule = null, initial = null) {
    form = { key: ++formKey, rule, initial };
    notice = "";
  }

  function closeForm() {
    form = null;
    tick().then(() => newBtn?.focus());
  }

  function saved(text) {
    notice = t("excl.saved", { rule: text });
    pending = null;
    closeForm();
    reloadAll();
  }

  function addCriteria() {
    const { field, pattern } = pending;
    cancelExclude();
    openForm(null, [{ field, pattern }]);
  }

  function scopeText(rule) {
    return rule.scope === "instance"
      ? rule.instance_id || t("noise.instanceFallback")
      : t("noise.allInstances");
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

  {#snippet confirmPanel()}
    <div class="panel noise-confirm" tabindex="-1" bind:this={panelEl} role="group" aria-label={t("noise.confirmAria")}>
      <span>
        {#if pending.rule}
          {t("excl.enableConfirm", { rule: readBack(pending.rule.conditions) })} ({scopeText(pending.rule)})
        {:else}
          {t("noise.confirmExcludePrefix")} {fieldLabel(pending.field)} <b class="mono">{pending.value}</b>
          {instance ? t("noise.onInstance", { instance }) : t("noise.onAllInstances")}?
        {/if}
        {#if pending.loading}
          <span class="c-faint">{t("noise.checkingImpact")}</span>
        {:else if pending.error}
          <span class="fld-err">{pending.error}</span>
        {:else}
          {t("noise.matchesPrefix")} <b>{fmtNumber(pending.matched)}</b> {t("noise.matchesMid")} <b>{fmtNumber(pending.total)}</b> {pending.partial ? t("excl.matchesSince", { from: fmtDateTime(pending.covered_from) }) : t("excl.matchesPeriod", { period: t("excl.period." + range) })}
        {/if}
        {#if pending.changed}<span class="excl-warn excl-line" role="alert">{t("excl.changed")}</span>{/if}
        {#if pending.partial}<span class="excl-warn excl-line">{t("excl.partial", { from: fmtDateTime(pending.covered_from) })}</span>{/if}
        {#each pending.warnings ?? [] as w (w.code)}<span class="excl-warn excl-line">{warningText(w)}</span>{/each}
        {#if pending.alarm_rules?.length}
          <span class="excl-warn excl-line">{t("excl.alarms")}: {pending.alarm_rules.map((a) => t("excl.alarmLoses", { name: a.name, count: fmtNumber(a.events) })).join("; ")}</span>
        {/if}
        {#if pending.field === "host_name" || pending.rule?.conditions.some((c) => c.field === "host_name")}<span class="excl-warn excl-line">{t("excl.forge")}</span>{/if}
        <span class="c-faint excl-line">{t("excl.irreversible")}</span>
        {#if pending.error}<span class="form-error excl-line" role="alert">{t("excl.confirmUnknown")}</span>{/if}
        {#if pending.error || pending.partial}
          <label class="excl-line"><input type="checkbox" checked={pending.understood} onchange={(e) => (pending = { ...pending, understood: e.currentTarget.checked })} /> {pending.partial ? t("excl.understoodPartial", { from: fmtDateTime(pending.covered_from) }) : t("excl.understood")}</label>
        {/if}
      </span>
      <span class="row-actions">
        <button type="button" class="copy-btn primary" disabled={creating || pending.loading || unacknowledged(pending)} onkeydown={(e) => e.repeat && e.preventDefault()} onclick={confirmExclude}>
          {creating
            ? t("noise.saving")
            : pending.loading
              ? t("noise.checking")
              : pending.error || pending.partial || pending.warnings?.length || pending.alarm_rules?.length
                ? t(pending.rule ? "excl.enableAnyway" : "excl.excludeAnyway")
                : t(pending.rule ? "excl.enable" : "noise.confirmExclude")}
        </button>
        {#if !pending.rule}<button type="button" class="copy-btn" onclick={addCriteria}>{t("excl.moreCriteria")}</button>{/if}
        <button type="button" class="copy-btn" onclick={cancelExclude}>{t("common.cancel")}</button>
      </span>
    </div>
  {/snippet}

  {#if pending && !pending.rule}{@render confirmPanel()}{/if}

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
      <button type="button" class="copy-btn primary" bind:this={newBtn} aria-expanded={form !== null} disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => openForm()}>
        {t("noise.newRule")}
      </button>
    </span>
  </div>

  {#if form}
    {#key form.key}
      <section class="panel" aria-labelledby="noise-form-title">
        <header class="panel-head">
          <h2 id="noise-form-title">{t(form.rule ? "excl.editTitle" : "noise.newRuleTitle")}</h2>
          <button type="button" class="copy-btn" onclick={closeForm}>{t("common.close")} <kbd>esc</kbd></button>
        </header>
        <ExclusionBuilder rule={form.rule} initial={form.initial} instanceId={instance} {scopeOptions} {range} onSaved={saved} onCancel={closeForm} />
      </section>
    {/key}
  {/if}

  {#if rulesError}
    <div class="error-banner" role="alert">
      <span>{rulesError}</span>
      <button type="button" class="copy-btn" onclick={loadRules}>{t("common.retry")}</button>
    </div>
  {/if}

  {#if pending?.rule}{@render confirmPanel()}{/if}

  <div class="table-wrap">
    <table class="deck alarms-deck" aria-busy={rulesLoading}>
      <caption class="sr-only">{t("noise.captionRules")}</caption>
      <thead>
        <tr>
          <th>{t("noise.thScope")}</th><th>{t("excl.thConditions")}</th><th>{t("noise.thNote")}</th><th>{t("excl.thWho")}</th><th>{t("noise.thEnabled")}</th><th class="col-actions">{t("noise.thActions")}</th>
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
              <td class="c-action">
                {#if rule.conditions.length > 1}<span class="c-faint">{t("excl.count", { n: rule.conditions.length })}</span>{/if}
                <ul class="excl-conds">
                  {#each rule.conditions as c, i (i)}
                    <li class="excl-cond">{i > 0 ? t("excl.and") + " " : ""}{conditionText(c)}</li>
                  {/each}
                </ul>
                {#if rule.server_side}
                  <span class="chip" title={t("noise.serverSideNote")}>{t("noise.serverSide")}</span>
                {/if}
              </td>
              <td class="c-dim">{rule.note || "—"}</td>
              <td class="c-dim excl-who">
                <span title={fmtExact(rule.created_at)}>{t("excl.createdBy", { user: rule.created_by || "—" })} · {fmtDateTime(rule.created_at)}</span>
                {#if rule.updated_at !== rule.created_at}
                  <span title={fmtExact(rule.updated_at)}>{t("excl.changedBy", { user: rule.updated_by || "—" })} · {fmtDateTime(rule.updated_at)}</span>
                {/if}
              </td>
              <td>
                <button
                  type="button"
                  class={"toggle " + (rule.enabled ? "on" : "off")}
                  role="switch"
                  aria-checked={rule.enabled}
                  aria-label={t("excl.toggle", { rule: readBack(rule.conditions) })}
                  disabled={ro || busyId === rule.id}
                  title={ro ? t("auth.needsAdmin") : undefined}
                  onclick={() => toggleRule(rule)}
                >{rule.enabled ? t("common.on") : t("common.off")}</button>
              </td>
              <td class="col-actions">
                <span class="row-actions">
                  {#if confirmDeleteId === rule.id}
                    <span role="alert">{t("excl.deleteConfirm")}</span>
                    <button type="button" class="copy-btn danger" onclick={() => deleteRule(rule)}>{t("common.confirm")}</button>
                    <button type="button" class="copy-btn" onclick={() => (confirmDeleteId = null)}>{t("common.cancel")}</button>
                  {:else}
                    <button type="button" class="copy-btn" disabled={ro} title={ro ? t("auth.needsAdmin") : undefined} onclick={() => openForm(rule)}>{t("common.edit")}</button>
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
