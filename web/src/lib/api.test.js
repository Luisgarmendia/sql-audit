import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";

// api.js imports the .svelte.js stores; outside the compiler the rune is identity.
// Each probe runs in its own process because i18n resolves the locale from
// localStorage/navigator once, when its module is first imported.
function probe({ stored = null, language, toggle }) {
  const apiUrl = new URL("./api.js", import.meta.url).href;
  const script = `
    globalThis.$state = (value) => value;
    const storage = new Map(${JSON.stringify(stored ? [["sqlaudit.lang", stored]] : [])});
    globalThis.window = {
      localStorage: {
        getItem: (key) => storage.get(key) ?? null,
        setItem: (key, value) => storage.set(key, value),
      },
    };
    Object.defineProperty(globalThis, "navigator", {
      value: { language: ${JSON.stringify(language)} },
      configurable: true,
    });
    const headers = [];
    globalThis.fetch = async (path, init) => {
      headers.push(init.headers["Accept-Language"]);
      if (path.includes("fail")) {
        return new Response(JSON.stringify({ error: "boom" }), { status: 500 });
      }
      if (path.startsWith("/download")) {
        return new Response(new Blob(["x"]), { status: 200 });
      }
      return new Response("{}", { status: 200 });
    };
    const { apiDownload, apiJSON } = await import(${JSON.stringify(apiUrl)});
    const { setLocale } = await import(new URL("./i18n.svelte.js", ${JSON.stringify(apiUrl)}).href);
    await apiJSON("/ok");
    await apiJSON("/fail").catch(() => {});
    await apiDownload("/download");
    await apiDownload("/download-fail").catch(() => {});
    const beforeToggle = headers.splice(0);
    setLocale(${JSON.stringify(toggle)});
    await apiJSON("/ok");
    process.stdout.write(JSON.stringify({ beforeToggle, afterToggle: headers }));
  `;
  const out = execFileSync(process.execPath, ["--input-type=module", "-e", script], {
    encoding: "utf8",
    timeout: 10000,
  });
  return JSON.parse(out);
}

test("API requests send Spanish by default on every path and follow a live switch to English", () => {
  const seen = probe({ language: "es-HN", toggle: "en" });
  assert.deepEqual(seen.beforeToggle, ["es", "es", "es", "es"]);
  assert.deepEqual(seen.afterToggle, ["en"]);
});

test("API requests send en when the saved locale is English", () => {
  const seen = probe({ stored: "en", language: "es-HN", toggle: "en" });
  assert.deepEqual(seen.beforeToggle, ["en", "en", "en", "en"]);
  assert.deepEqual(seen.afterToggle, ["en"]);
});

test("API requests send en when the browser locale is English", () => {
  const seen = probe({ language: "en-US", toggle: "es" });
  assert.deepEqual(seen.beforeToggle, ["en", "en", "en", "en"]);
  assert.deepEqual(seen.afterToggle, ["es"]);
});

function errorProbe() {
  const apiUrl = new URL("./api.js", import.meta.url).href;
  const script = `
    globalThis.$state = (value) => value;
    globalThis.window = {
      sessionStorage: { getItem: () => null, setItem() {}, removeItem() {} },
      localStorage: { getItem: () => null, setItem() {} },
    };
    Object.defineProperty(globalThis, "navigator", {
      value: { language: "es-HN" },
      configurable: true,
    });
    globalThis.fetch = async (path) => {
      if (path === "/mfa") return new Response(JSON.stringify({ error: "mfa_required" }), { status: 401 });
      if (path === "/mfa-invalid") return new Response(JSON.stringify({ error: "mfa_invalid" }), { status: 401 });
      if (path === "/forbidden") return new Response(JSON.stringify({ error: "forbidden" }), { status: 403 });
      if (path === "/coded") return new Response(JSON.stringify({ code: "server_code", error: "human message" }), { status: 409 });
      return new Response("{}", { status: 200 });
    };
    const { apiJSON } = await import(${JSON.stringify(apiUrl)});
    const snap = async (path) => {
      try {
        await apiJSON(path);
        return null;
      } catch (err) {
        return { status: err.status, code: err.code, message: err.message, name: err.name };
      }
    };
    process.stdout.write(JSON.stringify({
      mfa: await snap("/mfa"),
      invalid: await snap("/mfa-invalid"),
      forbidden: await snap("/forbidden"),
      coded: await snap("/coded"),
    }));
  `;
  const out = execFileSync(process.execPath, ["--input-type=module", "-e", script], {
    encoding: "utf8",
    timeout: 10000,
  });
  return JSON.parse(out);
}

test("API errors expose the server error string as code and keep status handling", () => {
  const out = errorProbe();
  assert.deepEqual(out.mfa, {
    status: 401, code: "mfa_required", message: "mfa_required", name: "ApiError",
  });
  assert.deepEqual(out.invalid, {
    status: 401, code: "mfa_invalid", message: "mfa_invalid", name: "ApiError",
  });
  assert.equal(out.forbidden.status, 403);
  assert.equal(out.forbidden.message, "Requiere rol Administrador");
  assert.equal(out.coded.status, 409);
  assert.equal(out.coded.code, "server_code");
  assert.equal(out.coded.message, "human message");
});
