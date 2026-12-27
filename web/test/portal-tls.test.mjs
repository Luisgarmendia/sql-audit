import test from "node:test";
import assert from "node:assert/strict";

// i18n.svelte.js holds reactive state; outside the compiler the rune is identity.
globalThis.$state = (value) => value;

const P = await import(new URL("../src/lib/portalTls.js", import.meta.url));
const { tlsEn, tlsEs } = await import(new URL("../src/lib/i18n.tls.js", import.meta.url));
const { dictionaries } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));

test("portal TLS constants and API path match the contract", () => {
  assert.equal(P.TLS_PATH, "/api/settings/tls");
  assert.equal(P.TLS_FILE_ACCEPT, ".pem,.crt,.cer,.key");
  assert.equal(P.TLS_EXPIRY_WARNING_DAYS, 30);
});

test("portal TLS response mapping keeps managed metadata and tolerates bad fields", () => {
  assert.deepEqual(
    P.mapPortalTls({
      managed: true,
      host_matches: false,
      certificate: {
        subject: "CN=portal.example.local",
        issuer: "CN=Test CA",
        dns_names: ["portal.example.local", "portal"],
        not_before: "2026-01-01T00:00:00Z",
        not_after: "2027-01-01T00:00:00Z",
        fingerprint_sha256: "AA:BB",
        days_remaining: 245,
      },
    }),
    {
      managed: true,
      reason: "",
      host_matches: false,
      certificate: {
        subject: "CN=portal.example.local",
        issuer: "CN=Test CA",
        dns_names: ["portal.example.local", "portal"],
        not_before: "2026-01-01T00:00:00Z",
        not_after: "2027-01-01T00:00:00Z",
        fingerprint_sha256: "AA:BB",
        days_remaining: 245,
      },
    },
  );
  assert.deepEqual(P.mapPortalTls(null), {
    managed: false,
    reason: "",
    host_matches: true,
    certificate: null,
  });
  assert.deepEqual(
    P.mapPortalTls({
      managed: false,
      reason: "controld does not terminate TLS",
      certificate: { subject: "ignored" },
    }),
    {
      managed: false,
      reason: "controld does not terminate TLS",
      host_matches: true,
      certificate: null,
    },
  );
  assert.deepEqual(
    P.mapPortalTls({
      managed: true,
      host_matches: "no",
      certificate: { dns_names: ["portal", 2, ""], days_remaining: "5" },
    }),
    {
      managed: true,
      reason: "",
      host_matches: true,
      certificate: {
        subject: "",
        issuer: "",
        dns_names: ["portal"],
        not_before: "",
        not_after: "",
        fingerprint_sha256: "",
        days_remaining: null,
      },
    },
  );
});

test("portal TLS days remaining status warns under 30 days", () => {
  assert.equal(P.daysRemainingLevel(31), "ok");
  assert.equal(P.daysRemainingLevel(30), "ok");
  assert.equal(P.daysRemainingLevel(29), "warn");
  assert.equal(P.daysRemainingLevel(1), "warn");
  assert.equal(P.daysRemainingLevel(0), "warn");
  assert.equal(P.daysRemainingLevel(-1), "expired");
  assert.equal(P.daysRemainingLevel(null), "unknown");
  assert.equal(P.daysRemainingLevel(Number.NaN), "unknown");
  assert.equal(P.daysRemainingLabelKey(1), "tls.daysRemainingOne");
  assert.equal(P.daysRemainingLabelKey(2), "tls.daysRemaining");
  assert.equal(P.daysRemainingLabelKey(0), "tls.daysRemaining");
});

test("portal TLS error mapping covers every backend error and generic errors", () => {
  assert.equal(P.tlsErrorKey(400, "invalid certificate"), "tls.err.invalidCertificate");
  assert.equal(P.tlsErrorKey(400, "invalid private key"), "tls.err.invalidPrivateKey");
  assert.equal(P.tlsErrorKey(400, "certificate and key do not match"), "tls.err.mismatch");
  assert.equal(P.tlsErrorKey(400, "certificate is expired"), "tls.err.expired");
  assert.equal(P.tlsErrorKey(400, "certificate is not yet valid"), "tls.err.notYetValid");
  assert.equal(
    P.tlsErrorKey(400, "certificate does not match host portal.example.local"),
    "tls.err.hostMismatch",
  );
  assert.equal(P.tlsErrorHost("certificate does not match host portal.example.local"), "portal.example.local");
  assert.equal(P.tlsErrorKey(409, "portal tls is not managed by controld"), "tls.err.notManaged");
  assert.equal(P.tlsErrorKey(400, "some unexpected failure"), "");
  assert.equal(P.tlsErrorKey(500, ""), "");
  assert.equal(P.tlsErrorHost("some other message"), "");
});

test("portal TLS file reader reads selected files as text and rejects invalid input", async () => {
  assert.equal(
    await P.readFileText({ text: async () => "-----BEGIN CERTIFICATE-----" }),
    "-----BEGIN CERTIFICATE-----",
  );
  assert.equal(await P.readFileText({ text: () => "sync text" }), "sync text");
  await assert.rejects(() => P.readFileText(null), /read/);
  await assert.rejects(() => P.readFileText({}), /read/);
});

test("portal TLS translation tables keep ES and EN key parity", () => {
  const enKeys = Object.keys(tlsEn).sort();
  const esKeys = Object.keys(tlsEs).sort();
  assert.deepEqual(esKeys, enKeys);
  for (const key of enKeys) {
    assert.equal(typeof tlsEn[key], "string", "en missing " + key);
    assert.ok(tlsEn[key].length > 0, "en empty " + key);
    assert.equal(typeof tlsEs[key], "string", "es missing " + key);
    assert.ok(tlsEs[key].length > 0, "es empty " + key);
    assert.equal(dictionaries.en[key], tlsEn[key], "en dictionary missing " + key);
    assert.equal(dictionaries.es[key], tlsEs[key], "es dictionary missing " + key);
  }
  assert.equal(dictionaries.es["tls.title"], "Certificado TLS del portal");
  assert.equal(dictionaries.en["tls.title"], "Portal TLS certificate");
  assert.equal(dictionaries.es["tls.err.mismatch"], "El certificado y la clave privada no coinciden");
  assert.equal(dictionaries.en["tls.err.mismatch"], "Certificate and private key do not match");
  assert.ok(dictionaries.es["tls.notManaged"].includes("IIS"));
  assert.ok(dictionaries.en["tls.notManaged"].includes("IIS"));
});
