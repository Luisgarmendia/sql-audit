import { apiJSON } from "./api.js";
import { t } from "./i18n.svelte.js";
import { checkUpdateStatus } from "./update.js";

// Shared update-check state: the sidebar item and the Settings section read the same result.
export const updateState = $state({ info: null, checking: false, error: "", checkedAt: null });

function errMsg(err) {
  return err instanceof Error ? err.message : String(err);
}

export async function checkUpdate() {
  if (updateState.checking) return;
  updateState.checking = true;
  updateState.error = "";
  try {
    const data = await checkUpdateStatus(apiJSON);
    updateState.info = data;
    updateState.checkedAt = Date.now();
    if (data?.error) updateState.error = t("update.checkFailed") + ": " + data.error;
  } catch (err) {
    updateState.error = t("update.checkFailed") + ": " + errMsg(err);
  } finally {
    updateState.checking = false;
  }
}
