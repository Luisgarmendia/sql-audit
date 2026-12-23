<script>
  import { onDestroy, tick, untrack } from "svelte";
  import { apiJSON } from "./api.js";
  import { actionsView, blockReason, loadAgentOrders, orderText, pollDelay, requestOrder } from "./agentOrders.js";
  import { auth } from "./auth.svelte.js";
  import { fmtDateTime, fmtExact, fmtUtc } from "./format.js";
  import { t } from "./i18n.svelte.js";

  // One table row per agent; renders nothing on a server without remote actions.
  let { agent, refreshToken = 0, colspan = 8 } = $props();

  let data = $state(null);
  let loadError = $state("");
  let actionError = $state("");
  let confirming = $state("");
  let sending = $state(false);
  let copied = $state({ os: "", ok: true });
  let cancelEl = $state();
  let rowEl = $state();
  let timer = null;
  let seq = 0;

  let view = $derived(actionsView(data, auth.role === "viewer"));
  let latest = $derived(view?.history[0] ?? null);

  const errMsg = (err) => (err instanceof Error ? err.message : String(err));

  function schedule() {
    clearTimeout(timer);
    const delay = pollDelay(data);
    if (delay) timer = setTimeout(load, delay);
  }

  async function load() {
    const mine = ++seq;
    try {
      const next = await loadAgentOrders(apiJSON, agent.id);
      if (mine !== seq) return;
      data = next;
      loadError = "";
    } catch (err) {
      if (mine !== seq) return;
      loadError = t("orders.loadFailed") + ": " + errMsg(err);
    }
    schedule();
  }

  async function ask(action) {
    actionError = "";
    confirming = action;
    await tick();
    cancelEl?.focus();
  }

  async function cancel() {
    const action = confirming;
    confirming = "";
    await tick();
    rowEl?.querySelector('[data-action="' + action + '"]')?.focus();
  }

  async function send() {
    const action = confirming;
    sending = true;
    try {
      await requestOrder(apiJSON, agent.id, action);
    } catch (err) {
      const { reasonKey, reasonText } = blockReason(err?.code, errMsg(err));
      actionError = t("orders.requestFailed") + ": " + (reasonKey ? t(reasonKey) : reasonText);
    } finally {
      // The server's answer, not the click, says what happened.
      await load();
      sending = false;
      confirming = "";
    }
  }

  async function copy(command) {
    try {
      await navigator.clipboard.writeText(command.command);
      copied = { os: command.os, ok: true };
    } catch {
      copied = { os: command.os, ok: false };
    }
  }

  // Re-read on every refresh and when the agent goes on or offline.
  $effect(() => {
    refreshToken;
    agent.online;
    untrack(load);
  });

  onDestroy(() => {
    seq++;
    clearTimeout(timer);
  });
</script>

{#snippet orderLine(order)}
  {@const text = orderText(order)}
  <span class={"order-" + text.tone}>
    <b>{t("orders.action." + order.action)}</b> · {t(text.key, { time: text.at ? fmtDateTime(text.at, fmtUtc) : "—", state: text.state })}
  </span>
  <span class="c-faint" title={fmtExact(order.requested_at)}>
    ({t("orders.by", { who: order.requested_by || "—", when: fmtDateTime(order.requested_at, fmtUtc) })})
  </span>
{/snippet}

{#if view || loadError}
  <tr class="agent-actions" bind:this={rowEl}>
    <td {colspan}>
      <div class="box" role="group" aria-label={t("orders.title") + " · " + agent.id}>
        {#if loadError}
          <p class="form-error" role="alert">
            {loadError}
            <button type="button" class="copy-btn" onclick={load}>{t("common.retry")}</button>
          </p>
        {/if}
        {#if view}
          {#if confirming}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <div
              class="line"
              role="alertdialog"
              tabindex="-1"
              aria-label={t("orders.action." + confirming)}
              onkeydown={(event) => {
                if (event.key === "Escape" && !sending) {
                  event.stopPropagation();
                  cancel();
                }
              }}
            >
              <span class="confirm">
                {t("orders.confirm." + confirming)}
                {#if confirming === "restart" && view.replacesRead}<b>{t("orders.confirm.replacesRead")}</b>{/if}
              </span>
              <button type="button" class="copy-btn primary" disabled={sending} onclick={send}>
                {sending ? t("orders.sending") : t("common.confirm")}
              </button>
              <button type="button" class="copy-btn" disabled={sending} bind:this={cancelEl} onclick={cancel}>
                {t("common.cancel")}
              </button>
            </div>
          {:else if view.buttons.length > 0}
            <div class="line">
              {#each view.buttons as button (button.action)}
                <button
                  type="button"
                  class="copy-btn"
                  data-action={button.action}
                  disabled={!button.available}
                  onclick={() => ask(button.action)}
                >{t("orders.action." + button.action)}</button>
              {/each}
            </div>
          {/if}
          {#if actionError}
            <p class="form-error" role="alert">{actionError}</p>
          {/if}
          <p role="status">
            {#if latest}{@render orderLine(latest)}{/if}
          </p>
          {#each view.buttons.filter((button) => !button.available) as button (button.action)}
            <p class="c-dim">
              {t("orders.action." + button.action)}: {button.reasonKey ? t(button.reasonKey) : button.reasonText}
            </p>
          {/each}
          {#if view.commands.length > 0}
            <p>{t("orders.manual")}</p>
            {#each view.commands as command (command.os)}
              <div class="line">
                <span class="c-faint">{t("orders.os." + command.os)}</span>
                <code>{command.command}</code>
                <button
                  type="button"
                  class="copy-btn"
                  aria-label={t("orders.copyAria", { os: command.os })}
                  onclick={() => copy(command)}
                >
                  {copied.os !== command.os ? t("common.copy") : copied.ok ? t("common.copied") : t("common.copyFailed")}
                </button>
              </div>
            {/each}
          {/if}
          {#if view.history.length > 1}
            <details>
              <summary>{t("orders.history", { count: view.history.length })}</summary>
              <ul>
                {#each view.history as order (order.id)}
                  <li>{@render orderLine(order)}</li>
                {/each}
              </ul>
            </details>
          {:else if view.history.length === 0 && view.buttons.length === 0}
            <span class="c-faint">{t("orders.title")}: {t("common.none")}</span>
          {/if}
        {/if}
      </div>
    </td>
  </tr>
{/if}

<style>
  .box {
    max-width: min(760px, 90vw);
    font-size: 11px;
    white-space: normal;
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 2px 0;
  }
  .confirm {
    flex: 1 1 100%;
  }
  p {
    margin: 2px 0;
  }
  code {
    overflow-wrap: anywhere;
    user-select: all;
  }
  ul {
    margin: 2px 0;
    padding-left: 18px;
  }
  .order-pending {
    color: var(--warn);
  }
  .order-ok {
    color: var(--ok);
  }
  .order-expired {
    color: var(--fail);
  }
  .order-neutral {
    color: var(--muted);
  }
</style>
