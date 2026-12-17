<script>
  import { onMount, tick } from "svelte";
  import { apiJSON } from "./api.js";
  import { auth, setToken } from "./auth.svelte.js";
  import { locale, setLocale, t } from "./i18n.svelte.js";
  import ThemeToggle from "./ThemeToggle.svelte";

  // "directory" = Usuario + Contraseña; "token" = admin token. Directory is the
  // default; a 503 "directory login is not configured" switches to the token form.
  let mode = $state("directory");
  let notConfigured = $state(false);
  let username = $state("");
  let password = $state("");
  let value = $state("");
  let busy = $state(false);
  let rejected = $state("");
  let inputEl = $state();

  onMount(() => inputEl?.focus());

  async function switchMode(next) {
    mode = next;
    rejected = "";
    await tick();
    inputEl?.focus();
  }

  async function submitDirectory() {
    const user = username.trim();
    if (!user || !password || busy) return;
    busy = true;
    rejected = "";
    try {
      const res = await fetch("/api/auth/login", {
        method: "POST",
        headers: { "Content-Type": "application/json", Accept: "application/json" },
        body: JSON.stringify({ username: user, password }),
      });
      let body = null;
      try {
        body = await res.json();
      } catch {
        body = null;
      }
      if (res.ok && body?.token) {
        password = "";
        setToken(body.token);
        return;
      }
      if (res.status === 503) {
        notConfigured = true;
        await switchMode("token");
        return;
      }
      password = "";
      rejected =
        res.status === 401
          ? t("login.invalidCredentials")
          : res.status === 403
            ? t("login.notInGroup")
            : res.status === 429
              ? tooMany(res)
              : res.status === 502
                ? t("login.directoryUnavailable")
                : t("login.signInFailed") + ": " + (body?.error || res.status);
      inputEl?.focus();
    } catch (err) {
      rejected = t("login.signInFailed") + ": " + (err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  // Retry-After (seconds) -> "5 min 30 s"; empty when absent or not a number.
  function waitText(header) {
    const secs = Math.ceil(Number(header));
    if (!header || !Number.isFinite(secs) || secs < 1) return "";
    const min = Math.floor(secs / 60);
    const sec = secs % 60;
    if (min === 0) return t("login.waitSec", { sec });
    return sec === 0 ? t("login.waitMin", { min }) : t("login.waitMinSec", { min, sec });
  }

  function tooMany(res) {
    const wait = waitText(res.headers.get("Retry-After"));
    return wait ? t("login.tooManyAttemptsWait", { wait }) : t("login.tooManyAttempts");
  }

  let message = $derived(rejected || auth.notice);

  async function submit(event) {
    event.preventDefault();
    if (mode === "directory") return submitDirectory();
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
          ? t("login.tokenRejected")
          : t("login.verifyFailed") + ": " + (err instanceof Error ? err.message : String(err));
      inputEl?.focus();
    } finally {
      busy = false;
    }
  }
</script>

<div class="login-page">
  <form class="login" onsubmit={submit}>
    <div class="login-head">
      <div class="brand">
        <img class="brand-mark" src="/favicon.svg" alt="" aria-hidden="true" width="18" height="18" />
        <span class="brand-name">sqlaudit</span>
        <span class="brand-path">/login</span>
      </div>
      <ThemeToggle />
    </div>
    {#if mode === "directory"}
      <label class="login-label" for="login-user">{t("login.userLabel")}</label>
      <input
        id="login-user"
        bind:this={inputEl}
        bind:value={username}
        autocomplete="username"
        spellcheck="false"
        placeholder="DOMINIO\usuario"
        aria-describedby="login-hint login-msg"
        aria-invalid={rejected ? "true" : undefined}
      />
      <label class="login-label" for="login-pass">{t("login.passwordLabel")}</label>
      <input
        id="login-pass"
        type="password"
        bind:value={password}
        autocomplete="current-password"
        aria-describedby="login-hint login-msg"
        aria-invalid={rejected ? "true" : undefined}
      />
    {:else}
      <label class="login-label" for="admin-token">{t("login.tokenLabel")}</label>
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
    {/if}
    <div id="login-msg" class="login-msg" role="alert">{message}</div>
    <button
      type="submit"
      class="mini-btn login-submit"
      disabled={busy || (mode === "directory" ? !username.trim() || !password : !value.trim())}
    >
      {busy ? t("login.checking") : mode === "directory" ? t("login.signIn") : t("login.unlock")}
    </button>
    {#if mode === "directory"}
      <button type="button" class="login-link" onclick={() => switchMode("token")}>{t("login.useToken")}</button>
      <p id="login-hint" class="login-hint">{t("login.directoryHint")}</p>
    {:else}
      {#if !notConfigured}
        <button type="button" class="login-link" onclick={() => switchMode("directory")}>{t("login.useDirectory")}</button>
      {/if}
      <p id="login-hint" class="login-hint">
        {notConfigured ? t("login.notConfigured") + " " : ""}{t("login.hint")}
      </p>
    {/if}
    <div class="login-lang" role="group" aria-label={t("common.switchLang")}>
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
    </div>
  </form>
</div>
