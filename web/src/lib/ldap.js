// Pure helpers for the friendly LDAP settings form.

export const DEFAULT_FILTER = "(&(objectClass=user)(sAMAccountName={username}))";
export const DEFAULT_HOURS = 8;
export const MIN_QUERY = 2;
export const MAX_QUERY = 128;

// True when a group query exceeds the API cap (counted in characters, not UTF-16 units).
export function queryTooLong(q) {
  return [...String(q ?? "")].length > MAX_QUERY;
}

const SCHEMES = {
  ldaps: { scheme: "ldaps", port: 636, startTls: false },
  starttls: { scheme: "ldap", port: 389, startTls: true },
};

function cleanHost(host) {
  return String(host ?? "")
    .trim()
    .replace(/^ldaps?:\/\//i, "")
    .replace(/\/+$/, "");
}

// Builds the stored URL and start_tls flag from the friendly fields.
// A host with an explicit ":port" keeps it; otherwise the scheme default is used.
export function buildUrl(host, security) {
  const h = cleanHost(host);
  if (h === "") return { url: "", start_tls: false };
  const s = SCHEMES[security] ?? SCHEMES.ldaps;
  const hasPort = /:\d+$/.test(h);
  return { url: `${s.scheme}://${hasPort ? h : `${h}:${s.port}`}`, start_tls: s.startTls };
}

// Splits a stored URL into host (+ non-default port) and security.
// Returns null when it does not fit the simple form.
export function decomposeUrl(url, startTls) {
  const raw = String(url ?? "").trim();
  if (raw === "") return { host: "", security: "ldaps" };
  const m = /^(ldaps?):\/\/([^/@?#\s:]+|\[[^\]]+\])(?::(\d{1,5}))?\/?$/i.exec(raw);
  if (!m) return null;
  const scheme = m[1].toLowerCase();
  if (scheme === "ldaps" && startTls) return null;
  if (scheme === "ldap" && !startTls) return null; // plain ldap:// is rejected by the server
  const security = scheme === "ldaps" ? "ldaps" : "starttls";
  const port = m[3];
  const host = port && Number(port) !== SCHEMES[security].port ? `${m[2]}:${port}` : m[2];
  return { host, security };
}

// "zamorano.local" -> "DC=zamorano,DC=local". With 3+ labels, a machine-like first label
// (has a digit or starts with "dc") is dropped: "dc01.zamorano.local" -> "DC=zamorano,DC=local".
// "" for IPs, single labels or empty input.
export function baseDnFromDomain(host) {
  const h = cleanHost(host).replace(/:\d+$/, "").toLowerCase();
  if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(h) || /^\d+(\.\d+)+$/.test(h)) return "";
  let labels = h.split(".");
  if (labels.length >= 3 && (/\d/.test(labels[0]) || labels[0].startsWith("dc"))) labels = labels.slice(1);
  return labels
    .map((l) => `DC=${l}`)
    .join(",");
}

const CODE_KEYS = [
  "not_configured",
  "credentials_required",
  "ambiguous_user",
  "invalid_credentials",
  "not_in_group",
  "unreachable",
  "tls",
  "bind_failed",
  "directory_error",
  "query_too_short",
  "query_too_long",
  "unavailable",
];

// Maps an API error `code` to an i18n key, or "" when unknown (caller falls back to the raw message).
export function codeKey(code) {
  return CODE_KEYS.includes(code) ? `ldap.code.${code}` : "";
}

// True when any Advanced value is not the default, so the section starts expanded.
export function advancedNonDefault({ userFilter, caPem, skipVerify, sessionHours, rawUrl }) {
  const filter = String(userFilter ?? "").trim();
  return (
    !!rawUrl ||
    !!skipVerify ||
    String(caPem ?? "").trim() !== "" ||
    (filter !== "" && filter !== DEFAULT_FILTER) ||
    Number(sessionHours) !== DEFAULT_HOURS
  );
}

// Example DN shown in the group pickers; the viewers picker must not repeat the admins one.
export function groupPlaceholder(kind) {
  const name = kind === "viewer" ? "SQLAudit-Viewers" : "SQLAudit-Admins";
  return `CN=${name},OU=Groups,DC=example,DC=com`;
}

// Saving with "enabled" on and no group would be rejected; save disabled instead (S10).
export function downgradeEnabled(enabled, adminGroup, viewerGroup) {
  const noGroup = String(adminGroup ?? "").trim() === "" && String(viewerGroup ?? "").trim() === "";
  const downgraded = !!enabled && noGroup;
  return { enabled: !!enabled && !downgraded, downgraded };
}

// True when the server URL or service account differs from the saved one and no password was typed (S12).
export function passwordRequired({ url, bindDn, savedUrl, savedBindDn, password }) {
  if (password !== "") return false;
  return String(url ?? "").trim() !== String(savedUrl ?? "").trim() ||
    String(bindDn ?? "").trim() !== String(savedBindDn ?? "").trim();
}

// First certificate host (from a `tls` API error's `cert_hosts`) that differs from the typed server, or "" (S11).
export function certHostHint(err, server) {
  if (!err || err.code !== "tls" || !Array.isArray(err.cert_hosts)) return "";
  const typed = cleanHost(server).replace(/:\d+$/, "").toLowerCase();
  return err.cert_hosts.find((h) => typeof h === "string" && h !== "" && h.toLowerCase() !== typed) ?? "";
}
