<script>
  import { onDestroy, onMount, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { CATEGORIES } from "./constants.js";
  import AgentPrepare from "./AgentPrepare.svelte";

  let { mode, instance = null, onClose, onCreated, onUpdated } = $props();

  const initial = untrack(() => ({ mode, instance }));
  const seed = initial.mode === "edit" && initial.instance ? initial.instance : null;
  const seedCategories =
    seed && Array.isArray(seed.categories) && seed.categories.length > 0
      ? [...seed.categories]
      : ["login", "permission", "ddl"];

  let name = $state(seed?.name ?? "");
  let host = $state(seed?.host ?? "");
  let port = $state(initial.mode === "edit" ? (seed?.port ? String(seed.port) : "") : "1433");
  let environment = $state(seed?.environment ?? "");
  let sqlAuth = $state(seed?.sql_auth || (seed?.sql_username ? "sql" : "windows"));
  let auditPath = $state(seed?.audit_path ?? "");
  let sqlUsername = $state(seed?.sql_username ?? "");
  let sqlPassword = $state("");
  let categories = $state(seedCategories);
  let submitting = $state(false);
  let errors = $state({});
  let formError = $state("");
  let created = $state(null);
  let firstEl = $state();
  let panelEl = $state();
  let returnFocus = null;

  let target = $derived(mode === "prepare" ? instance : created);

  function validate() {
    const next = {};
    if (!name.trim()) next.name = "name is required";
    if (!host.trim()) next.host = "host is required";
    const p = Number(port);
    if (port !== "" && (!Number.isInteger(p) || p < 1 || p > 65535)) next.port = "port must be 1–65535";
    if (categories.length === 0) next.categories = "pick at least one category";
    if (mode === "edit" && sqlAuth === "sql" && !sqlUsername.trim()) {
      next.sql_username = "username is required for SQL login";
    }
    return next;
  }

  // Attach a server-side 400 message to the field it names, when recognisable.
  function placeServerError(message) {
    const lower = message.toLowerCase();
    for (const field of ["name", "host", "port", "environment", "categories", "audit_path", "sql_username"]) {
      if (new RegExp("\\b" + field + "\\b").test(lower)) {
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
    const body = { name: name.trim(), host: host.trim(), categories: [...categories] };
    if (mode === "edit") {
      body.port = port === "" ? 0 : Number(port);
      body.environment = environment.trim();
      body.sql_auth = sqlAuth;
      body.audit_path = auditPath.trim();
      if (sqlAuth === "sql") {
        body.sql_username = sqlUsername.trim();
        if (sqlPassword) body.sql_password = sqlPassword;
      }
    } else {
      if (port !== "") body.port = Number(port);
      if (environment.trim()) body.environment = environment.trim();
      body.sql_auth = sqlAuth;
      if (auditPath.trim()) body.audit_path = auditPath.trim();
      if (sqlAuth === "sql") {
        if (sqlUsername.trim()) body.sql_username = sqlUsername.trim();
        if (sqlPassword) body.sql_password = sqlPassword;
      }
    }
    submitting = true;
    try {
      const inst =
        mode === "edit"
          ? await apiJSON("/api/instances/" + encodeURIComponent(instance.id), {
              method: "PATCH",
              body,
            })
          : await apiJSON("/api/instances", { method: "POST", body });
      sqlPassword = "";
      if (mode === "edit") {
        onUpdated?.(inst);
      } else {
        created = inst;
        onCreated?.(inst);
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (err?.status === 409) formError = message || "an instance with this id already exists";
      else placeServerError(message);
    } finally {
      submitting = false;
    }
  }

  function toggleCategory(value, checked) {
    categories = checked ? [...categories, value] : categories.filter((c) => c !== value);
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
    (firstEl || panelEl?.querySelector("button, input"))?.focus();
  });

  onDestroy(() => {
    sqlPassword = "";
    const el = returnFocus;
    if (el && document.contains(el) && typeof el.focus === "function") el.focus();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="panel" aria-labelledby="server-panel-title" bind:this={panelEl} onkeydown={keydown}>
  <header class="panel-head">
    <h2 id="server-panel-title">
      {#if mode === "prepare"}prepare agent · {instance.id}{:else if mode === "edit"}edit server · {instance.id}{:else if created}server added · {created.id}{:else}add server{/if}
    </h2>
    <button type="button" class="copy-btn" onclick={onClose}>close <kbd>esc</kbd></button>
  </header>

  {#if (mode === "add" || mode === "edit") && !created}
    <form class="form-grid" onsubmit={submit} novalidate autocomplete="off">
      <label class="fld">
        <span>name *</span>
        <input bind:this={firstEl} bind:value={name} aria-invalid={errors.name ? "true" : undefined} aria-describedby={errors.name ? "e-name" : undefined} required />
        {#if errors.name}<em id="e-name" class="fld-err">{errors.name}</em>{/if}
      </label>
      <label class="fld">
        <span>host *</span>
        <input bind:value={host} placeholder="sql01.corp.local" aria-invalid={errors.host ? "true" : undefined} aria-describedby={errors.host ? "e-host" : undefined} required />
        {#if errors.host}<em id="e-host" class="fld-err">{errors.host}</em>{/if}
      </label>
      <label class="fld">
        <span>port</span>
        <input bind:value={port} inputmode="numeric" aria-invalid={errors.port ? "true" : undefined} aria-describedby={errors.port ? "e-port" : undefined} />
        {#if errors.port}<em id="e-port" class="fld-err">{errors.port}</em>{/if}
      </label>
      <label class="fld">
        <span>environment</span>
        <input bind:value={environment} placeholder="prod" aria-invalid={errors.environment ? "true" : undefined} />
        {#if errors.environment}<em class="fld-err">{errors.environment}</em>{/if}
      </label>
      <fieldset class="fld-group wide">
        <legend>authentication</legend>
        <label class="check"><input type="radio" name="sql-auth" value="windows" bind:group={sqlAuth} /> Windows integrated</label>
        <label class="check"><input type="radio" name="sql-auth" value="sql" bind:group={sqlAuth} /> SQL login</label>
      </fieldset>
      {#if sqlAuth === "sql"}
        <label class="fld">
          <span>sql username</span>
          <input
            bind:value={sqlUsername}
            autocomplete="off"
            aria-invalid={errors.sql_username ? "true" : undefined}
            aria-describedby={errors.sql_username ? "e-sql-username" : undefined}
          />
          {#if errors.sql_username}<em id="e-sql-username" class="fld-err">{errors.sql_username}</em>{/if}
        </label>
        <label class="fld">
          <span>sql password</span>
          <input
            type="password"
            bind:value={sqlPassword}
            autocomplete="new-password"
            placeholder={mode === "edit" ? "leave blank to keep the current password" : ""}
          />
          <small>sent once, never shown back</small>
        </label>
      {/if}
      <label class="fld wide">
        <span>audit files path</span>
        <input bind:value={auditPath} placeholder="F:\SQLAudit\*.sqlaudit" aria-invalid={errors.audit_path ? "true" : undefined} />
        <small>folder/pattern where SQL Server Audit writes .sqlaudit files</small>
        {#if errors.audit_path}<em class="fld-err">{errors.audit_path}</em>{/if}
      </label>
      <fieldset class="fld-group wide">
        <legend>audited categories</legend>
        {#each CATEGORIES as cat (cat.value)}
          <label class="check">
            <input
              type="checkbox"
              checked={categories.includes(cat.value)}
              onchange={(e) => toggleCategory(cat.value, e.currentTarget.checked)}
            />
            <span class={"cat-tag cat-" + cat.value}>{cat.label}</span>
          </label>
        {/each}
        {#if errors.categories}<em class="fld-err">{errors.categories}</em>{/if}
      </fieldset>
      {#if formError}<p class="form-error wide" role="alert">{formError}</p>{/if}
      <div class="form-actions wide">
        <button type="submit" class="copy-btn primary" disabled={submitting}>
          {submitting
            ? mode === "edit"
              ? "saving…"
              : "adding…"
            : mode === "edit"
              ? "save changes"
              : "add server"}
        </button>
        <button type="button" class="copy-btn" onclick={onClose}>cancel</button>
      </div>
    </form>
  {:else if target}
    {#if created}
      <p class="form-ok" role="status">
        created <b>{created.name || created.id}</b> ({created.id}) · {created.host}{created.port ? ":" + created.port : ""}
      </p>
    {/if}
    <AgentPrepare instance={target} />
  {/if}
</section>
