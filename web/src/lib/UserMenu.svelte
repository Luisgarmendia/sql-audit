<script>
  import { signOut } from "./api.js";
  import { auth } from "./auth.svelte.js";
  import { locale, setLocale, t } from "./i18n.svelte.js";
  import Icon from "./icons/Icon.svelte";
  import ThemeToggle from "./ThemeToggle.svelte";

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
    aria-label={name || t("auth.account")}
    title={name || t("auth.account")}
    onclick={() => (open = !open)}
  >
    <Icon name="user" size={14} />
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
      <div class="user-row">
        <span>{t("usermenu.theme")}</span>
        <ThemeToggle />
      </div>
      <div class="user-row">
        <span>{t("usermenu.language")}</span>
        <span class="lang-toggle" role="group" aria-label={t("common.switchLang")}>
          <button
            type="button"
            class="lang-btn"
            class:active={locale.current === "es"}
            aria-pressed={locale.current === "es"}
            onclick={() => setLocale("es")}
          >ES</button>
          <button
            type="button"
            class="lang-btn"
            class:active={locale.current === "en"}
            aria-pressed={locale.current === "en"}
            onclick={() => setLocale("en")}
          >EN</button>
        </span>
      </div>
      <button type="button" class="mini-btn user-logout" onclick={logout} disabled={busy} title={t("topbar.lockTitle")}>
        ⏻ {t("auth.logout")}
      </button>
    </div>
  {/if}
</span>
