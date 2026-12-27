// Pure helpers for Settings → Portal TLS certificate (/api/settings/tls).
// No Svelte or i18n imports so they run under node --test.

export const TLS_PATH = "/api/settings/tls";
export const TLS_FILE_ACCEPT = ".pem,.crt,.cer,.key";
export const TLS_EXPIRY_WARNING_DAYS = 30;

function text(value) {
  return typeof value === "string" ? value : "";
}

function finiteNumber(value) {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function mapCertificate(raw) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  return {
    subject: text(raw.subject),
    issuer: text(raw.issuer),
    dns_names: Array.isArray(raw.dns_names)
      ? raw.dns_names.filter((name) => typeof name === "string" && name !== "")
      : [],
    not_before: text(raw.not_before),
    not_after: text(raw.not_after),
    fingerprint_sha256: text(raw.fingerprint_sha256),
    days_remaining: finiteNumber(raw.days_remaining),
  };
}

// GET /api/settings/tls response -> view state, tolerating missing or bad fields.
export function mapPortalTls(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const managed = src.managed === true;
  return {
    managed,
    reason: text(src.reason),
    host_matches: src.host_matches === false ? false : true,
    certificate: managed ? mapCertificate(src.certificate) : null,
  };
}

// ok: 30+ days, warn: under 30 days, expired: negative, unknown: no value.
export function daysRemainingLevel(days, warnDays = TLS_EXPIRY_WARNING_DAYS) {
  if (typeof days !== "number" || !Number.isFinite(days)) return "unknown";
  if (days < 0) return "expired";
  if (days < warnDays) return "warn";
  return "ok";
}

export function daysRemainingLabelKey(days) {
  return days === 1 ? "tls.daysRemainingOne" : "tls.daysRemaining";
}

// Known PUT /api/settings/tls backend errors -> i18n key; "" when unknown.
export function tlsErrorKey(status, message) {
  const raw = typeof message === "string" ? message.trim() : "";
  if (status === 409 && raw === "portal tls is not managed by controld") return "tls.err.notManaged";
  if (raw === "invalid certificate") return "tls.err.invalidCertificate";
  if (raw === "invalid private key") return "tls.err.invalidPrivateKey";
  if (raw === "certificate and key do not match") return "tls.err.mismatch";
  if (raw === "certificate is expired") return "tls.err.expired";
  if (raw === "certificate is not yet valid") return "tls.err.notYetValid";
  if (raw.startsWith("certificate does not match host ")) return "tls.err.hostMismatch";
  return "";
}

export function tlsErrorHost(message) {
  const raw = typeof message === "string" ? message.trim() : "";
  const prefix = "certificate does not match host ";
  return raw.startsWith(prefix) ? raw.slice(prefix.length) : "";
}

// Read a selected PEM file into memory; accepts File/Blob-like objects.
export async function readFileText(file) {
  if (!file || typeof file.text !== "function") {
    throw new Error("file cannot be read");
  }
  const value = await file.text();
  return typeof value === "string" ? value : String(value ?? "");
}
