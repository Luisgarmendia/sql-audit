import { auth, clearToken, getToken } from "./auth.svelte.js";
import { getLocale, t } from "./i18n.svelte.js";
import { parseContentDispositionFilename } from "./update.js";

export const EXPIRED_MESSAGE = "Session expired or token rejected";

// Revoke a directory session on the server (best effort), then forget the token.
// The admin token is not a session, so it is only cleared locally.
export async function signOut() {
  if (auth.method === "ldap") {
    try {
      await apiJSON("/api/auth/logout", { method: "POST" });
    } catch {
      /* the token is dropped locally either way */
    }
  }
  clearToken();
}

export class ApiError extends Error {
  constructor(message, status, code = "", certHosts = [], retryAfter = null) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.cert_hosts = certHosts;
    this.used_by = [];
    this.retry_after = retryAfter;
  }
}

// Retry-After header (seconds) of a 429, or null when absent or invalid.
function retryAfterSeconds(headers) {
  const raw = headers?.get?.("Retry-After");
  if (raw === null || raw === undefined) return null;
  const secs = Number(String(raw).trim());
  if (!Number.isFinite(secs)) return null;
  const rounded = Math.ceil(secs);
  return rounded >= 1 ? rounded : null;
}

function authHeaders(token, extra = {}) {
  const override = token !== undefined;
  return {
    "Accept-Language": getLocale(),
    ...extra,
    Authorization: "Bearer " + (override ? token : getToken()),
  };
}

async function failFrom(res, token) {
  let body = null;
  try {
    body = await res.json();
  } catch {
    body = null;
  }
  // A 401 from a re-authentication endpoint (wrong account password) is not a
  // rejected session: keep the signed-in identity so the form can retry.
  const wrongPassword = body && body.error === "invalid username or password";
  if (res.status === 401 && token === undefined && !wrongPassword) {
    clearToken(t("login.sessionExpired"));
  }
  let msg = body && body.error ? body.error : t("errors.requestFailedStatus", { status: res.status });
  if (res.status === 403 && token === undefined && (!body || body.error === "forbidden")) msg = t("auth.needsAdmin");
  const code = body && (body.code || body.error);
  const retryAfter = res.status === 429 ? retryAfterSeconds(res.headers) : null;
  const err = new ApiError(
    msg,
    res.status,
    typeof code === "string" ? code : "",
    Array.isArray(body?.cert_hosts) ? body.cert_hosts : [],
    retryAfter,
  );
  // Delete of a notification channel that is still referenced (409).
  if (Array.isArray(body?.used_by)) err.used_by = body.used_by;
  return err;
}

// `token` overrides the stored token (used by the login screen to validate a
// candidate token); a 401 then does not sign the user out, it just throws.
// `method` and `body` (JSON-encoded when given) support the write endpoints;
// an empty response body (e.g. 204) resolves to null.
export async function apiJSON(path, { signal, token, method = "GET", body } = {}) {
  const headers = { Accept: "application/json" };
  const init = { method, signal };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  const res = await fetch(path, { ...init, headers: authHeaders(token, headers) });
  if (!res.ok) throw await failFrom(res, token);
  try {
    return await res.json();
  } catch {
    return null;
  }
}

function filenameFrom(res) {
  return parseContentDispositionFilename(res.headers.get("Content-Disposition") || "");
}

// Authenticated binary download. Resolves to { blob, filename } (filename is
// the server-provided one, or "" when the header is absent).
export async function apiDownload(path, { signal, method = "GET", body } = {}) {
  const headers = {};
  const init = { method, signal };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  const res = await fetch(path, { ...init, headers: authHeaders(undefined, headers) });
  if (!res.ok) throw await failFrom(res);
  return { blob: await res.blob(), filename: filenameFrom(res) };
}

// Trigger a browser download through an object URL and revoke it afterwards.
// Used where the console must not open the save picker (installer download).
export function downloadViaObjectUrl(filename, blob) {
  const suggested = filename || "download";
  const url = URL.createObjectURL(blob);
  try {
    const link = document.createElement("a");
    link.href = url;
    link.download = suggested;
    document.body.appendChild(link);
    link.click();
    link.remove();
  } finally {
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  return { filename: suggested };
}

function pickerAvailable() {
  return typeof window !== "undefined" && typeof window.showSaveFilePicker === "function";
}

async function writeToHandle(handle, blob) {
  let writable;
  try {
    writable = await handle.createWritable();
    await writable.write(blob);
    await writable.close();
  } catch (err) {
    try {
      await writable?.abort?.();
    } catch {
      /* ignore abort errors while surfacing the write failure */
    }
    throw err;
  }
}

// Save a blob to disk. Uses the browser save picker when available (Chromium
// in a secure context), otherwise falls back to an anchor download, also when
// the browser refuses to show the picker (e.g. the click is too old after a
// slow request). Resolves to { filename } after a save/download, or null when
// the user cancels the picker; throws when writing the file fails.
export async function downloadBlob(filename, blob) {
  const suggested = filename || "download";
  if (pickerAvailable()) {
    let handle;
    try {
      handle = await window.showSaveFilePicker({ suggestedName: suggested });
    } catch (err) {
      if (err?.name === "AbortError") return null;
      return downloadViaObjectUrl(suggested, blob);
    }
    await writeToHandle(handle, blob);
    return { filename: handle.name || suggested };
  }
  return downloadViaObjectUrl(suggested, blob);
}

const REPORT_FILE_TYPES = {
  pdf: { description: "PDF", accept: { "application/pdf": [".pdf"] } },
  csv: { description: "CSV", accept: { "text/csv": [".csv"] } },
};

// Remove the empty file the save picker created; a file with content is the
// user's own and stays.
async function removeEmptyFile(handle) {
  try {
    const file = await handle.getFile();
    if (file.size === 0) await handle.remove?.();
  } catch {
    /* best effort: the caller reports the original error */
  }
}

// Save a report that still has to be fetched. The picker opens first, while the
// click is still active, so the user can always choose the path; call this
// directly from the click handler. Resolves to { filename, downloaded }
// (downloaded is true for the browser-download fallback) or null on cancel.
export async function saveReport(filename, format, fetchBlob) {
  let handle = null;
  if (pickerAvailable()) {
    try {
      handle = await window.showSaveFilePicker({
        suggestedName: filename,
        types: [REPORT_FILE_TYPES[format]],
      });
    } catch (err) {
      if (err?.name === "AbortError") return null;
    }
  }
  if (!handle) {
    downloadViaObjectUrl(filename, await fetchBlob());
    return { filename, downloaded: true };
  }
  let blob;
  try {
    blob = await fetchBlob();
  } catch (err) {
    await removeEmptyFile(handle);
    throw err;
  }
  await writeToHandle(handle, blob);
  return { filename: handle.name || filename, downloaded: false };
}
