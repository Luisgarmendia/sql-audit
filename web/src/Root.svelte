<script>
  import App from "./App.svelte";
  import Login from "./lib/Login.svelte";
  import { auth } from "./lib/auth.svelte.js";
</script>

{#if auth.token}
  <App />
{:else}
  <Login />
{/if}
