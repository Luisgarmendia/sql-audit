<script>
  import { t } from "./i18n.svelte.js";

  let { status = "offline" } = $props();

  const LABEL_KEYS = {
    connected: "realtime.live",
    reconnecting: "realtime.reconnecting",
    offline: "realtime.offline",
  };
  const TITLE_KEYS = {
    connected: "realtime.title.connected",
    reconnecting: "realtime.title.reconnecting",
    offline: "realtime.title.offline",
  };
  const DOT_CLASSES = {
    connected: "ok",
    reconnecting: "warn",
    offline: "bad",
  };

  let normalized = $derived(LABEL_KEYS[status] ? status : "offline");
  let label = $derived(t(LABEL_KEYS[normalized]));
  let title = $derived(t(TITLE_KEYS[normalized]));
</script>

<span
  class={"live-status " + normalized}
  data-live-state={normalized}
  role="status"
  aria-live="polite"
  title={title}
>
  <span class={"live-dot " + DOT_CLASSES[normalized]} aria-hidden="true"></span>{label}
</span>
