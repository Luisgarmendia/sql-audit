<script>
  import { t } from "./i18n.svelte.js";

  let { toasts = [], onDismiss = () => {}, onActivate = () => {} } = $props();

  function toastTitle(toast) {
    return t(toast.titleKey, toast.vars || {});
  }

  function toastMessage(toast) {
    return toast.messageKey ? t(toast.messageKey, toast.vars || {}) : "";
  }
</script>

<div class="toast-center" aria-live="polite" aria-label={t("toast.regionAria")}>
  {#each toasts as toast (toast.id)}
    <div
      class={"toast " + (toast.kind || "info")}
      role={toast.kind === "alert" ? "alert" : "status"}
      data-toast-id={toast.id}
      data-view={toast.view || ""}
    >
      <button type="button" class="toast-body" onclick={() => onActivate(toast)}>
        <span class="toast-title">
          {toastTitle(toast)}
          {#if (toast.count || 1) > 1}
            <span class="toast-count" aria-label={t("toast.count", { count: toast.count })}>
              {t("toast.count", { count: toast.count })}
            </span>
          {/if}
        </span>
        <span class="toast-message">{toastMessage(toast)}</span>
      </button>
      <button
        type="button"
        class="toast-dismiss"
        aria-label={t("toast.dismiss", { title: toastTitle(toast) })}
        onclick={() => onDismiss(toast.id)}
      >
        ×
      </button>
    </div>
  {/each}
</div>
