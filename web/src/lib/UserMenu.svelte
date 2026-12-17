<script>
  import { signOut } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import { t } from "./i18n.svelte.js";

  let open = $state(false);
  let busy = $state(false);
  let root = $state();
  let btn = $state();

  let name = $derived(auth.user?.display_name || auth.user?.username || "");
  let roleLabel = $derived(t(auth.role === "viewer" ? "auth.roleViewer" : "auth.roleAdmin"));
  let methodLabel = $derived(t(auth.method === "ldap" ? "auth.methodLdap" : "auth.methodToken"));

  function onWindowClick(ev) {
    if (open && root && !root.contains(ev.target)) open = false;
  }

  function onKeydown(ev) {
    if (ev.key === "Escape" && open) {
      open = false;
      btn?.focus();
    }
  }

  async function logout() {
    if (busy) return;
    busy = true;
    await signOut();
  }
</script>

<svelte:window onclick={onWindowClick} />

<span class="user-menu" bind:this={root} onkeydown={onKeydown} role="presentation">
  <button
    type="button"
    class="mini-btn user-btn"
    bind:this={btn}
    aria-haspopup="true"
    aria-expanded={open}
    aria-controls="user-menu-pop"
    onclick={() => (open = !open)}
  >
    <span class="user-name">{name || t("auth.account")}</span>
    <span class={"role-badge " + (auth.role === "viewer" ? "viewer" : "admin")}>{roleLabel}</span>
  </button>
  {#if open}
    <div id="user-menu-pop" class="user-pop" role="group" aria-label={t("auth.account")}>
      <div class="user-line"><b>{name}</b></div>
      {#if auth.user?.username && auth.user.username !== name}
        <div class="user-line c-dim">{auth.user.username}</div>
      {/if}
      <div class="user-line c-dim">{t("auth.role")}: {roleLabel}</div>
      <div class="user-line c-dim">{t("auth.method")}: {methodLabel}</div>
      <button type="button" class="mini-btn user-logout" onclick={logout} disabled={busy} title={t("topbar.lockTitle")}>
        ⏻ {t("auth.logout")}
      </button>
    </div>
  {/if}
</span>
