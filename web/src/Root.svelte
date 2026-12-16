<script>
  import App from "./App.svelte";
  import Login from "./lib/Login.svelte";
  import { auth } from "./lib/auth.svelte.js";
  import { t } from "./lib/i18n.svelte.js";

  $effect(() => {
    if (typeof document !== "undefined") document.title = t("app.title");
  });
</script>

{#if auth.token}
  <App />
{:else}
  <Login />
{/if}
