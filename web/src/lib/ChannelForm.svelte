<script>
  import { onDestroy, onMount, untrack } from "svelte";
  import { ApiError, apiJSON } from "./api.js";
  import { t } from "./i18n.svelte.js";
  import { CHANNEL_TYPES, channelBody, validateChannelForm } from "./notificationChannels.js";

  // Create (channel = null) or edit a notification channel. The stored URL is
  // never shown: only its host is, and a blank URL on edit keeps it.
  let { channel = null, onClose, onSaved } = $props();

  const original = untrack(() => channel);
  let name = $state(original?.name ?? "");
  let type = $state(original?.type ?? "email");
  let recipients = $state(Array.isArray(original?.recipients) ? original.recipients.join(", ") : "");
  let url = $state("");
  let errors = $state({});
  let formError = $state("");
  let submitting = $state(false);
  let firstEl = $state();
  let returnFocus = null;

  let urlSet = $derived(Boolean(original?.url_set) && original.type === type);

  function keydown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose?.();
    }
  }

  async function submit(event) {
    event.preventDefault();
    formError = "";
    const codes = validateChannelForm(
      { name, type, recipients, url },
      { urlSet: Boolean(original?.url_set), originalType: original?.type ?? "" }
    );
    errors = Object.fromEntries(Object.entries(codes).map(([field, code]) => [field, t(code)]));
    if (Object.keys(errors).length > 0) return;
    const body = channelBody({ name, type, recipients, url });
    submitting = true;
    try {
      const saved = original
        ? await apiJSON("/api/notification-channels/" + encodeURIComponent(original.id), { method: "PUT", body })
        : await apiJSON("/api/notification-channels", { method: "POST", body });
      url = "";
      onSaved?.(saved);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (err instanceof ApiError && err.status === 409) errors = { name: t("channels.err.nameTaken") };
      else formError = t("channels.saveFailed") + ": " + message;
    } finally {
      submitting = false;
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
<section class="panel" aria-labelledby="channel-form-title" onkeydown={keydown}>
  <header class="panel-head">
    <h3 id="channel-form-title" class="section-title">
      {original ? t("channels.formEditTitle", { name: original.name }) : t("channels.formNewTitle")}
    </h3>
    <button type="button" class="copy-btn" onclick={onClose}>{t("common.close")} <kbd>esc</kbd></button>
  </header>
  <form class="form-grid" onsubmit={submit} novalidate>
    <label class="fld">
      <span>{t("channels.fName")}</span>
      <input
        bind:this={firstEl}
        bind:value={name}
        maxlength="100"
        autocomplete="off"
        aria-invalid={errors.name ? "true" : undefined}
        aria-describedby={errors.name ? "channel-name-err" : undefined}
      />
      {#if errors.name}<em class="fld-err" id="channel-name-err" role="alert">{errors.name}</em>{/if}
    </label>
    <label class="fld">
      <span>{t("channels.fType")}</span>
      <select bind:value={type}>
        {#each CHANNEL_TYPES as item (item)}
          <option value={item}>{t("channels.type." + item)}</option>
        {/each}
      </select>
    </label>
    {#if type === "email"}
      <label class="fld wide">
        <span>{t("channels.fRecipients")}</span>
        <input
          type="text"
          bind:value={recipients}
          autocomplete="off"
          spellcheck="false"
          placeholder="dba@example.com, sec@example.com"
          aria-invalid={errors.recipients ? "true" : undefined}
          aria-describedby={"channel-recipients-help" + (errors.recipients ? " channel-recipients-err" : "")}
        />
        <small id="channel-recipients-help">{t("channels.fRecipientsHelp")}</small>
        {#if errors.recipients}<em class="fld-err" id="channel-recipients-err" role="alert">{errors.recipients}</em>{/if}
      </label>
    {:else}
      <label class="fld wide">
        <span>{t("channels.fUrl." + type)}</span>
        <input
          type="url"
          bind:value={url}
          autocomplete="off"
          spellcheck="false"
          placeholder="https://"
          aria-invalid={errors.url ? "true" : undefined}
          aria-describedby={(urlSet ? "channel-url-stored " : "") + (errors.url ? "channel-url-err" : "")}
        />
        {#if urlSet}
          <small id="channel-url-stored">
            {original.url_host
              ? t("channels.fUrlStored", { host: original.url_host })
              : t("channels.fUrlStoredNoHost")}
          </small>
        {/if}
        {#if errors.url}<em class="fld-err" id="channel-url-err" role="alert">{errors.url}</em>{/if}
      </label>
    {/if}
    {#if formError}<p class="form-error wide" role="alert">{formError}</p>{/if}
    <div class="form-actions wide">
      <button type="submit" class="copy-btn primary" disabled={submitting}>
        {submitting ? t("channels.saving") : t("channels.save")}
      </button>
      <button type="button" class="copy-btn" onclick={onClose}>{t("common.cancel")}</button>
    </div>
  </form>
</section>
