<script>
  import App from "./App.svelte";
  import Login from "./lib/Login.svelte";
  import { apiJSON } from "./lib/api.js";
  import { auth, setIdentity } from "./lib/auth.svelte.js";
  import { t } from "./lib/i18n.svelte.js";
  import { loadPlatformZone, platformZone } from "./lib/platformZone.svelte.js";
  import { untrack } from "svelte";

  // Resolve who the token belongs to before rendering the console, so a viewer
  // never sees enabled write controls. A 401 clears the token (api.js).
  $effect(() => {
    const token = auth.token;
    if (!token || auth.ready) return;
    apiJSON("/api/auth/me")
      .then((me) => {
        if (auth.token === token) setIdentity(me);
      })
      .catch((err) => {
        // 401 already signed out; any other failure (e.g. an older server
        // without /api/auth/me) falls back to the admin token behaviour.
        if (err?.status !== 401 && auth.token === token) setIdentity({ method: "admin_token", user: { role: "admin" } });
      });
  });

  // Read the platform zone before showing any time.
  $effect(() => {
    if (auth.token && auth.ready) untrack(loadPlatformZone);
  });

  $effect(() => {
    if (typeof document !== "undefined") document.title = t("app.title");
  });
</script>

{#if auth.token && auth.ready && platformZone.status !== "loading"}
  <App />
{:else if auth.token}
  <div class="login-page"><p class="c-faint" role="status">{t("common.loading")}</p></div>
{:else}
  <Login />
{/if}
