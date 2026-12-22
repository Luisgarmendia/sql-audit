// Pure helpers for the console update notice. No DOM and no fetch here: the
// component and the tests share exactly the same parsing and decisions.

// Forces a fresh check on the host (POST /api/update/check). A viewer gets 403
// there, so that case reads the cached GET /api/update instead. `fetchJSON` is
// apiJSON (injected so the decision is testable without fetch).
export async function checkUpdateStatus(fetchJSON) {
  try {
    return await fetchJSON("/api/update/check", { method: "POST" });
  } catch (err) {
    if (err?.status !== 403) throw err;
    return fetchJSON("/api/update");
  }
}

const INSTALLER_PREFIX = "sqlaudit-platform-setup-";

// Installer name suggested when the server sends no usable
// Content-Disposition. Mirrors the release artifact naming.
export function fallbackInstallerFilename(latestVersion = "") {
  const version = String(latestVersion ?? "").trim();
  return version ? INSTALLER_PREFIX + version + ".exe" : INSTALLER_PREFIX + "latest.exe";
}

// Parse the filename out of a Content-Disposition header. Prefers the RFC 5987
// `filename*` form (decoded), then the plain quoted/unquoted `filename`, and
// finally returns `fallback` when the header is missing or unusable.
export function parseContentDispositionFilename(header, fallback = "") {
  const value = typeof header === "string" ? header : "";

  const extended = /(?:^|;)\s*filename\*\s*=\s*([^;]+)/i.exec(value);
  if (extended) {
    let raw = extended[1].trim();
    if (raw.startsWith('"') && raw.endsWith('"')) raw = raw.slice(1, -1);
    const encoded = /^[^']*'[^']*'(.*)$/.exec(raw);
    if (encoded) raw = encoded[1];
    try {
      const decoded = decodeURIComponent(raw).trim();
      if (decoded) return decoded;
    } catch {
      // Malformed percent-encoding: fall through to the plain parameter.
    }
  }

  const plain = /(?:^|;)\s*filename\s*=\s*("([^"]*)"|'([^']*)'|([^;]+))/i.exec(value);
  const name = plain ? (plain[2] ?? plain[3] ?? plain[4] ?? "").trim() : "";
  return name || fallback;
}

// Map a failed installer download to the i18n key shown to the user.
// ApiError carries the HTTP status; a fetch failure is a TypeError.
export function updateDownloadErrorKey(err) {
  const status = typeof err?.status === "number" ? err.status : null;
  if (status === 401) return "update.errorSession";
  if (status === 403) return "update.errorForbidden";
  if (status === 404) return "update.errorUnavailable";
  if (status === 409) return "update.errorNoUpdate";
  if (status === 502) return "update.errorUpstream";
  if (status !== null) return "update.errorStatus";
  if (err?.name === "TypeError") return "update.errorNetwork";
  return "update.errorDownload";
}

// The installer action is only for admins and only when an update exists.
// `roleOrAdmin` accepts the auth role string or an already-computed boolean.
export function showInstallerButton(roleOrAdmin, update) {
  const admin = typeof roleOrAdmin === "boolean" ? roleOrAdmin : roleOrAdmin === "admin";
  return admin && update?.update_available === true;
}
