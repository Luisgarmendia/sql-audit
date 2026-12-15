<script>
  import { onDestroy } from "svelte";
  import { apiDownload } from "./api.js";

  let { instance } = $props();

  let os = $state("windows");
  let busy = $state(false);
  let error = $state("");
  let done = $state(null);
  let url = "";

  const HINTS = {
    windows: "unzip on the SQL Server host and run install-windows.ps1 as Administrator",
    linux: "unzip on the SQL Server host and run sudo ./install-systemd.sh",
  };

  function revoke() {
    if (url) URL.revokeObjectURL(url);
    url = "";
  }

  async function download() {
    busy = true;
    error = "";
    done = null;
    revoke();
    try {
      const { blob, filename } = await apiDownload(
        "/api/instances/" + encodeURIComponent(instance.id) + "/agent-bundle?os=" + os
      );
      const name = filename || "sqlaudit-agent-" + instance.id + "-" + os + ".zip";
      url = URL.createObjectURL(blob);
      done = { name, url, os };
      const link = document.createElement("a");
      link.href = url;
      link.download = name;
      document.body.appendChild(link);
      link.click();
      link.remove();
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  onDestroy(revoke);
</script>

<div class="prep">
  <fieldset class="fld-group">
    <legend>agent os for <b>{instance.name || instance.id}</b></legend>
    <label class="check"><input type="radio" name="agent-os" value="windows" bind:group={os} /> Windows</label>
    <label class="check"><input type="radio" name="agent-os" value="linux" bind:group={os} /> Linux</label>
    <button type="button" class="copy-btn primary" onclick={download} disabled={busy}>
      {busy ? "preparing…" : "↓ download bundle"}
    </button>
  </fieldset>
  {#if error}
    <p class="form-error" role="alert">{error}</p>
  {/if}
  {#if done}
    <p class="form-ok" role="status">
      downloaded <b>{done.name}</b> ·
      <a href={done.url} download={done.name}>save again</a>
    </p>
    <p class="form-hint">install: {HINTS[done.os]}</p>
  {/if}
</div>
