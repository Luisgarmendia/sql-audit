<script>
  import { onDestroy } from "svelte";
  import { apiDownload, downloadBlob } from "./api.js";
  import { t } from "./i18n.svelte.js";
  import { auth } from "./auth.svelte.js";

  let ro = $derived(auth.role === "viewer");

  let { instance } = $props();

  let os = $state("windows");
  let busy = $state(false);
  let error = $state("");
  let done = $state(null);
  let url = "";

  function revoke() {
    if (url) URL.revokeObjectURL(url);
    url = "";
  }

  async function download(kind) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      const { blob, filename } = await apiDownload(
        "/api/instances/" + encodeURIComponent(instance.id) + "/agent-" + kind + "?os=" + os
      );
      const name =
        filename ||
        (kind === "installer"
          ? os === "windows"
            ? "sqlaudit-agent-setup-" + instance.id + ".exe"
            : "sqlaudit-agent-" + instance.id + ".run"
          : "sqlaudit-agent-" + instance.id + "-" + os + ".zip");
      const saved = await downloadBlob(name, blob);
      if (!saved) return;
      revoke();
      url = URL.createObjectURL(blob);
      done = { name: saved.filename || name, url, os };
    } catch (err) {
      revoke();
      done = null;
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  onDestroy(revoke);
</script>

<div class="prep">
  <fieldset class="fld-group">
    <legend>{t("agentPrepare.osFor")} <b>{instance.name || instance.id}</b></legend>
    <label class="check"><input type="radio" name="agent-os" value="windows" bind:group={os} /> Windows</label>
    <label class="check"><input type="radio" name="agent-os" value="linux" bind:group={os} /> Linux</label>
    <button type="button" class="copy-btn primary" onclick={() => download("installer")} disabled={busy || ro} title={ro ? t("auth.needsAdmin") : undefined}>
      {busy ? t("agentPrepare.preparing") : os === "windows" ? t("agentPrepare.downloadExe") : t("agentPrepare.downloadRun")}
    </button>
    <button type="button" class="copy-btn" onclick={() => download("bundle")} disabled={busy || ro} title={ro ? t("auth.needsAdmin") : undefined}>
      {t("agentPrepare.manualBundle")}
    </button>
  </fieldset>
  {#if error}
    <p class="form-error" role="alert">{error}</p>
  {/if}
  {#if done}
    <p class="form-ok" role="status">
      {t("agentPrepare.downloaded")} <b>{done.name}</b> ·
      <a href={done.url} download={done.name}>{t("common.saveAgain")}</a>
    </p>
    <p class="form-hint">
      {t("agentPrepare.hint")}
    </p>
  {/if}
</div>
