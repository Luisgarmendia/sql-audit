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
