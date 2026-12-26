<script>
  import { t } from "./i18n.svelte.js";
  import TokensSettings from "./TokensSettings.svelte";
  import SessionsSettings from "./SessionsSettings.svelte";
  import MfaSettings from "./MfaSettings.svelte";
  import AuditLogSettings from "./AuditLogSettings.svelte";

  // Settings → Security: API tokens, active sessions, MFA and the audit trail.
  let { refreshToken = 0 } = $props();
</script>

<div class="section-head">
  <h2 class="section-title">{t("security.title")}</h2>
</div>
<p class="form-hint">{t("security.intro")}</p>

<TokensSettings {refreshToken} />
<SessionsSettings {refreshToken} />
<MfaSettings {refreshToken} />
<AuditLogSettings {refreshToken} />
