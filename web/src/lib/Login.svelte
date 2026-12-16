<script>
  import { onMount } from "svelte";
  import { apiJSON } from "./api.js";
  import { auth, setToken } from "./auth.svelte.js";

  let value = $state("");
  let busy = $state(false);
  let rejected = $state("");
  let inputEl = $state();

  onMount(() => inputEl?.focus());

  let message = $derived(rejected || auth.notice);

  async function submit(event) {
    event.preventDefault();
    const candidate = value.trim();
    if (!candidate || busy) return;
    busy = true;
    rejected = "";
    try {
      await apiJSON("/api/session", { token: candidate });
      setToken(candidate);
    } catch (err) {
      rejected =
        err?.status === 401
          ? "Token rejected"
          : "Could not verify token: " + (err instanceof Error ? err.message : String(err));
      inputEl?.focus();
    } finally {
      busy = false;
    }
  }
</script>

<div class="login-page">
  <form class="login" onsubmit={submit}>
    <div class="brand">
      <img class="brand-mark" src="/favicon.svg" alt="" aria-hidden="true" width="18" height="18" />
      <span class="brand-name">sqlaudit</span>
      <span class="brand-path">/login</span>
    </div>
    <label class="login-label" for="admin-token">Admin token</label>
    <input
      id="admin-token"
      type="password"
      bind:this={inputEl}
      bind:value
      autocomplete="off"
      spellcheck="false"
      aria-describedby="login-hint login-msg"
      aria-invalid={rejected ? "true" : undefined}
    />
    <div id="login-msg" class="login-msg" role="alert">{message}</div>
    <button type="submit" class="mini-btn login-submit" disabled={busy || !value.trim()}>
      {busy ? "checking…" : "unlock ⏎"}
    </button>
    <p id="login-hint" class="login-hint">
      Paste the token from controld-data/admin.token (controld logs its path on first start)
    </p>
  </form>
</div>
