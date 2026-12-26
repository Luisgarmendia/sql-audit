<script>
  import { t } from "./i18n.svelte.js";
  import TokensSettings from "./TokensSettings.svelte";
  import SessionsSettings from "./SessionsSettings.svelte";
  import AuditLogSettings from "./AuditLogSettings.svelte";

  // Settings → Security: API tokens, active sessions and the admin audit trail.
  let { refreshToken = 0 } = $props();
</script>

<div class="section-head">
  <h2 class="section-title">{t("security.title")}</h2>
</div>
<p class="form-hint">{t("security.intro")}</p>

<TokensSettings {refreshToken} />
<SessionsSettings {refreshToken} />
<AuditLogSettings {refreshToken} />
