<script>
  import { t } from "./i18n.svelte.js";

  // Multi-select of notification channels (checkbox group, keyboard friendly).
  let { channels = [], selected = [], onChange, onCreate = null, legend = "", help = "", error = "", legacy = "", idPrefix = "picker" } = $props();

  function toggle(id, checked) {
    const next = checked ? [...selected, id] : selected.filter((item) => item !== id);
    onChange?.([...new Set(next)]);
  }
</script>

<fieldset class="fld-group wide channel-picker" aria-describedby={idPrefix + "-help"}>
  <legend>{legend || t("picker.legend")}</legend>
  {#if channels.length === 0}
    <p class="c-faint">{t("picker.none")}</p>
  {/if}
  {#each channels as channel (channel.id)}
    <label class="check">
      <input
        type="checkbox"
        checked={selected.includes(channel.id)}
        onchange={(event) => toggle(channel.id, event.currentTarget.checked)}
      />
      <span>
        {channel.name} <small class="c-faint">· {t("channels.type." + channel.type)}{channel.enabled === false ? " " + t("picker.disabledSuffix") : ""}</small>
      </span>
    </label>
  {/each}
  <small id={idPrefix + "-help"}>{help || t("picker.help")}</small>
  {#if legacy}<small class="c-faint">{legacy}</small>{/if}
  {#if error}<em class="fld-err" role="alert">{error}</em>{/if}
  {#if onCreate}
    <div class="filter-actions">
      <button type="button" class="copy-btn" onclick={onCreate}>{t("picker.create")}</button>
    </div>
  {/if}
</fieldset>
