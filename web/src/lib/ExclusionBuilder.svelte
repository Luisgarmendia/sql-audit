<script>
  import { onDestroy, onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import { canSave, createPreview, conditionText, eventConditions, fieldName, limitText, needsConfirm, openEditors, readBack, RULE_FIELDS, warningText } from "./exclusionRule.js";
  import { fmtDateTime, fmtExact, fmtNumber } from "./format.js";
  import { t } from "./i18n.svelte.js";

  // With `event` or `offered` the criteria are chosen among known values; with
  // `rule` a saved rule is edited; otherwise `initial` holds the criteria of a
  // new rule.
  let { event = null, offered = null, rule = null, initial = null, instanceId = "", scopeOptions = [], range = "24h", onSaved, onCancel } = $props();

  let ro = $derived(auth.role === "viewer");

  const start = untrack(() => rule?.conditions ?? initial ?? [{ field: "principal", pattern: "" }]);
  let rows = $state(start.map(({ field, pattern }, id) => ({ id, field, pattern, typed: false })));
  let nextId = start.length;
  let ticked = $state({});
  let scope = $state(untrack(() => (rule ? (rule.instance_id ?? "") : (event?.instance_id ?? instanceId))));
  let note = $state(untrack(() => rule?.note ?? ""));
  let preview = $state({ status: "idle" });
  let confirming = $state(false);
  let understood = $state(false);
  let saving = $state(false);
  let saveError = $state("");

  // The known values as they were when the editor opened: a later reload must not
  // drop a ticked one and widen the rule.
  const picking = untrack(() => Boolean(event || offered));
  const choices = untrack(() => [...(offered ?? (event ? eventConditions(event) : []))]);
  const unknownInstance = untrack(() => Boolean(offered) && !instanceId);
  // Typed values are trimmed; values taken from events or saved rules are kept.
  let conditions = $derived(
    (picking ? choices.filter(isTicked) : rows).map((c) => ({
      field: c.field,
      pattern: c.typed ? c.pattern.trim() : c.pattern,
    }))
  );
  let complete = $derived(conditions.length > 0 && conditions.every((c) => c.pattern !== ""));
  let changed = $derived(!rule || JSON.stringify(conditions) !== JSON.stringify(start.map(({ field, pattern }) => ({ field, pattern }))));
  let result = $derived(preview.status === "ok" ? preview.result : null);
  let options = $derived(
    scope && !scopeOptions.some((o) => o.value === scope) ? [...scopeOptions, { value: scope, label: scope }] : scopeOptions
  );

  const controller = createPreview(
    (body, signal) => apiJSON("/api/exclusions/preview", { method: "POST", body, signal }),
    (next) => {
      preview = next;
      confirming = false;
      understood = false;
    }
  );
  onDestroy(controller.stop);
  onMount(() => {
    const editor = {};
    openEditors.add(editor);
    return () => openEditors.delete(editor);
  });

  // A string, so a reload that brings the same values does not preview again.
  let request = $derived(
    complete ? JSON.stringify({ conditions, range, ...(scope ? { instance_id: scope } : {}) }) : ""
  );

  $effect(() => {
    const body = request ? JSON.parse(request) : null;
    untrack(() => controller.update(body));
  });

  const choiceKey = (c) => c.field + "\u0000" + c.value;

  function isTicked(c) {
    return ticked[choiceKey(c)] ?? c.preselected;
  }

  // Two values of one field can never both match, so ticking one unticks the rest.
  function tickChoice(choice, on) {
    if (on) for (const c of choices) if (c.field === choice.field) ticked[choiceKey(c)] = false;
    ticked[choiceKey(choice)] = on;
  }

  function addRow() {
    rows.push({ id: nextId++, field: "database", pattern: "", typed: true });
  }

  async function submit(e) {
    e.preventDefault();
    if (saving || ro) return;
    saveError = "";
    if (!complete) {
      saveError = t(conditions.length ? "excl.valueRequired" : "excl.noneSelected");
      return;
    }
    if (changed && !canSave(preview, understood)) return;
    if (changed && needsConfirm(preview) && !confirming) {
      confirming = true;
      return;
    }
    const saved = conditions;
    saving = true;
    try {
      if (rule) {
        const body = { note: note.trim(), ...(changed ? { conditions: saved } : {}) };
        await apiJSON("/api/exclusions/" + encodeURIComponent(rule.id), { method: "PATCH", body });
      } else {
        const body = { scope: scope ? "instance" : "global", conditions: saved, note: note.trim() };
        if (scope) body.instance_id = scope;
        await apiJSON("/api/exclusions", { method: "POST", body });
      }
      onSaved?.(readBack(saved));
    } catch (err) {
      saveError = limitText(err instanceof Error ? err.message : String(err));
      confirming = false;
    } finally {
      saving = false;
    }
  }

  function focusOnMount(node) {
    node.focus();
  }

  function keydown(e) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    onCancel?.();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form class="excl-builder" onsubmit={submit} onkeydown={keydown} novalidate autocomplete="off">
  <p class="excl-all"><b>{t("excl.allMust")}</b></p>

  {#if picking}
    <fieldset class="excl-choices">
      <legend>{t(offered ? "excl.chooseIncident" : "excl.choose")}</legend>
      {#each choices as c (choiceKey(c))}
        <label><input type="checkbox" checked={isTicked(c)} onchange={(e) => tickChoice(c, e.currentTarget.checked)} /> <span class="excl-name">{fieldName(c.field)}</span> <span class="mono">{c.value}</span></label>
      {/each}
    </fieldset>
  {:else}
    <ul class="excl-rows">
      {#each rows as row, i (row.id)}
        <li class="excl-row">
          <select aria-label={t("excl.fieldAria", { n: i + 1 })} bind:value={row.field}>
            {#each RULE_FIELDS as field (field)}<option value={field}>{fieldName(field)}</option>{/each}
          </select>
          <input
            class="noise-inline mono"
            aria-label={t("excl.patternAria", { n: i + 1 })}
            bind:value={row.pattern}
            oninput={() => (row.typed = true)}
            use:focusOnMount
          />
          <button type="button" class="copy-btn" disabled={rows.length === 1} aria-label={t("excl.removeAria", { n: i + 1 })} onclick={() => rows.splice(i, 1)}>{t("excl.remove")}</button>
        </li>
      {/each}
    </ul>
    <p>
      <button type="button" class="copy-btn" onclick={addRow}>{t("excl.add")}</button>
      <small class="c-faint"><code>*</code> {t("noise.patternHelpAny")}, <code>?</code> {t("noise.patternHelpOne")}, {t("noise.patternHelpCase")}</small>
    </p>
  {/if}

  {#if complete}<p class="excl-readback">{readBack(conditions)}</p>{/if}
  {#if conditions.some((c) => c.field === "host_name")}<p class="excl-warn" role="note">{t("excl.forge")}</p>{/if}

  <div class="form-grid">
    <label class="fld">
      <span>{t("noise.scope")}</span>
      <select bind:value={scope} disabled={Boolean(rule)}>
        <option value="">{t("noise.allInstances")}</option>
        {#each options as o (o.value)}<option value={o.value}>{o.label}</option>{/each}
      </select>
    </label>
    <label class="fld">
      <span>{t("noise.note")}</span>
      <input bind:value={note} placeholder={t("noise.notePlaceholder")} />
    </label>
  </div>

  {#if unknownInstance && !scope}<p class="excl-warn" role="alert">{t("excl.unknownInstance")}</p>{/if}

  <div class="noise-preview" role="status" aria-live="polite">
    {#if !complete}
      <span class="c-faint">{t(conditions.length ? "excl.valueRequired" : "excl.noneSelected")}</span>
    {:else if preview.status === "error"}
      <span class="fld-err">{t("noise.previewFailed")}: {limitText(preview.error?.message ?? "")}</span>
      <p class="excl-warn">{t("excl.confirmUnknown")}</p>
    {:else if !result}
      <span class="c-faint">{t("noise.checking")}</span>
    {:else}
      <p><b>{t(result.partial ? "excl.togetherSince" : "excl.together", { matched: fmtNumber(result.matched), total: fmtNumber(result.total), period: t("excl.period." + (result.range || range)), from: fmtDateTime(result.covered_from) })}</b></p>
      {#if result.partial}<p class="excl-warn">{t("excl.partial", { from: fmtDateTime(result.covered_from) })}</p>{/if}
      {#if result.conditions?.length > 1}
        <p class="c-faint">{t("excl.perCondition")}</p>
        <ul class="excl-counts">
          {#each result.conditions as c, i (i)}<li>{conditionText(c)}: <b>{fmtNumber(c.matched)}</b></li>{/each}
        </ul>
      {/if}
      {#if result.samples?.length}
        <ul class="noise-samples">
          {#each result.samples as s (s.value)}<li><span class="mono">{s.value || t("noise.emptyValue")}</span> <span class="c-faint">×{fmtNumber(s.count)}</span></li>{/each}
        </ul>
      {/if}
      {#if result.events?.length}
        <p class="c-faint">{t("excl.samples")}</p>
        <ul class="excl-events">
          {#each result.events as ev (ev.id)}
            <li>
              <time datetime={ev.occurred_at} title={fmtExact(ev.occurred_at)}>{fmtDateTime(ev.occurred_at)}</time>
              · {ev.action}{ev.success ? "" : " (" + t("excl.failed") + ")"}
              {#each [["principal", ev.principal], ["database", ev.database_name], ["object", ev.object_name], ["host_name", ev.host_name], ["client_host", ev.client_host], ["application", ev.application_name]] as [field, value] (field)}
                {#if value}· <span class="c-faint">{fieldName(field)}</span> <span class="mono">{value}</span> {/if}
              {/each}
            </li>
          {/each}
        </ul>
      {/if}
      {#if result.warnings?.length}
        <p class="excl-warn"><b>{t("excl.warnings")}</b></p>
        <ul class="excl-warn">
          {#each result.warnings as w (w.code)}<li>{warningText(w)}</li>{/each}
        </ul>
      {/if}
      {#if result.alarm_rules?.length}
        <p class="excl-warn"><b>{t("excl.alarms")}</b></p>
        <ul class="excl-warn">
          {#each result.alarm_rules as a (a.id)}<li>{t("excl.alarmLoses", { name: a.name, count: fmtNumber(a.events) })}</li>{/each}
        </ul>
      {/if}
    {/if}
  </div>

  <p class="excl-warn" role="note">{t("excl.irreversible")}</p>
  {#if confirming}<p class="form-error" role="alert">{t("excl.confirmSave")}</p>{/if}
  {#if (preview.status === "error" || result?.partial) && changed && complete}
    <label class="excl-understood"><input type="checkbox" bind:checked={understood} /> {result?.partial ? t("excl.understoodPartial", { from: fmtDateTime(result.covered_from) }) : t("excl.understood")}</label>
  {/if}
  {#if saveError}<p class="form-error" role="alert">{saveError}</p>{/if}
  <div class="form-actions">
    <button type="submit" class={"copy-btn " + (confirming ? "danger" : "primary")} disabled={ro || saving || (complete && changed && !canSave(preview, understood))} onclick={(e) => e.detail > 1 && e.preventDefault()} title={ro ? t("auth.needsAdmin") : undefined}>
      {saving ? t("noise.saving") : complete && changed && (preview.status === "idle" || preview.status === "loading") ? t("noise.checking") : confirming ? t("excl.saveAnyway") : t(rule ? "excl.save" : "noise.createRule")}
    </button>
    <button type="button" class="copy-btn" onclick={() => onCancel?.()}>{t("common.cancel")}</button>
  </div>
</form>
