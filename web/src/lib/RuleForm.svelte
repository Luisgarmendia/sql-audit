<script>
  import { onDestroy, onMount } from "svelte";
  import { apiJSON } from "./api.js";
  import { CATEGORIES, GROUP_BY_FIELDS } from "./constants.js";

  let { instances = [], onClose, onCreated } = $props();

  let name = $state("");
  let category = $state("");
  let action = $state("");
  let outcome = $state("any");
  let instance = $state("");
  let groupBy = $state([]);
  let threshold = $state("5");
  let windowMin = $state("10");
  let channel = $state("log");
  let target = $state("");
  let submitting = $state(false);
  let errors = $state({});
  let formError = $state("");
  let firstEl = $state();
  let returnFocus = null;

  function applyTemplate() {
    name = "Brute-force logins";
    category = "login";
    action = "LOGIN_FAILED";
    outcome = "any";
    instance = "";
    groupBy = ["principal", "instance_id"];
    threshold = "5";
    windowMin = "10";
    errors = {};
    formError = "";
  }

  function validate() {
    const next = {};
    if (!name.trim()) next.name = "name is required";
    const t = Number(threshold);
    if (!Number.isInteger(t) || t < 1) next.threshold = "threshold must be a whole number ≥ 1";
    const w = Number(windowMin);
    if (!Number.isFinite(w) || w <= 0) next.window = "window must be > 0 minutes";
    if (channel === "webhook" && !/^https?:\/\/\S+$/i.test(target.trim())) {
      next.target = "webhook needs an http(s) URL";
    }
    return next;
  }

  function placeServerError(message) {
    const lower = message.toLowerCase();
    const map = { name: "name", threshold: "threshold", window: "window", notify: "target", webhook: "target" };
    for (const [word, field] of Object.entries(map)) {
      if (lower.includes(word)) {
        errors = { [field]: message };
        return;
      }
    }
    formError = message;
  }

  async function submit(event) {
    event.preventDefault();
    formError = "";
    errors = validate();
    if (Object.keys(errors).length > 0) return;
    const filter = {};
    if (category) filter.category = category;
    if (action.trim()) filter.action = action.trim();
    if (outcome !== "any") filter.success = outcome === "success";
    if (instance) filter.instance = instance;
    const body = {
      name: name.trim(),
      filter,
      group_by: [...groupBy],
      threshold: Number(threshold),
      window_seconds: Math.round(Number(windowMin) * 60),
      notify_channel: channel,
    };
    if (channel === "webhook") body.notify_target = target.trim();
    submitting = true;
    try {
      await apiJSON("/api/alarm-rules", { method: "POST", body });
      onCreated?.();
    } catch (err) {
      placeServerError(err instanceof Error ? err.message : String(err));
    } finally {
      submitting = false;
    }
  }

  function toggleGroup(value, checked) {
    groupBy = checked ? [...groupBy, value] : groupBy.filter((g) => g !== value);
  }

  function keydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  }

  onMount(() => {
    returnFocus = document.activeElement;
    firstEl?.focus();
  });

  onDestroy(() => {
    const el = returnFocus;
    if (el && document.contains(el) && typeof el.focus === "function") el.focus();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel" aria-labelledby="rule-panel-title" onkeydown={keydown}>
  <header class="panel-head">
    <h2 id="rule-panel-title">new alarm rule</h2>
    <span class="panel-actions">
      <button type="button" class="copy-btn" onclick={applyTemplate}>
        template: Brute-force logins (S5 example)
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>close <kbd>esc</kbd></button>
    </span>
  </header>
  <form class="form-grid" onsubmit={submit} novalidate>
    <label class="fld">
      <span>name *</span>
      <input bind:this={firstEl} bind:value={name} aria-invalid={errors.name ? "true" : undefined} required />
      {#if errors.name}<em class="fld-err">{errors.name}</em>{/if}
    </label>
    <label class="fld">
      <span>category</span>
      <select bind:value={category}>
        <option value="">any</option>
        {#each CATEGORIES as cat (cat.value)}<option value={cat.value}>{cat.label}</option>{/each}
      </select>
    </label>
    <label class="fld">
      <span>action</span>
      <input bind:value={action} placeholder="LOGIN_FAILED" />
    </label>
    <label class="fld">
      <span>outcome</span>
      <select bind:value={outcome}>
        <option value="any">any</option>
        <option value="success">success</option>
        <option value="failed">failed</option>
      </select>
    </label>
    <label class="fld">
      <span>instance</span>
      <select bind:value={instance}>
        <option value="">any</option>
        {#each instances as inst (inst.id)}
          <option value={inst.id}>{inst.name && inst.name !== inst.id ? inst.name + " (" + inst.id + ")" : inst.id}</option>
        {/each}
      </select>
    </label>
    <label class="fld">
      <span>threshold (events) *</span>
      <input bind:value={threshold} inputmode="numeric" aria-invalid={errors.threshold ? "true" : undefined} />
      {#if errors.threshold}<em class="fld-err">{errors.threshold}</em>{/if}
    </label>
    <label class="fld">
      <span>window (minutes) *</span>
      <input bind:value={windowMin} inputmode="decimal" aria-invalid={errors.window ? "true" : undefined} />
      {#if errors.window}<em class="fld-err">{errors.window}</em>{/if}
    </label>
    <label class="fld">
      <span>channel</span>
      <select bind:value={channel}>
        <option value="log">log</option>
        <option value="webhook">webhook</option>
      </select>
    </label>
    {#if channel === "webhook"}
      <label class="fld">
        <span>webhook url *</span>
        <input type="url" bind:value={target} placeholder="webhook endpoint (http or https URL)" aria-invalid={errors.target ? "true" : undefined} />
        {#if errors.target}<em class="fld-err">{errors.target}</em>{/if}
      </label>
    {/if}
    <fieldset class="fld-group wide">
      <legend>group by (one incident per distinct combination)</legend>
      {#each GROUP_BY_FIELDS as field (field.value)}
        <label class="check">
          <input
            type="checkbox"
            checked={groupBy.includes(field.value)}
            onchange={(e) => toggleGroup(field.value, e.currentTarget.checked)}
          />
          <span>{field.label}</span>
        </label>
      {/each}
    </fieldset>
    {#if formError}<p class="form-error wide" role="alert">{formError}</p>{/if}
    <div class="form-actions wide">
      <button type="submit" class="copy-btn primary" disabled={submitting}>
        {submitting ? "creating…" : "create rule"}
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>cancel</button>
    </div>
  </form>
</section>
